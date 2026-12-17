use crate::{Desk,inference::{Models,runtime},settings::Settings,ui::*};
use anyhow::{Context as _,Result,bail};
use cloak_core::{
    models::{self,InstalledModelStatus,ModelFileSpec,VerifiedInstallReceipt},
    security_profile::{check_model_transfer_allowed,ModelTransferSource},storage,
};
use std::{collections::HashMap,fs,path::{Path,PathBuf},sync::{Arc,atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};

mod transfer;
mod inspection;
pub mod pins;
mod sharing;
pub use sharing::{Export,Format,Destination};
pub use transfer::explain as describe;
pub use inspection::{Inspection,Proposal,inspect};

pub fn size(bytes:u64)->String {
    match bytes {
        b if b>=1_000_000_000_000_000_000=>format!("{:.1} EB",b as f64/1e18),
        b if b>=1_000_000_000_000_000=>format!("{:.1} PB",b as f64/1e15),
        b if b>=1_000_000_000_000=>format!("{:.1} TB",b as f64/1e12),
        b if b>=1_000_000_000=>format!("{:.1} GB",b as f64/1e9),
        b if b>=1_000_000=>format!("{:.1} MB",b as f64/1e6),
        b if b>=1_000=>format!("{:.1} KB",b as f64/1e3),
        1=>"1 byte".into(),
        b=>format!("{b} bytes"),
    }
}

pub fn downloads(settings:&Settings)->bool{
    check_model_transfer_allowed(settings.effective(),settings.offline,ModelTransferSource::HttpsProvisioning,"Model downloads").is_ok()
}

pub use cloak_model_share::runtime::available_volume_bytes as free_bytes;

#[derive(Clone)]
pub struct Package {
    pub model:Arc<InstalledModelStatus>,
    pub adapter:bool,
    pub dir:Option<PathBuf>,
}

impl Models {
    pub fn package(&self,id:&str,adapter:bool)->Option<Package> {
        let model=self.get(id)?.clone();
        let dir=if adapter{
            let addon=model.spec.unfiltered_lora.as_ref()?;
            self.adapter_path(&addon.id).and_then(|path|{
                path.ancestors().nth(Path::new(&addon.file.path).components().count()).map(Path::to_path_buf)
            })
        }else{model.installed.then(||models::installed_model_dir(self.location(id),&model.spec))};
        Some(Package{model,adapter,dir})
    }

    pub fn packages(&self)->Vec<Package> {
        let mut packages=Vec::new();
        for item in &self.items {
            for adapter in [false,true] {
                if let Some(p)=self.package(&item.spec.id,adapter) && !packages.iter().any(|other:&Package|other.key()==p.key()){
                    packages.push(p);
                }
            }
        }
        packages
    }
}

pub const RECEIPT_FILE:&str="cloak-model.json";
pub fn is_record(lower:&str)->bool{lower==RECEIPT_FILE||lower.ends_with(".cloak-model.json")}

pub fn record_path(dir:&Path,key:&str)->PathBuf {dir.with_file_name(format!("{key}.{RECEIPT_FILE}"))}

impl Package {
    fn addon(&self)->Option<&models::AdapterSpec>{
        self.model.spec.unfiltered_lora.as_ref().filter(|_|self.adapter)
    }
    pub fn key(&self)->&str{self.addon().map_or(&self.model.spec.id,|a|&a.id)}
    pub fn label(&self)->String{
        if self.adapter{return format!("Adapter · {}",self.key());}
        let name=self.model.spec.display_name.trim();
        if name.is_empty(){self.model.spec.manifest_name.clone()}else{name.to_owned()}
    }
    pub fn files(&self)->&[ModelFileSpec]{self.addon().map_or(&self.model.spec.files,|a|std::slice::from_ref(&a.file))}
    pub fn bytes(&self)->u64{self.files().iter().map(|f|f.size).fold(0,u64::saturating_add)}
    pub fn repo(&self)->&str{self.addon().map_or(&self.model.spec.repo,|a|&a.repo)}
    pub fn revision(&self)->&str{self.addon().map_or(&self.model.spec.revision,|a|&a.file.source_revision)}
    pub fn shared(&self,models:&Models)->bool{self.dir.as_ref().is_some_and(|p|!p.starts_with(&models.root))}

    // An earlier copy record is history only. It never reconstitutes a verification receipt.
    pub fn copy_history(&self)->Option<(PathBuf,String)>{
        let dir=self.dir.as_ref()?;
        let bytes=storage::read_bounded_regular_file_if_present(&record_path(dir,self.key()),256*1024,"copy history").ok()??;
        let value=serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
        if value["id"]!=self.key()||value["revision"]!=self.revision(){return None;}
        let at=chrono::DateTime::parse_from_rfc3339(value["verifiedAt"].as_str()?).ok()?;
        let source=match value["origin"].as_str()?{"import"=>"Imported","shared library"=>"Copied from the shared library",_=>return None};
        Some((dir.clone(),format!("Copy record · {source} on {}",at.with_timezone(&chrono::Local).format("%b %-d, %Y at %H:%M"))))
    }

    // The same portable record is used for explicit file-list copies and exports.
    // Never serialize a user's source path, machine name or conversation data.
    pub fn record(&self,checked:Option<&VerifiedInstallReceipt>)->serde_json::Value {
        let spec=&self.model.spec;
        let mut value=serde_json::json!({
            "id":self.key(),"name":self.label(),"source":self.repo(),"revision":self.revision(),"files":self.files(),
        });
        if self.adapter{value["adapterFor"]=serde_json::json!(spec.id);}
        else{
            value["license"]=serde_json::json!(spec.license);
            value["engine"]=serde_json::json!(spec.engine);
            value["model"]=serde_json::json!(spec.manifest_name);
        }
        if let Some(proof)=checked{
            value["verifiedAt"]=serde_json::json!(proof.verified_at);
            value["verifier"]=serde_json::json!(proof.verifier_version);
            value["receiptId"]=serde_json::json!(proof.receipt_id);
        }
        value
    }
}

pub enum Action {Verify,Import(Vec<PathBuf>),Adopt,Export(Export,PathBuf),Download}

impl Action {
    fn label(&self)->&'static str{
        match self{
            Self::Verify=>"Verifying",Self::Import(_)=>"Importing",Self::Adopt=>"Copying",
            Self::Export(..)=>"Exporting",Self::Download=>"Downloading",
        }
    }
}

