use super::*;
use models::{ModelDownloadProgress, ModelError};
use std::io::{Read, Write};
use tokio::sync::watch::Sender;

struct Reporter {
    cancel:Arc<AtomicBool>,
    updates:Sender<(f32,String)>,
    last:Instant,
    total:u64,
    complete:u64,
}

impl Reporter{
    fn progress(&mut self,task:&str,file:&str,received:u64)->bool {
        if self.cancel.load(Ordering::Acquire){return false;}
        let received=self.complete.saturating_add(received);
        if self.last.elapsed()>=Duration::from_millis(110)||received>=self.total{
            let percent=received as f32*100./self.total.max(1) as f32;
            let text=format!("{task} · {} of {} · {}",size(received),size(self.total),middle(file,46));
            self.updates.send_replace((percent.clamp(0.,100.),text));
            self.last=Instant::now();
        }
        true
    }
    fn checkpoint(&self)->Result<()>{
        if self.cancel.load(Ordering::Acquire){bail!(ModelError::Cancelled);}
        Ok(())
    }
    fn verify(&mut self,key:&str,files:&[ModelFileSpec],dir:&Path)->Result<VerifiedInstallReceipt>{
        self.checkpoint()?;
        self.last=Instant::now()-Duration::from_secs(1);
        for file in files{storage::reject_symlink_path(&dir.join(&file.path))?;}
        // Catch mismatched templates and tokenizers before reading multi-gigabyte weights.
        let mut files=files.to_vec();
        files.sort_by_key(|file|file.size);
        let proof=models::verify_and_mint_install_receipt_with_progress(key,dir,&files,|file,bytes|self.progress("Checking SHA-256",file,bytes))?;
        self.checkpoint()?;
        Ok(proof)
    }
}

pub(super) async fn run(package:Package,action:Action,root:PathBuf,cancel:Arc<AtomicBool>,updates:Sender<(f32,String)>)->Result<(VerifiedInstallReceipt,bool)>{
    let mut reporter=Reporter{last:Instant::now()-Duration::from_secs(1),total:package.bytes(),complete:0,cancel,updates};
    if matches!(action,Action::Download){
        let _request=crate::traffic::MODELS.begin();
        models::download_files_with_cancel(&root,package.key(),package.files(),models::DEFAULT_HUGGINGFACE_BASE_URL,
            &[],models::PARALLEL_DOWNLOAD_THRESHOLD_BYTES,Some(reporter.cancel.clone()),
            |p:ModelDownloadProgress|{reporter.progress("Downloading",&p.file_path,p.overall_bytes_downloaded);}
        ).await?;
    }
    smol::unblock(move||match action{
        Action::Verify=>reporter.verify(package.key(),package.files(),package.dir.as_deref().context("Files unavailable. Refresh the library.")?).map(|p|(p,true)),
        Action::Download=>reporter.verify(package.key(),package.files(),&root.join(package.key())).map(|p|(p,true)),
        Action::Import(paths)=>copy_files(&package,&paths,&root,"import",&mut reporter),
        Action::Adopt=>copy_files(&package,&sources(&package)?,&root,"shared library",&mut reporter),
        Action::Export(plan,parent)=>export(&plan,&parent,&root,&mut reporter),
    }).await
}

fn sources(p:&Package)->Result<Vec<PathBuf>>{
    let from=p.dir.as_deref().context("Files unavailable. Refresh the library.")?;
    Ok(p.files().iter().map(|file|from.join(&file.path)).collect())
}

fn stage(root:&Path)->Result<tempfile::TempDir>{
    let stage=tempfile::Builder::new().prefix(".cloak-copy-").tempdir_in(root)?;
    storage::make_owner_only_dir(stage.path())?;
    Ok(stage)
}

fn copy_files(package:&Package,paths:&[PathBuf],root:&Path,origin:&str,reporter:&mut Reporter)->Result<(VerifiedInstallReceipt,bool)>{
    reporter.checkpoint()?;
    storage::reject_symlink_path(root)?;
    let target=root.join(package.key());
    if fs::symlink_metadata(&target).is_ok(){
        bail!("This library already contains files for that model. Refresh or resume the existing transfer.");
    }
    storage::make_owner_only_dir(root)?;
    let stage=stage(root)?;
    // The model worker accepts only its pinned files in this folder.
    let files=stage.path().join("files");
    let mut proof=copy_verified(package.key(),package.files(),paths,&files,reporter)?;
    let mut record=package.record(Some(&proof));
    record["origin"]=serde_json::json!(origin);
    let journal=stage.path().join(RECEIPT_FILE);
    storage::write_owner_only_atomically(&journal,&serde_json::to_vec_pretty(&record)?)?;
    reporter.checkpoint()?;
    publish(&files,&target)?;
    let record_saved=publish(&journal,&record_path(&target,package.key())).is_ok();
    proof.target_dir=target;
    Ok((proof,record_saved))
}

