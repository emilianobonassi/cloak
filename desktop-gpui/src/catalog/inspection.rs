use super::*;
use cloak_core::{gguf,local_models_studio as studio};

pub struct Inspection {
    pub name:String,
    pub path:PathBuf,
    pub notes:Vec<String>,
    pub digest:Option<String>,
    pub matches:Vec<Proposal>,
}

#[derive(Clone)]
pub struct Proposal {
    pub package:Package,
    pub paths:Vec<Option<PathBuf>>,
}

impl Proposal {
    pub fn found(&self)->u64{
        self.package.files().iter().zip(&self.paths).filter(|(_,p)|p.is_some()).map(|(f,_)|f.size).fold(0,u64::saturating_add)
    }
    pub fn complete(&self)->Option<Vec<PathBuf>>{self.paths.iter().cloned().collect()}
}

fn valid(path:&Path,bytes:u64)->bool{
    fs::symlink_metadata(path).is_ok_and(|m|m.is_file()&&m.len()==bytes) && storage::reject_symlink_path(path).is_ok()
}

// Only follow the standard snapshot layout into its own content-addressed blob directory.
// No recursive crawl of an owner-selected folder, home directory or global cache.
fn snapshot_blob(path:&Path)->Option<PathBuf>{
    let root=path.ancestors().find(|p|p.file_name().is_some_and(|n|n=="snapshots"))?.parent()?;
    let name=fs::read_link(path).ok()?.file_name()?.to_str()?.to_owned();
    if !matches!(name.len(),40|64)||!name.bytes().all(|b|b.is_ascii_hexdigit()){return None;}
    let blob=root.join("blobs").join(name);
    (path.canonicalize().ok()?==blob).then_some(blob)
}

fn locate(root:&Path,package:&Package,file:&ModelFileSpec)->Option<PathBuf>{
    let repo=root.join(format!("models--{}",file.source_repo.replace('/',"--")));
    let snapshot=Path::new("snapshots").join(&file.source_revision).join(&file.remote_path);
    let ollama=format!("sha256-{}",file.sha256);
    let blob=Path::new("blobs").join(&file.sha256);
    for path in [root.join(&file.path),root.join(&file.remote_path),root.join(package.key()).join(&file.path),
        root.join("files").join(&file.path),root.join(package.key()).join("files").join(&file.path),
        root.join("adapters").join(package.key()).join("files").join(&file.path),
        root.join(&package.model.spec.manifest_name).join(&file.path),root.join(&file.sha256),
        root.join(&ollama),root.join("blobs").join(&ollama),root.join(&blob),repo.join(&blob),
        root.join(&snapshot),repo.join(&snapshot)]{
        if valid(&path,file.size){return Some(path);}
        if path.is_symlink()&& let Some(blob)=snapshot_blob(&path) &&valid(&blob,file.size){return Some(blob);}
    }
    None
}

fn gguf_notes(path:&Path,bytes:u64)->Result<Vec<String>>{
    let (file,_)=storage::open_regular_file_no_follow(path,"GGUF file")?.context("The selected GGUF file is missing.")?;
    let meta=gguf::parse_gguf_header_reader(std::io::BufReader::with_capacity(64*1024,file)).context("Choose a GGUF file with a readable header.")?;
    let architecture=brief(meta.architecture.as_deref().unwrap_or("Unknown architecture"),48);
    let context=meta.context_length.map_or("Unknown context".into(),|n|format!("Header maximum · {}",count(n as usize,"token","tokens")));
    let mut notes=vec![
        format!("GGUF v{} · {architecture} · {} · {context}",meta.version,size(bytes)),
        format!("{} · {} metadata entries",count(meta.tensor_count as usize,"tensor","tensors"),number(meta.kv_count as usize)),
    ];
    if let Some(name)=path.file_name().and_then(|n|n.to_str())&& let Some((_,index,total))=studio::detect_split_gguf_shard(name){
        notes.push(format!("Shard {index} of {total}. The complete model needs every shard."));
    }else if let Some(blocks)=meta.block_count{
        let tokens=meta.context_length.unwrap_or(8192).min(8192);
        let additional=meta.estimated_kv_bytes_per_token("f16").saturating_mul(u64::from(tokens));
        notes.push(format!("{blocks} layers · about {} for a {} token F16 cache",size(additional),number(tokens as usize)));
    }
    Ok(notes)
}

fn fingerprint(path:&Path,total:u64,mut progress:impl FnMut(u64,u64)->bool)->Result<String>{
    let (file,_)=storage::open_regular_file_no_follow(path,"model file")?.context("The selected model file is missing.")?;
    let (hash,bytes)=models::fingerprint_model_file(file,|n|progress(n,total))?;
    if bytes!=total{bail!("The source changed. Select it again.");}
    Ok(hash)
}

