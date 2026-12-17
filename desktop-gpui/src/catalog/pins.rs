use super::*;
use crate::inference::ModelProfile;
use cloak_core::{local_models_studio::*,local_models_workflows as recipes};
pub use cloak_core::{local_models_studio::{ExecutionProfile,ModelArtifact,PinnedArtifactStore as Store},
    local_models_workflows::LocalModelRecipeBundle as Bundle};

#[derive(Default)]
pub struct Pins{
    pub store:Option<Arc<Store>>,
    pub busy:bool,
    pub awaiting:HashMap<String,String>,
    pub error:Option<&'static str>,
}

impl Pins{
    pub fn get(&self,id:&str)->Option<&ModelArtifact>{
        self.store.as_ref()?.data.artifacts.iter().find(|a|a.artifact_id==id)
    }
    pub fn profile(&self,id:&str)->Option<&ExecutionProfile>{
        self.store.as_ref()?.data.profiles.iter().find(|p|p.artifact_id==id)
    }
    pub fn active(&self)->Option<&str>{self.store.as_ref()?.data.active_artifact_id.as_deref()}
    pub fn export(&self,id:&str)->Option<String>{
        let mut bundle=recipes::export_model_recipe_bundle(self.store.as_deref()?,id,"Cloak Dev T").ok()?;
        // Adapter locations and local evaluation notes belong to the originating desk.
        bundle.profile.adapter_paths.clear();
        bundle.profile.refresh_fingerprint();
        bundle.latest_evaluation=None;
        serde_json::to_string_pretty(&bundle).ok().filter(|s|s.len()<=1<<20)
    }
}

pub fn decode(raw:&str)->Result<Bundle,&'static str>{
    if raw.len()>1<<20{return Err("Choose a model recipe up to 1 MB.");}
    let mut bundle:Bundle=serde_json::from_str(raw).map_err(|_|"Choose a complete Cloak model recipe or paste the JSON from Copy recipe.")?;
    if bundle.schema_version!=1{return Err("Choose a version 1 model recipe.");}
    let art=&mut bundle.artifact;
    if [&art.artifact_id,&art.display_name].iter().any(|v|v.trim().is_empty()||v.chars().any(char::is_control))||art.files.is_empty(){
        return Err("The recipe needs a model name, ID and file list.");
    }
    if let ArtifactProvenance::LocalFile{path}=&mut art.provenance{
        *path=path.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
    }
    art.local_dir=None;
    art.files_verified=false;
    art.installed_at=None;
    art.distribution_trust=DistributionTrustStatus::UnknownExternalInspectOnly;
    bundle.profile.adapter_paths.clear();
    bundle.profile.artifact_id=art.artifact_id.clone();
    bundle.profile.refresh_fingerprint();
    Ok(bundle)
}

#[derive(Clone)]
pub enum Change{
    Load,
    Save(Box<(ModelArtifact,ExecutionProfile)>),
    Import(Box<Bundle>),
    Select(Option<String>),
    Remove(String),
}

fn change(root:PathBuf,edit:Change)->Result<Store,&'static str>{
    let mut store=Store::open_for_desktop(&root).map_err(|_|"Couldn’t read saved pins. Your existing file is unchanged.")?;
    let failed="Couldn’t save model pins. Check free space and folder access.";
    match edit{
        Change::Load=>{},
        Change::Select(id)=>store.set_active(id).map_err(|_|failed)?,
        Change::Remove(id)=>{store.remove_artifact(&id).map_err(|_|failed)?;}
        Change::Save(pair)=>{
            let (art,profile)=*pair;
            store.pin_side_by_side(art,profile).map_err(|_|failed)?;
        }
        Change::Import(bundle)=>{
            let raw=serde_json::to_string(&bundle).map_err(|_|failed)?;
            recipes::import_model_recipe_bundle(&mut store,&raw).map_err(|_|failed)?;
        }
    }
    Ok(store)
}

