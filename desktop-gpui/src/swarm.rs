use crate::{Desk, catalog::{downloads,size},inference::runtime, ui::*};
use std::path::PathBuf;
use cloak_core::{security_profile::SecurityProfile,storage};
use cloak_model_share::{openface::{OpenFaceSelection,ControlPlaneContext},snapshot::{self,SnapshotFileHit},runtime::{self as share,ShareRuntimeSnapshot,global_share_runtime},storage_interop};
use tokio::sync::oneshot;

#[derive(Default)]
pub struct Swarm {
    pub status:Option<ShareRuntimeSnapshot>,
    pub revision:u64,
    pub running:Option<&'static str>,
    pub message:String,
    pub stop:Option<oneshot::Sender<()>>,
}
pub enum Work{
    Open, Refresh, Stage(storage_interop::CrossSeedRepoMatch), Download(OpenFaceSelection,Vec<String>,bool), Export(String), Seed(String),
}
impl Work{
    fn label(&self)->&'static str{
        match self{Self::Stage(_)=>"Verifying local copy",Self::Open=>"Opening catalog",Self::Refresh=>"Checking OpenFace signatures",Self::Download(..)=>"Downloading files",Self::Export(_)=>"Copying verified files",Self::Seed(_)=>"Sharing files"}
    }
    fn network(&self)->bool{matches!(self,Self::Refresh|Self::Download(..)|Self::Seed(_))}
}
impl Swarm{
    pub fn progress(&self)->Option<(&str,String)>{
        self.running?;
        let t=self.status.as_ref()?.live_transfers.iter().find(|t|matches!(t.phase.as_str(),"downloading"|"seeding"|"verifying"))?;
        let mut lines=Vec::new();
        if t.kind!="seed"{
            let total=if t.total_bytes>0{format!(" of {}",size(t.total_bytes))}else{String::new()};
            let rate=if t.download_speed_bps>0{format!(" · {}/s",size(t.download_speed_bps))}else{String::new()};
            lines.push(format!("Received {}{total}{rate}",size(t.downloaded_bytes)));
        }
        if t.kind=="seed"||t.uploaded_bytes>0{
            let rate=if t.upload_speed_bps>0{format!(" · {}/s",size(t.upload_speed_bps))}else{String::new()};
            lines.push(format!("Shared {}{rate}",size(t.uploaded_bytes)));
        }
        Some((&t.repo_id,lines.join("\n")))
    }
    pub fn stop(&mut self){
        if let Some(cancel)=self.stop.take(){let _=cancel.send(());self.running=Some("Stopping");}
    }
}
impl Desk{
    pub fn share(&mut self,job:Work,cx:&mut Context<Self>){
        if self.swarm.running.is_some() || job.network()&&!downloads(&self.prefs){return;}
        let root=self.host.root.clone();
        let (stop,cancel)=oneshot::channel();
        self.swarm.running=Some(job.label());
        self.swarm.stop=job.network().then_some(stop);
        self.swarm.message.clear();
        let (tx,rx)=smol::channel::bounded(2);
        let profile=self.prefs.effective();
        let offline=self.prefs.offline;
        let refresh=matches!(job,Work::Open|Work::Refresh);
        let handle=runtime().spawn(async move{
            let _transfer=job.network().then(||crate::traffic::PEERS.begin());
            let result=run(job,root.clone(),profile,offline,cancel,tx).await;
            (result,global_share_runtime().snapshot(&root))
        });
        cx.spawn(async move|weak,cx|{
            while let Ok(status)=rx.recv().await{
                if weak.update(cx,|d,cx|{d.swarm.status=Some(status);cx.notify();}).is_err(){return;}
            }
            let finish=handle.await;
            let _=weak.update(cx,|d,cx|{
                d.swarm.stop=None;
                d.swarm.running=None;
                d.swarm.message=match finish{
                    Ok((result,Ok(status)))=>{
                        d.swarm.status=Some(status);
                        result.unwrap_or_else(|e|brief(&e,200))
                    }
                    _=>"Couldn’t read the transfer history.".into()
                };
                if refresh{d.swarm.revision+=1;}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

async fn run(job:Work,root:PathBuf,profile:SecurityProfile,offline:bool,mut stop:oneshot::Receiver<()>,tx:smol::channel::Sender<ShareRuntimeSnapshot>)->Result<String,String>{
    let mgr=global_share_runtime();
    match &job{
        Work::Open=>return Ok(String::new()),
        Work::Refresh=>{
            let ctx=ControlPlaneContext{tor_socks_proxy:None,via_tor:false,profile,offline_session_enforced:offline};
            let info=tokio::select!{
                biased;
                _=&mut stop=>return Ok("Refresh stopped.".into()),
                answer=snapshot::sync_openface_snapshot(&root,None,true,false,ctx)=>answer.map_err(|e|e.to_string())?
            };
            return Ok(if info.stale_fallback{"Couldn’t refresh. Using the saved catalog."}else if info.not_modified{"Catalog is up to date."}else{"Saved for offline search."}.into());
        }
        Work::Stage(entry)=>{
            let result=mgr.ingest_cross_seed_repo(&root,&entry.infohash_v2,&entry.matched_files).map_err(|e|e.to_string())?;
            return Ok(format!("Saved {} · {} · Sharing off",result.repo_id,size(result.total_bytes)));
        }
        Work::Export(id)=>{
            let details=storage_interop::export_install_to_hf_cache(&root,id,None,true).map_err(|e|e.to_string())?;
            return Ok(format!("Copied {} to the Hugging Face cache.",count(details.files_written,"file","files")));
        }
        _=>{}
    }
    mgr.sync_policy(&root,profile,offline).await?;
    let start=async{
        match job{
            Work::Download(selection,include_patterns,p2p)=>mgr.start_openface_download_with_options(share::OpenFaceDownloadRequest{
                data_dir:root.clone(),selection,include_patterns,use_p2p:p2p,transport_mode:Some(if p2p{share::DownloadTransportMode::P2pConfined}else{share::DownloadTransportMode::HttpsOnly}),
                allow_dht:false,tor_socks_proxy:None,via_tor:false,profile,offline_session_enforced:offline,explicit_p2p_consent:p2p
            }).await.map_err(|e|e.to_string()),
            Work::Seed(id)=>mgr.start_seed_for_install(root.clone(),id,Some(1024*1024),false,profile,offline,true).await,
            _=>unreachable!(),
        }
    };
    if stop.try_recv().is_ok(){return Ok("Stopped.".into());}
    tokio::pin!(start);
    let id=tokio::select!{
        biased;
        result=&mut start=>result?.id,
        _=&mut stop=>{
            // The worker confirms cancellation through the start future itself.
            let (stopped,_)=tokio::join!(mgr.stop_transfers(&root,None),&mut start);
            stopped?;
            return Ok("Stopped.".into());
        }
    };
    loop{
        let status=match mgr.snapshot(&root){
            Ok(status)=>status,
            Err(e)=>{mgr.stop_transfers(&root,Some(&id)).await?;return Err(e);}
        };
        let Some(task)=status.live_transfers.iter().find(|t|t.id==id)else{return Err("The transfer ended.".into());};
        match task.phase.as_str(){
            "completed"=>return Ok("Transfer complete.".into()),
            "checking"|"starting"|"downloading"|"verifying"|"seeding"|"stopping"=>{}
            _=>return Err(task.error.clone().unwrap_or_else(||format!("Transfer {}.",task.phase))),
        }
        let _=tx.try_send(status);
        tokio::select!{
            _=&mut stop=>{mgr.stop_transfers(&root,Some(&id)).await?;return Ok("Stopped.".into());}
            _=tokio::time::sleep(std::time::Duration::from_millis(600))=>{}
        }
    }
}

pub enum Source{Text(String),File(PathBuf)}
pub struct Report{
    pub title:String,
    pub details:String,
    pub hash:String,
    pub matches:Vec<SnapshotFileHit>,
}
pub fn inspect(root:PathBuf,source:Source)->anyhow::Result<Report>{
    let mut title="SHA-256".into();
    let mut details=String::new();
    let hash=match source{
        Source::Text(raw) if raw.starts_with("magnet:")=>{
            let m=cloak_model_share::inspect_magnet_uri(&raw,&[])?;
            return Ok(Report{title:m.display_name.unwrap_or_else(||"Magnet link".into()),
                details:format!("{} · {} · No peers contacted",if m.is_hybrid_v2{"Hybrid"}else{"v1"},count(m.tracker_hints.len(),"tracker","trackers")),
                hash:m.infohash_v2.unwrap_or(m.infohash_v1),matches:vec![]});
        }
        Source::Text(raw)=>{
            anyhow::ensure!(raw.len()==64&&raw.bytes().all(|b|b.is_ascii_hexdigit()),"Paste a 64-character SHA-256 or a magnet link.");
            raw.to_ascii_lowercase()
        }
        Source::File(path)=>{
            title=path.file_name().unwrap_or_default().to_string_lossy().to_string();
            anyhow::ensure!(!cloak_core::private_inbox::is_refused_secret_file(&path),"Choose a model file.");
            let ext=path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            if ext=="torrent"{
                let bytes=storage::read_bounded_regular_file_if_present(&path,cloak_model_share::MAX_METAINFO_BYTES as u64,"Torrent")?.ok_or_else(||anyhow::anyhow!("Choose an existing file."))?;
                let m=cloak_model_share::inspect_local_torrent_bytes(&bytes,&[])?;
                return Ok(Report{title:m.name,details:format!("{} · {} · {} · No peers contacted",if m.is_hybrid_v2{"Hybrid"}else{"v1"},count(m.file_count,"file","files"),count(m.pickle_warning_files.len(),"pickle warning","pickle warnings")),hash:m.infohash_v2.unwrap_or(m.infohash_v1),matches:vec![]});
            }
            anyhow::ensure!(matches!(ext.as_str(),"gguf"|"onnx"|"safetensors"|"bin"|"pt"|"pth"|"ckpt"|"ggml"|"model"|"tflite"|"json"),"Choose a weight, model metadata or torrent file.");
            let (mut file,meta)=storage::open_regular_file_no_follow(&path,"Model")?.ok_or_else(||anyhow::anyhow!("Choose an existing file."))?;
            details=format!("{} · SHA-256",size(meta.len()));
            use sha2::{Sha256,Digest};
            let mut digest=Sha256::new();
            std::io::copy(&mut file,&mut digest)?;
            hex::encode(digest.finalize())
        }
    };
    let hits=snapshot::find_in_local_snapshot_by_sha256(&root,&hash)?;
    details.push_str(if details.is_empty(){""}else{" · "});
    details.push_str(&if snapshot::snapshot_local_status(&root).is_none(){"No saved catalog".into()}else{count(hits.len(),"catalog match","catalog matches")});
    Ok(Report{title,details,hash,matches:hits})
}
