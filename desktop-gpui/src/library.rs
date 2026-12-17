use anyhow::{Context as _, Result};
use crate::{Desk,ui::Context};
use chacha20poly1305::{XChaCha20Poly1305, XNonce, aead::{Aead, AeadCore, KeyInit, OsRng, Payload}};
use cloak_core::storage::{self, SecretStore};
use serde::{Serialize, de::DeserializeOwned};
use std::{fs, path::PathBuf};
use zeroize::Zeroizing;

/// Only open the OS-backed key when a saved item is read or written.
pub struct Library {
    root: PathBuf,
    cipher: Option<XChaCha20Poly1305>,
}

impl Library {
    pub fn new(root: PathBuf) -> Self {
        Self { root, cipher: None }
    }

    fn cipher(&mut self, create: bool) -> Result<&XChaCha20Poly1305> {
        if self.cipher.is_none() {
            let key_path = self.root.join("library.key");
            let store = SecretStore::new(&self.root);
            let label = b"sh.regents.cloak/desktop/library/v1";
            let key = match storage::read_bounded_regular_file_if_present(&key_path, 65536, "library key")? {
                Some(envelope) => Zeroizing::new(store.unprotect(&envelope, label)?),
                None if create => {
                    let key = Zeroizing::new(XChaCha20Poly1305::generate_key(&mut OsRng).to_vec());
                    let envelope = store.protect(&key, label)?;
                    storage::write_owner_only_atomically(&key_path, &envelope)?;
                    key
                }
                None => anyhow::bail!("The library key is missing."),
            };
            self.cipher = Some(XChaCha20Poly1305::new_from_slice(&key).map_err(|_|anyhow::anyhow!("Unreadable library key."))?);
        }
        Ok(self.cipher.as_ref().unwrap())
    }

    pub fn ids(&self, section: &str) -> Result<Vec<String>> {
        let folder = self.root.join(section);
        if !folder.try_exists()? {return Ok(Vec::new())}
        storage::reject_symlink_path(&folder)?;
        let mut ids = Vec::new();
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e=="sealed") && let Some(id) = path.file_stem().and_then(|v| v.to_str()) {
                ids.push(id.to_owned());
            }
        }
        Ok(ids)
    }

    pub fn read_or_default<T:DeserializeOwned+Default>(&mut self,section:&str,id:&str)->Result<T>{
        if self.ids(section)?.iter().any(|key|key==id){self.read(section,id)}else{Ok(T::default())}
    }

    pub fn read<T:DeserializeOwned>(&mut self, section:&str, id:&str) -> Result<T> {
        let name = format!("{section}/{id}.sealed");
        let bytes = storage::read_bounded_regular_file_if_present(&self.root.join(&name), 128<<20, "library item")?.context("Missing item")?;
        let (nonce, ciphertext) = bytes.split_at_checked(24).ok_or(std::io::ErrorKind::UnexpectedEof).map_err(std::io::Error::from)?;
        let value = self.cipher(false)?.decrypt(XNonce::from_slice(nonce), Payload {msg: ciphertext, aad: name.as_bytes()})
            .map(Zeroizing::new).map_err(|_| anyhow::anyhow!("This item couldn’t be opened."))?;
        Ok(serde_json::from_slice(&value)?)
    }

    pub fn write(&mut self, section:&str, id:&str, record:&impl Serialize) -> Result<()> {
        let name = format!("{section}/{id}.sealed");
        let folder = self.root.join(section);
        storage::reject_symlink_path(&folder)?;
        storage::make_owner_only_dir(&folder)?;
        let plain = Zeroizing::new(serde_json::to_vec(record)?);
        if plain.len() + 40 > 128<<20 { anyhow::bail!("This item is too large to save."); }
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let mut bytes = nonce.to_vec();
        let sealed = self.cipher(true)?.encrypt(&nonce, Payload {msg: plain.as_slice(), aad: name.as_bytes()})
            .map_err(|_| anyhow::anyhow!("Encryption failed."))?;
        bytes.extend(sealed);
        storage::write_owner_only_atomically(&self.root.join(name), &bytes)?;
        Ok(())
    }

    pub fn remove(&mut self, section:&str, id:&str) -> Result<()> {
        let folder = self.root.join(section);
        storage::reject_symlink_path(&folder)?;
        match fs::remove_file(folder.join(format!("{id}.sealed"))) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}
type Job = Box<dyn FnOnce(&mut Library) + Send>;

#[derive(Clone)]
pub struct Archive {
    jobs: smol::channel::Sender<Job>,
}

impl Archive {
    pub fn open(root: PathBuf) -> Self {
        let (jobs, requests) = smol::channel::unbounded::<Job>();
        std::thread::Builder::new().name("cloak-library".into()).spawn(move || {
            let mut library = Library::new(root);
            while let Ok(work) = requests.recv_blocking() { work(&mut library); }
        }).expect("library worker");
        Self { jobs }
    }