pub struct Active {
    pub id:String,
    pub name:String,
    pub network:bool,
    pub status:&'static str,
    pub note:String,
    pub percent:f32,
    cancel:Arc<AtomicBool>,
}

impl Active {
    pub fn stop(&self){self.cancel.store(true,Ordering::Release);}
    pub fn stopping(&self)->bool{self.cancel.load(Ordering::Acquire)}
    pub fn progress_note(&self)->&str{
        if !self.stopping(){&self.note}else if self.network{"Pausing…"}else{"Cancelling…"}
    }
}

#[derive(Default)]
pub struct Catalog {
    pub pins:pins::Pins,
    pub active:Option<Active>,
    pub report:Option<(String,String)>,
    pub exported:Option<PathBuf>,
    pub issue:Option<(String,&'static str)>,
    pub verified:HashMap<String,VerifiedInstallReceipt>,
}

impl Desk {
    pub fn rescan(&mut self,cx:&mut Context<Self>) {
        let mut catalog=Models::scan(&self.host.root);
        catalog.failed=std::mem::take(&mut self.models.failed);
        self.models=catalog;
        if self.prefs.default_model.is_empty() && let Some(item)=self.models.ready().next() {
            for c in self.chats.items.values_mut().filter(|c|c.model.is_empty() && c.turns.is_empty()) {c.model=item.spec.id.clone();}
        }
        let packages=self.models.packages();
        self.catalog.verified.retain(|id,proof|{
            packages.iter().any(|p|p.key()==id && p.dir.as_ref()==Some(&proof.target_dir))
                && proof.files.iter().all(|record|fs::symlink_metadata(proof.target_dir.join(&record.path)).is_ok_and(|meta|{
                    meta.is_file()&&meta.len()==record.size_bytes&&
                        meta.modified().is_ok_and(|at|at<=std::time::SystemTime::from(proof.verified_at))
                }))
        });
        self.sync_pin();
        if let Some(current)=self.engine.resident() &&
            self.models.choose(current.model.id(),current.model.adapter().is_some()).is_none_or(|next|!next.same_source(&current.model)){
            self.engine.unload();
        }
        cx.notify();
    }