// Copy, verify and publish all selected parts together. A late error, including
// an adapter mismatch, leaves the original destination as the user found it.
fn export(plan:&Export,parent:&Path,library:&Path,reporter:&mut Reporter)->Result<(VerifiedInstallReceipt,bool)>{
    let parent=Destination::parent(parent,library)?;
    let target=parent.join(plan.folder());
    if fs::symlink_metadata(&target).is_ok(){bail!("The destination already contains this name. Choose another folder.");}
    let extras=plan.extras()?;
    let stage=stage(&parent)?;
    reporter.total=plan.bytes();
    let mut checked=|p:&Package|->Result<VerifiedInstallReceipt>{
        let mapped=plan.files(p)?;
        let receipt=copy_verified(p.key(),&mapped,&sources(p)?,stage.path(),reporter)?;
        reporter.complete=reporter.complete.saturating_add(receipt.total_bytes);
        Ok(receipt)
    };
    let mut proof=checked(&plan.primary)?;
    let mut record=plan.primary.record(Some(&proof));
    record["origin"]=serde_json::json!("export");
    record["format"]=serde_json::json!(plan.format.title());
    record["exportedFiles"]=serde_json::json!(proof.files);
    if let Some(adapter)=&plan.adapter{
        let proof=checked(adapter)?;
        let mut addon=adapter.record(Some(&proof));
        addon["exportedFiles"]=serde_json::json!(proof.files);
        record["adapter"]=addon;
    }
    for (name,text) in extras{
        let file=stage.path().join(name);
        storage::make_owner_only_dir(file.parent().context("Missing folder for export metadata.")?)?;
        storage::write_owner_only_atomically(&file,text.as_bytes())?;
    }
    storage::write_owner_only_atomically(&stage.path().join(RECEIPT_FILE),&serde_json::to_vec_pretty(&record)?)?;
    reporter.checkpoint()?;
    publish(stage.path(),&target)?;
    let _=stage.keep();
    proof.target_dir=target;
    Ok((proof,true))
}

fn copy_verified(key:&str,entries:&[ModelFileSpec],paths:&[PathBuf],files:&Path,reporter:&mut Reporter)->Result<VerifiedInstallReceipt>{
    if paths.len()!=entries.len(){bail!("Choose the complete set of model files.");}
    let mut done=0;
    for (file,source) in entries.iter().zip(paths){
        reporter.checkpoint()?;
        let (mut input,meta)=storage::open_regular_file_no_follow(source,"selected model")?
            .context("A file is missing. Review the source again.")?;
        if meta.len()!=file.size{bail!("{} has changed. Review the source again.",file.path);}
        let dest=files.join(&file.path);
        storage::make_owner_only_dir(dest.parent().context("Invalid model file name.")?)?;
        if !clone_file(&input,&dest){
            let mut output=storage::create_new_owner_only_file(&dest)?;
            let mut chunk=vec![0u8;1024*1024];
            let mut copied=0;
            while copied<file.size{
                reporter.checkpoint()?;
                let n=input.read(&mut chunk)?;
                if n==0{bail!("The source became incomplete. Select the files again.");}
                output.write_all(&chunk[..n])?;
                copied+=n as u64;
                reporter.progress("Copying",&file.path,done+copied);
            }
            output.sync_all()?;
        }
        storage::set_owner_only_file_permissions(&dest)?;
        done+=file.size;
        reporter.progress("Copying",&file.path,done);
    }
    reporter.verify(key,entries,files)
}

fn publish(from:&Path,to:&Path)->std::io::Result<()>{
    #[cfg(any(target_os="macos",target_os="linux"))]
    {
        use rustix::fs::{CWD,RenameFlags,renameat_with};
        renameat_with(CWD,from,CWD,to,RenameFlags::NOREPLACE).map_err(std::io::Error::from)
    }
    #[cfg(not(any(target_os="macos",target_os="linux")))]
    fs::rename(from,to)
}

// Keep the source independent. Never hard-link a mutable cache to a running model.
#[cfg(target_os="macos")]
fn clone_file(file:&fs::File,dest:&Path)->bool{
    use rustix::fs::{fclonefileat,CWD,CloneFlags};
    fclonefileat(file,CWD,dest,CloneFlags::NOOWNERCOPY).is_ok()
}
#[cfg(not(target_os="macos"))]
fn clone_file(_file:&fs::File,_dest:&Path)->bool{false}

pub fn explain(error:&anyhow::Error)->String{
    use std::io::ErrorKind;
    if let Some(e)=error.downcast_ref::<ModelError>(){
        return match e{
            ModelError::ModifiedModel(file)|ModelError::ChecksumMismatch{path:file,..}=>format!("{} doesn’t match this version. Check the source and revision.",middle(file,64)),
            ModelError::UnsafePath(_)=>"Choose the original model files without symbolic links.".into(),
            _=>e.to_string(),
        };
    }
    if let Some(e)=error.downcast_ref::<std::io::Error>(){
        return match e.kind(){
            ErrorKind::StorageFull=>"Not enough disk space. Free space or choose another volume.",
            ErrorKind::AlreadyExists=>"The destination already exists. Choose a different folder.",
            ErrorKind::PermissionDenied=>"Choose a readable source and a writable folder, without symbolic links.",
            ErrorKind::NotFound=>"A file is missing. Select the folder again.",
            _=>"Couldn’t read or write these files. Check access and free space.",
        }.into();
    }
    error.to_string()
}