fn folder_notes(path:&Path)->Result<Vec<String>>{
    let mut ggufs=Vec::new();
    let mut tensors=0;
    let mut bytes=0u64;
    let mut entries=fs::read_dir(path)?;
    for entry in entries.by_ref().take(2048).flatten(){
        let name=entry.file_name();
        let Some(name)=name.to_str().filter(|n|!n.starts_with('.')) else{continue;};
        let name=name.to_lowercase();
        if !name.ends_with(".safetensors")&&!name.ends_with(".gguf"){continue;}
        if !entry.file_type()?.is_file(){continue;}
        if name.ends_with(".gguf"){ggufs.push(entry.path());}
        else{tensors+=1;bytes=bytes.saturating_add(entry.metadata()?.len());}
    }
    let mut notes=Vec::new();
    if entries.next().is_some(){notes.push("This summary covers the first 2,048 entries. Catalog matching still checks every listed path.".into());}
    if ggufs.len()==1 && let Some(file)=ggufs.first() &&
        let Ok(info)=gguf_notes(file,fs::metadata(file)?.len()){notes.extend(info);}
    else if !ggufs.is_empty(){notes.push(count(ggufs.len(),"GGUF file","GGUF files"));}
    if tensors>0{
        notes.push(format!("{} · {}",count(tensors,"safetensors file","safetensors files"),size(bytes)));
        if let Ok(Some(config))=storage::read_bounded_regular_file_if_present(&path.join("config.json"),256*1024,"model metadata")
            && let Ok(data)=serde_json::from_slice::<serde_json::Value>(&config){
            let mut info=Vec::new();
            if let Some(kind)=data["model_type"].as_str(){info.push(brief(kind,48));}
            if let Some(n)=data["num_hidden_layers"].as_u64(){info.push(format!("{n} layers"));}
            if let Some(n)=data["max_position_embeddings"].as_u64(){info.push(count(n as usize,"token","tokens"));}
            if let Some(n)=data["quantization"]["bits"].as_u64(){info.push(format!("{n} bit"));}
            if !info.is_empty(){notes.push(info.join(" · "));}
        }
    }
    Ok(notes)
}

fn library_folders(root:&Path)->Vec<PathBuf>{
    // Probe only recognized roots within the selected folder. A Swarm install
    // can also be chosen directly by selecting its own runtime view.
    let mut roots=Vec::new();
    for dir in ["models","workspace-v1/models","hub","adapters"]{
        let path=root.join(dir);
        if storage::reject_symlink_path(&path).is_ok()&&path.is_dir(){roots.push(path);}
    }
    roots.push(root.to_path_buf());
    roots
}

#[derive(serde::Deserialize)]
struct Record {
    id:String,
    #[serde(default)]
    adapter:Option<AdapterRecord>,
}
#[derive(serde::Deserialize)]
struct AdapterRecord {id:String}

pub fn inspect(path:PathBuf,mut packages:Vec<Package>,prior:Option<Proposal>,mut progress:impl FnMut(u64,u64)->bool)->Result<Inspection>{
    storage::reject_symlink_path(&path).context("Choose the original folder or model file without symbolic links.")?;
    let name=path.file_name().context("Choose a model folder or file.")?.to_string_lossy().to_string();
    let meta=fs::metadata(&path).context("Can’t read this selection. Choose it again.")?;
    let lower=name.to_lowercase();
    let (roots,mut notes,digest)=if meta.is_dir(){
        (library_folders(&path),folder_notes(&path).context("Can’t read this folder. Choose a different source.")?,None)
    }else if meta.is_file()&&!name.starts_with('.'){
        let root=path.parent().context("Missing model folder.")?.to_path_buf();
        if is_record(&lower){
            let bytes=storage::read_bounded_regular_file_if_present(&path,1<<20,"model record")?
                .context("The model record is missing.")?;
            let record:Record=serde_json::from_slice(&bytes).context("Select a Cloak model record or the folder containing the files.")?;
            packages.retain(|p|p.key()==record.id||record.adapter.as_ref().is_some_and(|a|a.id==p.key()));
            (vec![root],vec!["Cloak source record · Import checks every file against this catalog.".into()],None)
        }else{
            let notes=if lower.ends_with(".gguf")||lower.ends_with(".gguf_file"){
                gguf_notes(&path,meta.len())?
            }else if lower.ends_with(".safetensors"){
                vec![format!("Safetensors · {}",size(meta.len()))]
            }else{bail!("Select a GGUF or Safetensors file, a model record or a folder containing the files.");};
            let sum=fingerprint(&path,meta.len(),&mut progress)?;
            (vec![root],notes,Some(sum))
        }
    }else{bail!("Choose a visible model file or its folder.");};
    if roots.len()>1{
        notes.push("Checked this folder and its recognized model libraries. Other workspace data stays private.".into());
    }
    let requested=packages.len()==1;
    let mut matches=Vec::new();
    for package in packages{
        if digest.is_none()&&!progress(0,0){bail!("Cancelled.");}
        if let Some(hash)=&digest&&!package.files().iter().any(|f|&f.sha256==hash){
            if requested{bail!("This file doesn’t match the selected version. Choose another file.");}
            continue;
        }
        let paths=package.files().iter().enumerate().map(|(i,file)|{
            if digest.as_ref()==Some(&file.sha256){return Some(path.clone());}
            if let Some(found)=roots.iter().find_map(|root|locate(root,&package,file)){return Some(found);}
            if let Some(earlier)=&prior&&earlier.package.key()==package.key()&&
                let Some(Some(saved))=earlier.paths.get(i)&&valid(saved,file.size){return Some(saved.clone());}
            None
        }).collect();
        let candidate=Proposal{package,paths};
        if requested||digest.is_some()||candidate.package.files().iter().zip(&candidate.paths)
            .any(|(f,path)|path.is_some() && (f.is_weights_gguf()||f.path.ends_with(".safetensors")||candidate.package.adapter)){
            matches.push(candidate);
        }
    }
    matches.sort_by_key(|item|(item.paths.contains(&None),std::cmp::Reverse(item.found())));
    // One adapter can work with several base variants. Prefer the one in
    // this selection over the catalog’s first compatible model.
    let bases=matches.iter().filter(|m|!m.package.adapter).map(|m|m.package.model.clone()).collect::<Vec<_>>();
    for item in matches.iter_mut().filter(|m|m.package.adapter){
        if let Some(base)=bases.iter().find(|m|m.spec.unfiltered_lora.as_ref().is_some_and(|a|
            a.id==item.package.key()&&item.package.files()==std::slice::from_ref(&a.file))){
            item.package.model=base.clone();
        }
    }
    Ok(Inspection{name,path,notes,digest,matches})
}
