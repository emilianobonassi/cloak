use crate::{checks::{Event,Job,Receipt},project::hash};
use anyhow::{Context as _, Result, bail};
use cloak_core::storage;
use serde::Deserialize;
use smol::channel::{Sender,Receiver};
use std::{collections::BTreeSet,io::{Cursor,Read},path::Path,time::{Duration,Instant}};
use tokio::io::{AsyncRead,AsyncReadExt,AsyncWriteExt};
#[cfg(not(windows))] use std::process::Stdio;
#[cfg(not(windows))] use tokio::process::{Child,Command};
#[cfg(windows)] use cloak_win_sandbox::ConfinedWinChild as Child;
#[cfg(windows)] use portable::launch;
#[cfg(any(target_os="linux",windows))] mod portable;

const PORTABLE:bool=cfg!(any(target_os="linux",windows));

pub const KERNEL:&str="9c37ace54ef7e1919411fd912e9f34d6982ddd7f4c8ef3c8aee56f4c4d70db67";
const BASE:&str=if PORTABLE{
    "e0c24d5fcf6b0a908221e8641cb4e8a8ceb87ea2d657a30de0052959e2a91964"
}else{
    "d3ca59ce0c71cbb155fcc293df5d3e623f954f520bef51f89e5da49b98d54eb4"
};
const NODE:&str="b4855de8c4781130b722ceaec9718fed77cca3eed2e5cfc5455e267c0b9ee3b0";
pub const SERVICE:&str=if PORTABLE{
    "e92beb76d54b470d20b76c5fca98b247945b1173b45b4d9808cec2dd61b9d4aa"
}else{
    "fa5d4c840bcb8175297be06f91e45be22886ab5442c91e86b6e394179f869781"
};
pub const NOTEBOOK:&str="61ca36981e2dce79c17c7ba78b2a864e24a7f7a8baf970054c0da7d2efd42b49";
const MISSING:&str=if PORTABLE{
    "Unpack the matching Linux guest in this app’s bin folder to run checks and notebooks."
}else{
    "Open a complete copy of Cloak Dev T to run checks and notebooks. Existing results remain available."
};
const PLATFORM:&str="This build can run isolated checks on an Apple silicon Mac with virtualization support.";

fn verified(path:&Path,limit:usize,expected:&str)->Result<Vec<u8>> {
    let bytes=storage::read_bounded_regular_file_if_present(path,limit as u64,"Linux component")?.context(MISSING)?;
    if hash(&bytes)!=expected {bail!("The installed Linux components do not match this version of Cloak. No command ran.");}
    Ok(bytes)
}

struct Components<'a>{bytes:&'a [u8],stop:&'a Receiver<()>}
impl Read for Components<'_> {
    fn read(&mut self,buf:&mut [u8])->std::io::Result<usize>{
        if !self.stop.is_empty(){return Err(std::io::Error::other("Check stopped"));}
        Read::read(&mut self.bytes,buf)
    }
}

pub struct Image {
    folder:tempfile::TempDir,
    digest:String,
}