    pub fn model_task(&mut self,id:&str,adapter:bool,action:Action,cx:&mut Context<Self>){
        let Some(package)=self.models.package(id,adapter) else{return;};
        if self.catalog.active.is_some(){return;}
        self.catalog.issue=None;
        self.catalog.exported=None;
        let owner=id.to_owned();
        let network=matches!(action,Action::Download);
        if network && !downloads(&self.prefs){
            self.catalog.report=Some((owner,"Your connection setting pauses model downloads. You can import files instead.".into()));cx.notify();return;
        }
        let key=package.key().to_owned();
        let label=package.label();
        let root=self.models.root.clone();
        let status=action.label();
        let cancel=Arc::new(AtomicBool::default());
        self.catalog.active=Some(Active{id:key.clone(),name:label.clone(),network,status,
            note:if network{"Connecting to Hugging Face"}else{"Checking the files"}.into(),percent:0.,cancel:cancel.clone()});
        self.catalog.report=None;
        let verify=matches!(action,Action::Verify);
        let export=match &action{
            Action::Export(plan,_)=>Some(plan.summary()),
            _=>None,
        };
        if verify{self.catalog.verified.remove(&key);self.sync_pin();}
        let (updates,mut progress)=tokio::sync::watch::channel((0.,String::new()));
        let worker=runtime().spawn(transfer::run(package,action,root,cancel,updates));
        cx.spawn(async move|weak,cx|{
            while progress.changed().await.is_ok() {
                let (percent,note)=progress.borrow_and_update().clone();
                if weak.update(cx,|d,cx|if let Some(active)=&mut d.catalog.active{
                    active.percent=percent;
                    active.note=note;
                    cx.notify();
                }).is_err(){return;}
            }
            let result=worker.await.unwrap_or_else(|_|Err(anyhow::anyhow!("The model operation ended unexpectedly.")));
            let _=weak.update(cx,|d,cx|{
                let stopped=d.catalog.active.take().is_some_and(|a|a.stopping());
                let report=match result {
                    Ok((proof,record_saved))=>{
                        if let Some(details)=&export{
                            d.catalog.exported=Some(proof.target_dir);
                            format!("Exported and verified {label} · {details}")
                        }else{
                            let details=format!("{} · {}",count(proof.files.len(),"file","files"),size(proof.total_bytes));
                            d.models.failed.remove(&key);
                            d.catalog.verified.insert(key.clone(),proof);
                            d.catalog.pins.awaiting.retain(|_,id|*id!=key);
                            let verb=if verify{"Verified"}else{"Installed and verified"};
                            let note=if record_saved{""}else{". The separate copy record couldn’t be saved."};
                            format!("{verb} {label} · {details}{note}")
                        }
                    }
                    Err(_) if stopped&&network=>format!("Paused {label}. Resume to reuse saved files, or verify if all files arrived."),
                    Err(_) if stopped&&verify=>format!("Stopped checking {label}. No receipt was issued."),
                    Err(_) if stopped=>format!("Cancelled {label}. No new copy was kept."),
                    Err(error)=>{
                        let subject=if verify{"verification"}else if network{"download"}else if export.is_some(){"export"}else{"import"};
                        d.catalog.issue=Some((key.clone(),subject));
                        if verify{d.models.failed.insert(key.clone());}
                        format!("{label} · {}",transfer::explain(&error))
                    }
                };
                if export.is_none()||d.catalog.issue.is_some(){d.rescan(cx);}
                d.catalog.report=Some((owner,report));
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