impl Desk{
    pub fn load_pins(&mut self,cx:&mut Context<Self>){self.change_pin(Change::Load,cx);}
    pub fn change_pin(&mut self,edit:Change,cx:&mut Context<Self>){
        if self.catalog.pins.busy{return;}
        let root=self.host.root.clone();
        let imported=if let Change::Import(b)=&edit{Some((b.artifact.artifact_id.clone(),self.pin_match(&b.artifact).map(str::to_owned)))}else{None};
        self.catalog.pins.busy=true;
        self.catalog.pins.error=None;
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let result=smol::unblock(move||change(root,edit)).await;
            let _=weak.update(cx,|d,cx|{
                d.catalog.pins.busy=false;
                match result{
                    Ok(store)=>{
                        if let Some((id,matched))=imported{
                            d.catalog.report=None;
                            if let Some(model)=matched{d.catalog.pins.awaiting.insert(id,model);}
                            else{d.catalog.pins.awaiting.remove(&id);}
                        }
                        d.catalog.pins.awaiting.retain(|key,_|store.data.artifacts.iter().any(|a|&a.artifact_id==key));
                        d.catalog.pins.store=Some(Arc::new(store));
                        d.sync_pin();
                    }
                    Err(message)=>d.catalog.pins.error=Some(message),
                }
                cx.notify();
            });
        }).detach();
    }

    // Resolve by the complete set of required bytes. Imported labels, paths and verification flags carry no authority.
    pub fn pin_match(&self,a:&ModelArtifact)->Option<&str>{
        if !self.models.items.iter().any(|m|m.spec.files.len()==a.files.len()){return None;}
        let mut expected=a.files.iter().map(|f|Some((f.size_bytes?,f.sha256.as_deref()?))).collect::<Option<Vec<_>>>()?;
        expected.sort_unstable();
        self.models.items.iter().find(|m|{
            if a.files.len()!=m.spec.files.len()||m.spec.is_gguf!=(a.format==ArtifactFormat::Gguf){return false;}
            let mut files=m.spec.files.iter().map(|f|(f.size,f.sha256.as_str())).collect::<Vec<_>>();
            files.sort_unstable();files==expected
        }).map(|m|m.spec.id.as_str())
    }

    pub fn pin_checked(&self,a:&ModelArtifact)->Option<&str>{
        if self.catalog.pins.awaiting.contains_key(&a.artifact_id){return None;}
        let id=self.pin_match(a)?;
        (self.catalog.verified.contains_key(id)&&self.models.get(id).is_some_and(|m|self.models.runnable(m))).then_some(id)
    }

    pub fn app_default(&self)->String{self.apps.pin.clone().unwrap_or_else(||self.local_default())}

    pub fn pin_profile(&self,id:&str,p:&ExecutionProfile)->Result<Option<ModelProfile>,&'static str>{
        let spec=&self.models.get(id).ok_or("This version isn’t in the catalog.")?.spec;
        if spec.is_gguf&&(!cfg!(target_os="macos")||self.models.structured(id)){
            return ModelProfile::from_pin(spec,p).map(Some);
        }
        if p.context_length==spec.context_tokens&&p.temperature.is_none()&&p.top_p.is_none()&&p.seed.is_none(){return Ok(None);}
        Err("This engine only supports its own defaults. Use the model page to start a chat.")
    }

    fn active_pin(&self)->Option<(&str,Option<ModelProfile>)>{
        let pins=&self.catalog.pins;
        let key=pins.active()?;
        let model=self.pin_checked(pins.get(key)?)?;
        Some((model,self.pin_profile(model,pins.profile(key)?).ok()?))
    }
    pub fn app_profile(&self,id:&str)->Option<ModelProfile>{
        if self.apps.pin.as_deref()!=Some(id){return None;}
        self.active_pin()?.1
    }
    pub fn sync_pin(&mut self){
        let selected=self.active_pin().map(|(id,_)|id.to_owned());
        if self.apps.pin!=selected{
            self.apps.pin=selected;
            self.apps.door.update_config(|c|c.default_model=self.apps.pin.clone().unwrap_or_else(||self.prefs.default_model.clone()));
        }
    }

    pub fn pin_for(&self,p:&Package)->(ModelArtifact,ExecutionProfile){
        let spec=&p.model.spec;
        let backend=self.models.backend.label().to_lowercase();
        let files=p.files().iter().map(|f|ArtifactFileEntry{
            path:f.path.clone(),size_bytes:Some(f.size),sha256:Some(f.sha256.clone()),
            role:if f.is_mmproj(){"mmproj"}else if f.is_weights_gguf()||f.path.ends_with(".safetensors"){"weights"}else{"support"}.into(),
        }).collect::<Vec<_>>();
        let ram=self.models.ram.unwrap_or_default()<<30;
        let free=free_bytes(&self.host.root);
        let context=spec.context_tokens;
        let resource_estimate=if spec.is_gguf{estimate_gguf_memory_range(&files,None,context,"q8_0",&backend,1,ram,free)}
            else{estimate_mlx_memory_range(&files,None,context,1,ram,free)};
        let art=ModelArtifact{
            artifact_id:spec.id.clone(),display_name:spec.display_name.clone(),
            format:if spec.is_gguf{ArtifactFormat::Gguf}else{ArtifactFormat::MlxSnapshot},
            container_format:None,tensor_encoding:None,
            provenance:ArtifactProvenance::HuggingFace{repo_id:p.repo().into(),revision:p.revision().into(),gated:false,browser_url:format!("https://huggingface.co/{}",p.repo())},
            files,gguf_metadata:None,mlx_metadata:None,split_shard_count:spec.files.iter().filter(|f|f.is_weights_gguf()).count() as u32,
            has_mmproj_sibling:spec.has_mmproj,compatibility:CompatibilityVerdict::Supported,resource_estimate,
            local_dir:None,files_verified:false,distribution_trust:DistributionTrustStatus::UnknownExternalInspectOnly,
            installed_at:None,badge_text:"Catalog reference · Verify local files before use".into(),
        };
        let mut profile=ExecutionProfile::default_for_artifact(&art,"Cloak Dev T",backend);
        profile.context_length=context;
        profile.engine_name=spec.engine.clone();
        profile.temperature=None;profile.top_p=None;
        profile.refresh_fingerprint();
        (art,profile)
    }
}