impl Image {
    /// Reuse only the listed system binaries from a known image. No Sealed
    /// service, account, route, host data or project file enters this archive.
    pub fn prepare(recipe:crate::checks::Recipe,stop:&Receiver<()>)->Result<Self> {
        if !PORTABLE && !cfg!(all(target_os="macos",target_arch="aarch64")) {bail!(PLATFORM);}
        let root=crate::resources()?.join("guest");
        if !root.is_dir(){bail!(MISSING);}
        let helper=root.join(if PORTABLE{"cloak-check-qemu-arm64"}else{"cloak-check-linux-arm64"});
        let service=verified(&helper,8<<20,SERVICE).context(if PORTABLE{"The guest helper is missing or changed. Reinstall the matching guest pack."}else{"The Linux helper is missing or changed. Reopen a complete copy of Cloak Dev T."})?;
        let folder=tempfile::tempdir()?;
        let kernel=verified(&root.join("Image"),64<<20,KERNEL)?;
        std::fs::write(folder.path().join("Image"),&kernel)?;
        drop(kernel);
        if !stop.is_empty(){bail!("Check stopped");}
        let base=verified(&root.join("components.cpio"),16<<20,BASE)?;
        let mut wanted=BTreeSet::from(["usr/bin/busybox","usr/lib/modules/virtio-rng.ko"]);
        if !PORTABLE {
            wanted.extend(["usr/lib/modules/vsock.ko","usr/lib/modules/vmw_vsock_virtio_transport_common.ko",
                "usr/lib/modules/vmw_vsock_virtio_transport.ko"]);
        }
        let notebook=recipe==crate::checks::Recipe::Notebook;
        if recipe.node() || notebook {
            wanted.extend(["usr/lib/ld-linux-aarch64.so.1","usr/lib/aarch64-linux-gnu/libc.so.6",
                "usr/lib/aarch64-linux-gnu/libdl.so.2","usr/lib/aarch64-linux-gnu/libgcc_s.so.1",
                "usr/lib/aarch64-linux-gnu/libm.so.6","usr/lib/aarch64-linux-gnu/libpthread.so.0",
                "usr/lib/aarch64-linux-gnu/libstdc++.so.6"]);
        }
        let mut files=Vec::new();
        let mut add=|path:&str,mode:u32,bytes:Vec<u8>|{
            files.push((cpio::NewcBuilder::new(path).mode(mode),Cursor::new(bytes)));
        };
        for name in ["dev","sys","proc","work","usr","usr/bin","usr/lib","usr/lib/modules","usr/local","usr/local/bin","usr/lib/aarch64-linux-gnu"] {
            add(name,0o040755,vec![]);
        }
        add("tmp",0o041777,vec![]);
        add("lib",0o120777,b"usr/lib".to_vec());
        add("init",0o100700,service);
        if recipe.node(){
            let node=verified(&root.join("node-arm64"),128<<20,NODE)
                .context("The Node component is missing or changed. Reinstall the matching guest pack.")?;
            add("usr/local/bin/node",0o100755,node);
        }
        let mut stream=Components{bytes:&base,stop};
        while !wanted.is_empty() {
            let mut reader=cpio::NewcReader::new(stream)?;
            if reader.entry().is_trailer() {bail!(MISSING);}
            let path=reader.entry().name().trim_start_matches("./").to_owned();
            if wanted.remove(path.as_str()) {
                let mut data=Vec::with_capacity(reader.entry().file_size() as usize);
                reader.read_to_end(&mut data)?;
                add(&path,reader.entry().mode(),data);
            }
            stream=reader.finish()?;
        }
        drop(base);
        if !stop.is_empty(){bail!("Check stopped");}
        let mut bytes=cpio::write_cpio(files.into_iter(),Vec::new())?;
        bytes.resize(bytes.len().next_multiple_of(512),0);
        if !stop.is_empty(){bail!("Check stopped");}
        if notebook {
            let path=root.join("cloak-notebook-arm64.cpio");
            let layer=verified(&path,128<<20,NOTEBOOK)
                .context("The Python notebook pack is missing or changed. Reinstall the matching pack to run this notebook.")?;
            bytes.extend(layer);
        }
        let digest=hash(&bytes);
        std::fs::write(folder.path().join("initrd"),bytes)?;
        Ok(Self{folder,digest})
    }

    pub async fn execute(&self,job:Job,stage:&str,events:&Sender<Event>,stop:&Receiver<()>)->Result<Option<Receipt>> {
        if !stop.is_empty() || stop.is_closed(){return Ok(None);}
        if PORTABLE {
            let _=events.try_send(Event::Activity(format!("Starting Linux for {stage} · Software emulation")));
        }
        let mut child=launch(self.folder.path()).await?;
        let deadline=Duration::from_secs(if PORTABLE{90}else{45});
        let result=tokio::select! {
            biased;
            _=stop.recv()=>Ok(None),
            reply=tokio::time::timeout(deadline,self.exchange(&mut child,job,stage,events))=>{
                match reply {
                    Ok(outcome)=>outcome.map(Some),
                    Err(_)=>Err(anyhow::anyhow!("The isolated environment took too long. No result was recorded.")),
                }
            }
        };
        if child.try_wait()?.is_none() {
            #[cfg(not(windows))] child.kill().await?;
            #[cfg(windows)] child.kill()?;
        }
        result
    }

