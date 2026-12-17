//! Route every export through a private, checked copy. Only catalog paths
//! determine write locations. User-selected folders never supply model pins.
use super::*;
use cloak_model_share::{storage_interop::{hf_repo_cache_folder,validate_ollama_modelfile_path},validate_safe_relative_path};
use std::collections::{BTreeMap,BTreeSet};

#[derive(Clone,Copy,PartialEq,Eq)]
pub enum Format { Cloak, Hub, Modelfile }

impl Format {
    pub const ALL:[Self;3]=[Self::Cloak,Self::Hub,Self::Modelfile];

    pub fn title(self)->&'static str{
        match self{Self::Cloak=>"Cloak",Self::Hub=>"Hugging Face",Self::Modelfile=>"Ollama"}
    }

    pub fn description(self)->&'static str{
        match self{
            Self::Cloak=>"Open the new folder in Models on another computer to inspect and import the checked files.",
            Self::Hub=>"A separate Hub folder with a snapshot per repository. Each local main reference points to its pinned revision. Existing caches stay untouched.",
            Self::Modelfile=>"A portable Modelfile refers to one GGUF for text. Cloak won’t run Ollama. Check that your version supports this model.",
        }
    }

    pub fn supports(self,p:&Package)->bool{
        match self{
            Self::Cloak=>true,
            Self::Hub=>p.files().iter().all(|file|hub_path(file).is_ok()),
            Self::Modelfile=>!p.adapter && p.files().iter().filter(|f|f.is_weights_gguf()).count()==1
                && p.files().iter().filter(|f|f.is_weights_gguf()).all(|f|validate_ollama_modelfile_path(Path::new(&f.path)).is_ok()),
        }
    }

    fn folder(self,key:&str,paired:bool)->String{
        let pair=if paired{"-with-adapter"}else{""};
        let suffix=match self{Self::Cloak=>"",Self::Hub=>"-hub",Self::Modelfile=>"-ollama"};
        format!("{key}{pair}{suffix}")
    }
}

fn hub_path(file:&ModelFileSpec)->Result<String>{
    let repo=hf_repo_cache_folder("model",&file.source_repo)?;
    let rev=&file.source_revision;
    if rev.len()!=40 || !rev.bytes().all(|b|b.is_ascii_hexdigit()){
        bail!("This file needs a pinned repository revision.");
    }
    Ok(format!("{repo}/snapshots/{rev}/{}",file.remote_path))
}

#[derive(Clone)]
pub struct Export {
    pub primary:Package,
    pub adapter:Option<Package>,
    pub format:Format,
}

impl Export{
    pub fn new(primary:Package)->Self{Self{primary,adapter:None,format:Format::Cloak}}

    pub fn packages(&self)->impl Iterator<Item=&Package>{
        std::iter::once(&self.primary).chain(self.adapter.iter())
    }

    pub fn current(&self,models:&Models)->bool{
        self.packages().all(|p|p.dir.is_some() && models.package(&p.model.spec.id,p.adapter)
            .is_some_and(|now|now.dir==p.dir && now.key()==p.key() && now.files()==p.files()))
    }

    pub fn folder(&self)->String{self.format.folder(self.primary.key(),self.adapter.is_some())}

    pub fn bytes(&self)->u64{self.packages().map(Package::bytes).fold(0,u64::saturating_add)}

    pub fn summary(&self)->String{
        let n=self.packages().map(|p|p.files().len()).sum();
        let paired=if self.adapter.is_some(){" + adapter"}else{""};
        format!("{}{paired} · {} · {}",self.format.title(),count(n,"model file","model files"),size(self.bytes()))
    }

    // A cache snapshot uses the original repository paths. For Cloak and
    // Modelfile folders, preserve the exact local paths used by the worker.
    pub fn files(&self,p:&Package)->Result<Vec<ModelFileSpec>>{
        let mut files=p.files().to_vec();
        for file in &mut files{
            file.path=match self.format{
                Format::Hub=>hub_path(file)?,
                _ if p.adapter&&self.adapter.is_some()=>format!("adapters/{}/files/{}",p.key(),file.path),
                _=>format!("files/{}",file.path),
            };
            validate_safe_relative_path(&file.path)?;
        }
        Ok(files)
    }

    pub fn extras(&self)->Result<BTreeMap<String,String>>{
        let mut extras=BTreeMap::new();
        if let Format::Hub=self.format{
            for file in self.packages().flat_map(Package::files){
                let path=format!("{}/refs/main",hf_repo_cache_folder("model",&file.source_repo)?);
                if let Some(other)=extras.insert(path,file.source_revision.clone())&&other!=file.source_revision{
                    bail!("These files use two revisions of one repository. Choose the Cloak format.");
                }
            }
        }
        if let Format::Modelfile=self.format{
            let file=self.primary.files().iter().find(|f|f.is_weights_gguf()).context("Select a single-file GGUF model.")?;
            let safe=validate_ollama_modelfile_path(Path::new(&file.path))?;
            extras.insert("Modelfile".into(),format!("FROM ./files/{safe}\n"));
        }
        Ok(extras)
    }
}

// Probe just the six possible output names, never enumerate a user's folder.
pub struct Destination {
    pub parent:PathBuf,
    pub free:Option<u64>,
    pub taken:BTreeSet<String>,
}

impl Destination {
    pub(super) fn parent(path:&Path,library:&Path)->Result<PathBuf>{
        storage::reject_symlink_path(path)?;
        let path=path.canonicalize()?;
        if !path.is_dir(){bail!("Choose a folder for the new copy.");}
        let existing=directories::BaseDirs::new().map(|d|d.data_dir().join("Regents Cloak"));
        let protected=library.parent().into_iter().chain(existing.as_deref());
        if protected.filter_map(|p|p.canonicalize().ok()).any(|dir|path.starts_with(dir)){
            bail!("Choose a destination outside Cloak’s libraries.");
        }
        Ok(path)
    }
    pub fn probe(path:&Path,library:&Path,key:&str)->Result<Self>{
        let parent=Self::parent(path,library)?;
        let mut taken=BTreeSet::new();
        for kind in Format::ALL{
            for pair in [false,true]{
                let name=kind.folder(key,pair);
                if fs::symlink_metadata(parent.join(&name)).is_ok(){taken.insert(name);}
            }
        }
        Ok(Self{free:free_bytes(&parent),parent,taken})
    }
}