    pub fn load<T:Send+'static>(&self,cx:&mut Context<Desk>,read:impl FnOnce(&mut Library)->Result<T>+Send+'static,
        apply:impl FnOnce(&mut Desk,Result<T,SaveState>,&mut Context<Desk>)+'static){
        let job=self.run(read);
        cx.spawn(async move|weak,cx|{
            let value=match job.recv().await{
                Ok(Ok(value))=>Ok(value),
                Ok(Err(e))=>Err(SaveState::Unavailable(read_advice(Some(&e)))),
                Err(_)=>Err(SaveState::Unavailable("The library stopped responding. Reopen Cloak.")),
            };
            let _=weak.update(cx,|d,cx|{apply(d,value,cx);cx.notify();});
        }).detach();
    }

    // Only the latest edit can settle a section's save indicator.
    pub fn save(&self,cx:&mut Context<Desk>,revision:u64,section:fn(&mut Desk)->(u64,&mut SaveState),
        write:impl FnOnce(&mut Library)->Result<()>+Send+'static){
        let job=self.run(write);
        cx.spawn(async move|weak,cx|{
            let state=SaveState::finish(job).await;
            let _=weak.update(cx,|d,cx|{
                let (current,target)=section(d);
                if current==revision{*target=state;cx.notify();}
            });
        }).detach();
        cx.notify();
    }

    pub fn run<T: Send + 'static>(&self, job: impl FnOnce(&mut Library) -> T + Send + 'static)
        -> smol::channel::Receiver<T>
    {
        let (tx, rx) = smol::channel::bounded(1);
        let _ = self.jobs.try_send(Box::new(move |library| { let _ = tx.try_send(job(library)); }));
        rx
    }
}
/// Export only on an explicit Save As. Never replace another document.
pub fn save_copy(path:&std::path::Path,bytes:&[u8])->anyhow::Result<()> {
    use std::io::Write;
    let mut options=std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file=options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
/// Read only the visible file types accepted by the specific import operation.
pub fn source_file(path:&std::path::Path,limit:u64,extensions:&[&str])->Result<Vec<u8>>{
    let name=path.file_name().and_then(|s|s.to_str()).unwrap_or_default().to_lowercase();
    let ext=path.extension().and_then(|s|s.to_str()).unwrap_or_default().to_lowercase();
    if name.starts_with('.') || name.contains(".env.") || cloak_core::is_refused_secret_file(path) || !extensions.contains(&ext.as_str()){
        anyhow::bail!("Choose a visible file of the requested type.");
    }
    storage::read_bounded_regular_file_if_present(path,limit,"source file")?.context("The file was moved or removed.")
}
#[derive(Default,Clone,Copy,PartialEq,Eq)]
pub enum SaveState {Loading,#[default]Ready,Saving,Failed(&'static str),Unavailable(&'static str)}

pub fn read_advice(error:Option<&anyhow::Error>)->&'static str{
    use std::io::{Error,ErrorKind};
    match error{
        Some(e) if matches!(e.downcast_ref::<storage::StorageError>(),Some(storage::StorageError::Crypto(_)))=>"Unlock your account’s protected storage, then retry.",
        Some(e) if e.downcast_ref::<Error>().is_some_and(|e|e.kind()==ErrorKind::UnexpectedEof)=>"A saved record is incomplete. Restore a complete copy, then retry.",
        Some(e) if e.is::<Error>()=>"Check read access to the workspace folder, then retry.",
        _=>"A saved record couldn’t open. Check the original key or restore a good copy.",
    }
}

impl SaveState{
    pub fn available(self)->bool{!matches!(self,Self::Loading|Self::Unavailable(_))}
    pub async fn finish(job:smol::channel::Receiver<Result<()>>)->Self{
        use storage::StorageError;
        let error=match job.recv().await{
            Ok(Ok(()))=>return Self::Ready,
            Err(_)=>return Self::Failed("The library stopped responding. Keep this window open and export a copy if possible."),
            Ok(Err(error))=>error,
        };
        // Explain the action without exposing paths, identifiers or the system error.
        Self::Failed(match error.downcast_ref::<StorageError>(){
            Some(StorageError::Crypto(_)) if cfg!(target_os="linux")=>
                "Unlock the desktop keyring. Check Secret Service, secret-tool and gdbus, then retry before quitting.",
            Some(StorageError::Crypto(_)) if cfg!(target_os="macos")=>
                "Check access to your login keychain. Retry before quitting.",
            Some(StorageError::Crypto(_))=>"Check access to this account’s protected storage. Retry before quitting.",
            Some(StorageError::Permissions(_))=>"Check that only your account can access the workspace. Retry before quitting.",
            _=>"Check available space and write access to the workspace. Retry before quitting.",
        })
    }
}