    async fn exchange(&self,child:&mut Child,job:Job,stage:&str,events:&Sender<Event>)->Result<Receipt> {
        #[cfg(not(windows))]
        let mut output=child.stdout.take().context("No guest connection.")?;
        #[cfg(windows)]
        let mut output=tokio::fs::File::from_std(child.take_stdout().context("No guest connection.")?);
        let startup=if cfg!(target_os="linux"){
            "QEMU or bubblewrap couldn’t start Linux. Check your installed packages and permission to create isolated environments."
        }else if cfg!(windows){
            "Linux couldn’t start. Check QEMU ARM system support and Windows AppContainer access."
        }else{
            "Couldn’t start isolated Linux. Check the virtualization support and installed runtime."
        };
        let ready=packet(&mut output).await.context(startup)?;
        if ready.kind!="ready" {bail!("The Linux helper couldn’t open the private connection.");}
        let bytes=serde_json::to_vec(&job)?;
        if bytes.len()>16<<20 {bail!("This selection is too large. Select fewer files for this check.");}
        #[cfg(not(windows))]
        let mut input=child.stdin.take().context("No guest connection.")?;
        #[cfg(windows)]
        let mut input=tokio::fs::File::from_std(child.take_stdin().context("No guest connection.")?);
        #[cfg(windows)]
        let bytes={let mut data=bytes;portable::pad_request(&mut data);data};
        if PORTABLE {
            let _=events.try_send(Event::Activity(format!("Copying {stage} into isolated Linux")));
        }
        input.write_u32(bytes.len() as u32).await?;
        input.write_all(&bytes).await?;
        if PORTABLE{input.flush().await?;}else{input.shutdown().await?;}
        let mut start=Instant::now();
        for kind in ["running","exit"] {
            let reply=packet(&mut output).await.context("Linux closed before reporting the result.")?;
            if reply.kind!=kind || reply.run!=job.run || reply.snapshot!=job.snapshot {
                bail!("Linux couldn’t confirm this selection. No result was recorded.");
            }
            if kind=="running" {
                start=Instant::now();
                let _=events.try_send(Event::Activity(if stage=="the notebook"{"Running the notebook in Linux".into()}else{format!("Checking {stage} in Linux")}));
            } else {
                let elapsed=start.elapsed().as_millis() as u64;
                let _=events.try_send(Event::Activity("Closing isolated Linux".into()));
                // The Mac host handles the guest acknowledgement internally.
                if PORTABLE {input.write_u8(1).await?;input.flush().await?;}
                if !finished(child).await? {bail!("Couldn’t confirm the guest stopped cleanly.");}
                return Ok(Receipt{
                    image:self.digest.clone(),snapshot:job.snapshot,code:reply.code,timeout:reply.timeout,
                    elapsed,truncated:reply.truncated,output:reply.output.chars().filter(|c|*c=='\n' || *c=='\t' || !c.is_control()).collect(),
                });
            }
        }
        unreachable!()
    }
}

#[cfg(not(windows))]
async fn launch(folder:&Path)->Result<Child>{
    #[cfg(target_os="linux")]
    let (mut command,missing)=(portable::command(folder)?,"Install bubblewrap to run isolated Linux.");
    #[cfg(not(target_os="linux"))]
    let (mut command,missing)={
        let mut command=Command::new(crate::bin("cloak-check-host")?);
        command.current_dir(folder).args(["Image","initrd"]);
        (command,MISSING)
    };
    command.env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .kill_on_drop(true).spawn().context(missing)
}

async fn finished(child:&mut Child)->Result<bool>{
    #[cfg(not(windows))]
    return Ok(child.wait().await?.success());
    #[cfg(windows)]
    loop {
        if let Some(code)=child.try_wait()? {return Ok(code==0);}
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[derive(Deserialize)]
struct Packet {version:u8,kind:String,run:String,snapshot:String,code:i32,timeout:bool,truncated:bool,output:String}

async fn packet(pipe:&mut (impl AsyncRead+Unpin))->Result<Packet> {
    let n=pipe.read_u32().await? as usize;
    if n>256<<10 {bail!("This report was too long.");}
    let mut data=vec![0;n];
    pipe.read_exact(&mut data).await?;
    let reply:Packet=serde_json::from_slice(&data)?;
    if reply.version!=1 {bail!("The installed Linux helper is out of date.");}
    Ok(reply)
}
