use crate::{chat::fresh,protocol::Tool};
use anyhow::{Context as _,Result,bail};
use cap_std::{ambient_authority,fs::{Dir,Metadata,OpenOptions}};
use serde::{Serialize,Deserialize};
use std::{collections::{BTreeMap,BTreeSet}, io::{ErrorKind,Read,Write}, path::{Path,PathBuf}, sync::Arc};
use unicode_normalization::UnicodeNormalization;

pub const SAMPLE_REQUEST:&str="Use workshop.md to update the Saturday invitation in index.md. Change the hour and replace “morning” with the right time of day. Keep the tone. Show me the edit and cite both files.";
const SAMPLE_PAGE:&str="# Juniper Pottery\n\n## Saturday workshops\n\nJoin us Saturday at 10 am for a slow morning at the wheel. We provide the clay, tools and tea.\n\nSix places per class. Beginners welcome.\n";
const SAMPLE_NOTE:&str="# Workshop notes\n\nThe next wheel workshop starts Saturday at 2 pm. We moved it to the afternoon so students can visit the farmers’ market first.\n\nMaterials and price stay the same.\n";
const TEXT_LIMIT:u64=1<<20;

#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Project {
    pub path:PathBuf,
    pub name:String,
    pub sample:bool,
    pub read_only:bool,
    pub excluded:BTreeSet<String>,
    pub identity:String,
    pub generation:String,
    #[serde(skip)]
    dir:Option<Arc<Dir>>,
}

pub fn hash(bytes:impl AsRef<[u8]>)->String { hex::encode(ring::digest::digest(&ring::digest::SHA256,bytes.as_ref())) }

fn identity(m:&Metadata)->String {
    #[cfg(unix)] {
        use cap_std::fs::MetadataExt as _;
        format!("{}:{}",m.dev(),m.ino())
    }
    #[cfg(not(unix))] {format!("{:?}",m.created())}
}

fn ordinary(m:&Metadata)->bool {
    #[cfg(unix)] {
        use cap_std::fs::MetadataExt as _;
        m.is_file() && m.nlink()==1
    }
    #[cfg(not(unix))] {m.is_file() && !m.is_symlink()}
}

fn allowed_part(name:&str)->bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['\\','/',':','\0'])
        && !name.ends_with([' ','.']) && !name.chars().any(char::is_control)
        && !matches!(name.to_lowercase().as_str(),"target"|"node_modules"|"vendor"|"dist"|"build"|
            "secrets"|"credentials"|"id_ed25519"|"id_rsa"|"credentials.json"|"secrets.json"|"__pycache__")
        && !matches!(name.rsplit('.').next().unwrap_or_default().to_lowercase().as_str(),
            "pem"|"crt"|"der"|"key"|"pfx"|"p12"|"keystore"|"kdbx"|"sqlite"|"db"|"env")
}

fn alias(name:&str)->String {name.nfc().collect::<String>().to_lowercase()}

fn verified_file(parent:&Dir,name:&str)->Result<Option<Content>> {
    let metadata=match parent.symlink_metadata(name) {
        Ok(m)=>m,
        Err(e) if e.kind()==ErrorKind::NotFound=>return Ok(None),
        Err(e)=>return Err(e.into()),
    };
    if !ordinary(&metadata) || metadata.len()>TEXT_LIMIT {bail!("Choose a regular text file up to 1 MB.");}
    let file=parent.open(name)?;
    let opened=file.metadata()?;
    if !ordinary(&opened) || identity(&opened)!=identity(&metadata) {bail!("This file changed while opening.");}
    let mut text=String::new();
    file.take(TEXT_LIMIT+1).read_to_string(&mut text).context("Only UTF-8 text files can be opened.")?;
    if text.contains('\0') || text.len() as u64>TEXT_LIMIT {bail!("This file is too large or contains binary data.");}
    #[cfg(unix)]
    let mode={ use cap_std::fs::PermissionsExt as _; metadata.permissions().mode() & 0o777 };
    #[cfg(not(unix))]
    let mode=if metadata.permissions().readonly() {0o444} else {0o600};
    Ok(Some(Content {text,mode}))
}

impl Project {
    pub fn open(path:PathBuf)->Result<Self> {
        cloak_core::storage::reject_symlink_path(&path)?;
        let path=path.canonicalize()?;
        let name=path.file_name().context("Choose a project folder.")?.to_string_lossy().into_owned();
        let dir=Dir::open_ambient_dir(&path,ambient_authority())?;
        let identity=identity(&dir.dir_metadata()?);
        Ok(Self{path,name,sample:false,read_only:false,excluded:BTreeSet::new(),identity,
            generation:fresh(),dir:Some(Arc::new(dir))})
    }

    pub fn sample(data:&Path)->Result<Self> {
        let path=data.join("samples").join(fresh()).join("Juniper Pottery");
        cloak_core::storage::make_owner_only_dir(&path)?;
        for (file,text) in [("index.md",SAMPLE_PAGE),("workshop.md",SAMPLE_NOTE),("glazes.md","# Glazes\n\nSea salt, pearl and midnight blue.\n")] {
            cloak_core::storage::write_owner_only_atomically(&path.join(file),text.as_bytes())?;
        }
        let mut project=Self::open(path)?;
        project.sample=true;
        Ok(project)
    }

    pub fn attached(&self)->bool {self.dir.is_some()}

    pub fn reopen(&self,path:PathBuf)->Result<Self> {
        let mut updated=Self::open(path)?;
        if self.identity!=updated.identity || self.path!=updated.path {bail!("Choose the original project folder.");}
        updated.excluded=self.excluded.clone();
        updated.read_only=self.read_only;
        updated.sample=self.sample;
        Ok(updated)
    }

    pub fn root(&self)->Result<&Dir> {
        let dir=self.dir.as_deref().context("Choose the project folder again to continue.")?;
        let current=Dir::open_ambient_dir(&self.path,ambient_authority()).context("The folder is no longer available.")?;
        if identity(&current.dir_metadata()?)!=self.identity {bail!("The folder was moved or replaced. Choose it again.");}
        Ok(dir)
    }

    fn resolve(&self,path:&str)->Result<(Dir,String)> {
        if self.excluded.iter().any(|f|alias(f)==alias(path)) {bail!("This file was excluded.");}
        let mut parts=path.split('/').peekable();
        let mut dir=self.root()?.try_clone()?;
        while let Some(part)=parts.next() {
            if !allowed_part(part) {bail!("Use a visible path inside the selected project.");}
            if parts.peek().is_none() {return Ok((dir,part.to_owned()));}
            let meta=dir.symlink_metadata(part)?;
            if !meta.is_dir() || meta.is_symlink(){bail!("This path is outside the project’s readable files.");}
            let sub=dir.open_dir(part)?;
            if identity(&sub.dir_metadata()?)!=identity(&meta) {bail!("A folder changed while opening.");}
            dir=sub;
        }
        bail!("Supply a filename.")
    }

    pub fn files(&self)->Result<Vec<String>> {self.files_up_to(TEXT_LIMIT)}
    pub fn files_up_to(&self,limit:u64)->Result<Vec<String>> {self.collect_files(limit,usize::MAX)}
    pub fn outline(&self)->Result<Vec<String>> {self.collect_files(TEXT_LIMIT,48)}
    fn collect_files(&self,limit:u64,max:usize)->Result<Vec<String>> {
        let root=self.root()?;
        let mut stack=vec![(String::new(),root.try_clone()?)];
        let mut paths=Vec::new();
        'walk: while let Some((prefix,dir))=stack.pop() {
            for entry in dir.entries()?.flatten() {
                let Ok(name)=entry.file_name().into_string() else {continue;};
                if !allowed_part(&name){continue;}
                let path=format!("{prefix}{name}");
                if self.excluded.contains(&path) {continue;}
                let Ok(meta)=dir.symlink_metadata(&name) else {continue;};
                if meta.is_dir() && !meta.is_symlink() && let Ok(child)=dir.open_dir(&name)
                    && child.dir_metadata().is_ok_and(|o|identity(&o)==identity(&meta)) {
                    stack.push((format!("{path}/"),child));
                } else if ordinary(&meta) && meta.len()<=limit {
                    paths.push(path);
                    if paths.len()>=max{break 'walk;}
                }
            }
        }
        paths.sort();
        Ok(paths)
    }

    pub fn media_bytes(&self,path:&str)->Result<Vec<u8>>{
        let limit=crate::media::limit(path).context("Select a supported media file.")?;
        let (dir,name)=self.resolve(path)?;
        let meta=dir.symlink_metadata(&name)?;
        if !ordinary(&meta)||meta.len()>limit{bail!("The file is too large or unavailable.");}
        let file=dir.open(&name)?;
        let live=file.metadata()?;
        if !ordinary(&live)||identity(&live)!=identity(&meta){bail!("The file changed while opening.");}
        let mut bytes=Vec::new();
        file.take(limit+1).read_to_end(&mut bytes)?;
        if bytes.len() as u64!=meta.len(){bail!("The file changed while reading.");}
        Ok(bytes)
    }

    /// The caller obtained the exact spelling from files() during the current scan.
    pub fn read_listed(&self,path:&str)->Result<Option<Content>> {
        let (dir,name)=self.resolve(path)?;
        verified_file(&dir,&name)
    }

    pub fn read(&self,path:&str)->Result<Option<Content>> {
        let (dir,name)=self.resolve(path)?;
        let mut found=false;
        let normalized=alias(&name);
        for entry in dir.entries()?.flatten() {
            let other=entry.file_name();
            if alias(&other.to_string_lossy())==normalized {
                if found || other!=name.as_str() {bail!("Use the exact spelling of the filename.");}
                found=true;
            }
        }
        verified_file(&dir,&name)
    }
}

#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub struct Content {pub text:String,pub mode:u32}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Change {
    pub path:String,
    pub destination:Option<String>,
    pub before:Option<Content>,
    pub after:Option<Content>,
    pub selected:bool,
}

impl Change {
    pub fn verb(&self)->&'static str {
        if self.destination.is_some() {"Rename"} else if self.before.is_none() {"Create"}
        else if self.after.is_none() {"Remove"} else {"Edit"}
    }

    pub fn label(&self)->String {
        if let Some(to)=&self.destination {format!("{} → {to}",self.path)} else {self.path.clone()}
    }

    pub fn diff(&self)->String {
        let old=self.before.as_ref().map_or("",|v|v.text.as_str());
        let new=self.after.as_ref().map_or("",|v|v.text.as_str());
        let from=if self.before.is_none(){"/dev/null"}else{self.path.as_str()};
        let to=if self.after.is_none(){"/dev/null"}else{self.destination.as_deref().unwrap_or(&self.path)};
        if self.destination.is_some(){return format!("rename from {from}\nrename to {to}");}
        similar::TextDiff::from_lines(old,new).unified_diff().context_radius(3).header(from,to).to_string()
    }

    pub fn excerpt(&self)->Vec<(bool,String)> {
        if self.destination.is_some() {return vec![];}
        let before=self.before.as_ref().map_or("",|v|v.text.as_str());
        let after=self.after.as_ref().map_or("",|v|v.text.as_str());
        let first=before.split_inclusive('\n').zip(after.split_inclusive('\n'))
            .take_while(|(a,b)|a==b).map(|(line,_)|line.len()).sum::<usize>();
        let (a,b)=(&before[first..],&after[first..]);
        let tail=a.split_inclusive('\n').rev().zip(b.split_inclusive('\n').rev())
            .take_while(|(a,b)|a==b).map(|(line,_)|line.len()).sum::<usize>();
        let mut lines=Vec::new();
        for (added,body) in [(false,a),(true,b)] {
            let mut excerpt=body[..body.len()-tail].lines();
            for line in excerpt.by_ref().take(3) {
                let text=if line.is_empty() {"Blank line".to_owned()}else{
                    let mut chars=line.chars();
                    let mut text=chars.by_ref().take(170).collect::<String>();
                    if chars.next().is_some(){text.push('…');}
                    text
                };
                lines.push((added,text));
            }
            if excerpt.next().is_some() {lines.push((added,"… See exact changes for the remaining lines".to_owned()));}
        }
        lines
    }

    pub fn reversed(&self)->Self {
        Self { path:self.destination.clone().unwrap_or_else(||self.path.clone()),
            destination:self.destination.as_ref().map(|_|self.path.clone()), before:self.after.clone(),
            after:self.before.clone(),selected:true }
    }

    pub fn files(&self)->impl Iterator<Item=&str> {
        std::iter::once(self.path.as_str()).chain(self.destination.as_deref())
    }
}

/// Distinguish the package manager command a contributor invokes from
/// the underlying implementation in scripts. This never executes either.
pub fn package_commands(name:&str,text:&str)->Vec<String> {
    if Path::new(name).file_name().is_none_or(|n|n!="package.json") {return Vec::new();}
    let Ok(data)=serde_json::from_str::<serde_json::Value>(text) else {return Vec::new();};
    let Some((manager,_))=data["packageManager"].as_str().and_then(|v|v.split_once('@')) else {return Vec::new();};
    let Some(scripts)=data["scripts"].as_object() else {return Vec::new();};
    scripts.iter().filter(|(name,v)|v.is_string() && !name.is_empty() && !name.starts_with('-')
        && name.chars().all(|c|c.is_ascii_alphanumeric() || ".:_-".contains(c)))
        .filter_map(|(action,_)|match manager {
            "npm" if matches!(action.as_str(),"test"|"start"|"restart"|"stop")=>Some(format!("npm {action}")),
            "yarn"|"pnpm"=>Some(format!("{manager} {action}")),
            "npm"|"bun"=>Some(format!("{manager} run {action}")),
            _=>None,
        }).collect()
}

pub struct ProjectRun {
    pub project:Project,
    pub named:BTreeSet<String>,
    attempted:BTreeSet<String>,
    pub reads:BTreeMap<String,Content>,
    pub changes:Vec<Change>,
}

impl ProjectRun {
    pub fn new(project:Project,question:&str)->Self {
        let mut paths=Vec::new();
        let mut rest=question.trim_start();
        while !rest.is_empty() {
            // A picker can name a path containing spaces or quotes as one JSON string.
            if let Some(quoted)=rest.strip_prefix('@').filter(|s|s.starts_with('"')) {
                let mut strings=serde_json::Deserializer::from_str(quoted).into_iter::<String>();
                if let Some(Ok(path))=strings.next(){
                    paths.push(path);
                    rest=quoted[strings.byte_offset()..].trim_start();
                    continue;
                }
            }
            let end=rest.find(char::is_whitespace).unwrap_or(rest.len());
            let word=&rest[..end];
            rest=rest[end..].trim_start();
            let token=word.trim_matches(|c:char|matches!(c,','|'!'|'.'|';'|':'|'?'|'“'|'”'|'\''|'"'|'\x60'|'('|')'|'['|']'|'@'));
            if word.starts_with('@') || token.rsplit_once('.').is_some_and(|(base,ext)|!base.is_empty() && !ext.is_empty() && ext.chars().all(char::is_alphanumeric)){
                paths.push(token.to_owned());
            }
        }
        let named=paths.into_iter().filter(|path|path.split('/').all(allowed_part) &&
            project.resolve(path).ok().and_then(|(parent,name)|parent.symlink_metadata(name).ok())
            .is_some_and(|meta|ordinary(&meta) && meta.len()<=TEXT_LIMIT)).collect();
        Self{project,named,attempted:BTreeSet::new(),reads:BTreeMap::new(),changes:Vec::new()}
    }

    pub fn unread(&self)->Vec<&String> {
        self.named.difference(&self.attempted).collect()
    }

    pub fn tool(&mut self,tool:Tool)->Result<String>{
        use Tool::*;
        let project=&self.project;
        let prior=|path:&str|self.reads.get(path).cloned().context("Read this file before proposing a change.");
        let change=match tool {
            ListFiles{}=>return Ok(project.collect_files(TEXT_LIMIT,500)?.join("\n")),
            ReadFile{path}=>{
                self.attempted.insert(path.clone());
                let content=project.read(&path)?.context("File not found.")?;
                let visible=content.text.chars().take(24000).collect::<String>();
                let more=if visible.len()<content.text.len(){"\n[First 24,000 characters only]"}else{""};
                let commands=package_commands(&path,&content.text);
                let info=if commands.is_empty(){String::new()}else{format!("\nUser-facing commands for the declared package manager: {}. The scripts values are their implementations.",commands.iter().take(60).cloned().collect::<Vec<_>>().join(", "))};
                self.reads.insert(path.clone(),content);
                return Ok(format!("{path}\n{visible}{more}{info}"));
            }
            SearchFiles{query}=>{
                let needle=query.to_lowercase();
                let mut results=Vec::new();
                for path in project.collect_files(TEXT_LIMIT,500)? {
                    if let Ok(Some(file))=project.read_listed(&path) {
                        for (ix,line) in file.text.lines().enumerate().filter(|(_,line)|line.to_lowercase().contains(&needle)) {
                            results.push(format!("{}:{} {}",path,ix+1,line.chars().take(220).collect::<String>()));
                            if results.len()>=40 {return Ok(results.join("\n"));}
                        }
                    }
                }
                return Ok(results.join("\n"));
            }
            ProposeEdit{path,before,after}=>{
                let old=prior(&path)?;
                let normalize=|text:String|if old.text.contains("\r\n"){text.replace("\r\n","\n").replace('\n',"\r\n")}else{text};
                let (before,after)=(normalize(before),normalize(after));
                if before.is_empty() || old.text.matches(&before).count()!=1 || before==after {
                    let actual=old.text.chars().take(1500).collect::<String>();
                    bail!("The replacement must match one exact excerpt in {path} and change it. Copy the original words from {path}, not from another file. Here is the start of {path}:\n{actual}");
                }
                let new=Content{text:old.text.replacen(&before,&after,1),mode:old.mode};
                Change{path,before:Some(old),after:Some(new),destination:None,selected:true}
            }
            ProposeFile{path,content}=>Change{path,before:None,after:Some(Content{text:content,mode:0o600}),destination:None,selected:true},
            ProposeRename{path,destination}=>{
                let old=prior(&path)?;
                Change{path,before:Some(old.clone()),after:Some(old),destination:Some(destination),selected:true}
            }
            ProposeDelete{path}=>Change{before:Some(prior(&path)?),path,after:None,destination:None,selected:true},
        };
        if project.read_only {bail!("The project is read-only.");}
        if self.changes.iter().any(|c|c.files().any(|f|change.files().any(|new|alias(f)==alias(new)))) {
            bail!("This file already has a proposal. Present the current preview for review.");
        }
        project.preflight(&change)?;
        let name=change.label();
        self.changes.push(change);
        Ok(format!("Staged {name} for review. The original is unchanged. Ask the user to review."))
    }
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
pub enum ReviewState {
    Proposed,
    Applying,
    Saved,
    Discarded,
    Undoing,
    Undone,
    Conflict(String),
    Uncertain(String),
}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Review {
    pub changes:Vec<Change>,
    pub state:ReviewState,
    pub operation:String,
    pub identity:String,
    #[serde(default)] pub restoring:bool,
    #[serde(default,skip_serializing_if="Option::is_none")] pub warning:Option<String>,
    #[serde(default)] pub report:Option<crate::checks::Report>,
}

impl Review {
    pub fn description(&self,remainder:bool,stale:bool)->&'static str{
        match &self.state {
            ReviewState::Proposed if remainder=>"Remaining changes",
            ReviewState::Proposed=>"Review changes · Not saved yet",
            ReviewState::Applying=>"Saving changes…",
            ReviewState::Undoing=>"Restoring previous files…",
            ReviewState::Saved if stale=>"Saved earlier · Check current files",
            ReviewState::Saved=>"Files saved and verified",
            ReviewState::Undone=>"Original files restored",
            ReviewState::Discarded=>"Proposal discarded",
            ReviewState::Conflict(_)=>"Files need a new review",
            ReviewState::Uncertain(_)=>"Check the files before continuing",
        }
    }

    pub fn new(changes:Vec<Change>,identity:String)->Self {
        let operation=hash(serde_json::to_vec(&(fresh(),&changes)).unwrap_or_default());
        Self{changes,state:ReviewState::Proposed,operation,identity,restoring:false,warning:None,report:None}
    }
    pub fn revise(&mut self,change:Change) {
        self.warning=None;
        if let Some(item)=self.changes.iter_mut().find(|c|c.path==change.path) {*item=change;}
        else {self.changes.push(change);}
        self.operation=hash(serde_json::to_vec(&(fresh(),&self.changes)).unwrap_or_default());
    }

    pub fn interrupted(&mut self) {
        self.state=ReviewState::Uncertain("Cloak closed before verification finished. Reconnect the folder to compare the files. Nothing will be written.".into());
    }

    pub fn selected(&self,undo:bool)->Vec<Change> {
        let mut chosen:Vec<_>=self.changes.iter().filter(|c|c.selected).map(|c|if undo {c.reversed()}else{c.clone()}).collect();
        chosen.sort_by_key(|c|alias(&c.path));
        chosen
    }

    pub fn digest(&self,project:&Project, undo:bool)->String {
        // Operation is a hash of all original and proposed bytes. Names survive a receipt split.
        let selected:Vec<_>=self.changes.iter().filter(|c|c.selected).map(|c|c.path.as_str()).collect();
        hash(serde_json::to_vec(&(&self.operation,&project.identity,&project.generation,undo,selected)).unwrap_or_default())
    }
}

#[derive(Serialize,Deserialize)]
pub struct ProjectCommit {
    pub operation:String,
    pub project:Project,
    pub changes:Vec<Change>,
    pub undo:bool,
}

impl Project {
    pub fn preflight(&self,c:&Change)->Result<()> {
        if self.read_only {bail!("This folder is read-only.");}
        if self.read(&c.path)?!=c.before {bail!("{} changed outside Cloak.",c.path);}
        if c.before.as_ref().is_some_and(|b|b.mode & 0o222==0) {bail!("{} is read-only.",c.path);}
        if c.after.as_ref().is_some_and(|v|v.text.len() as u64>TEXT_LIMIT || v.text.contains('\0')) {bail!("This change is too large or contains binary data.");}
        if let Some(to)=&c.destination && (alias(to)==alias(&c.path) || self.read(to)?.is_some()) {
            bail!("The new name is already in use.");
        }
        Ok(())
    }

    fn applied(&self,c:&Change)->Result<bool> {
        if let Some(to)=&c.destination {return Ok(self.read(&c.path)?.is_none() && self.read(to)?==c.after);}
        Ok(self.read(&c.path)?==c.after)
    }

    pub(crate) fn apply_one(&self,c:&Change)->Result<()> {
        self.preflight(c)?;
        let (dir,name)=self.resolve(&c.path)?;
        let temp=format!(".cloak-{}",fresh());
        if let Some(to)=&c.destination {
            let (out,to_name)=self.resolve(to)?;
            move_new(&dir,&name,&out,&to_name)?;
            if verified_file(&out,&to_name)?!=c.after {
                move_new(&out,&to_name,&dir,&name)?;
                bail!("The file changed during the move.");
            }
        } else if let Some(next)=&c.after {
            let mut options=OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)] {
                use cap_std::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            let mut stage=dir.open_with(&temp,&options)?;
            let prep=(|| ->Result<()>{
                stage.write_all(next.text.as_bytes())?;
                #[cfg(unix)] {
                    use cap_std::fs::{PermissionsExt as _,Permissions};
                    stage.set_permissions(Permissions::from_mode(next.mode))?;
                }
                stage.sync_all()?;
                self.preflight(c)?;
                Ok(())
            })();
            drop(stage);
            if let Err(err)=prep {let _=dir.remove_file(&temp);return Err(err);}
            if c.before.is_none() {
                if let Err(err)=move_new(&dir,&temp,&dir,&name) {let _=dir.remove_file(&temp);return Err(err.into());}
            } else {
                #[cfg(any(target_os="macos",target_os="linux"))] {
                    use rustix::fs::{renameat_with,RenameFlags};
                    let swap=||renameat_with(&dir,temp.as_str(),&dir,name.as_str(),RenameFlags::EXCHANGE);
                    if let Err(e)=swap() {let _=dir.remove_file(&temp);return Err(e.into());}
                    if !matches!(verified_file(&dir,&temp),Ok(old) if old==c.before) {
                        if verified_file(&dir,&name)?==c.after {swap()?;let _=dir.remove_file(&temp);}
                        bail!("The original file changed while saving.");
                    }
                    dir.remove_file(&temp)?;
                }
                #[cfg(not(any(target_os="macos",target_os="linux")))] {
                    dir.rename(&temp,&dir,&name)?;
                }
            }
        } else {
            move_new(&dir,&name,&dir,&temp)?;
            if !matches!(verified_file(&dir,&temp),Ok(old) if old==c.before) {
                move_new(&dir,&temp,&dir,&name)?;
                bail!("The file changed before it could be removed.");
            }
            dir.remove_file(&temp)?;
        }
        if !self.applied(c)? {bail!("Couldn’t verify the saved file.");}
        Ok(())
    }
}

#[cfg(any(target_os="macos",target_os="linux"))]
fn move_new(a:&Dir,from:&str,b:&Dir,to:&str)->std::io::Result<()> {
    Ok(rustix::fs::renameat_with(a,from,b,to,rustix::fs::RenameFlags::NOREPLACE)?)
}
#[cfg(not(any(target_os="macos",target_os="linux")))]
fn move_new(a:&Dir,from:&str,b:&Dir,to:&str)->std::io::Result<()> {
    a.hard_link(from,b,to)?;
    a.remove_file(from)
}

impl ProjectCommit {
    pub fn outcome(&self)->ReviewState {
        if self.changes.iter().all(|c|self.project.applied(c).unwrap_or(false)) {
            if self.undo {ReviewState::Undone}else{ReviewState::Saved}
        } else if self.changes.iter().all(|c|self.project.preflight(c).is_ok()) {
            if self.undo {ReviewState::Saved} else {ReviewState::Proposed}
        } else {
            let status=self.changes.iter().map(|c|{
                let state=if self.project.applied(c).unwrap_or(false) {"matches the requested change"}
                    else if self.project.preflight(c).is_ok() {"unchanged"} else {"needs review"};
                format!("{} · {state}",c.path)
            }).collect::<Vec<_>>().join("\n");
            ReviewState::Uncertain(status)
        }
    }

    /// The library worker serializes all commits and records the intended bytes before the first write.
    pub fn commit(&self,library:&mut crate::library::Library)->ReviewState {
        for c in &self.changes {
            if let Err(e)=self.project.preflight(c) {return ReviewState::Conflict(format!("{e} No files were written."));}
        }
        if library.write("pending",&self.operation,self).is_err() {
            return ReviewState::Conflict("Couldn’t prepare recovery. No files were written.".into());
        }
        for (ix,c) in self.changes.iter().enumerate() {
            if let Err(e)=self.project.apply_one(c) {
                for saved in self.changes[..ix].iter().rev() {let _=self.project.apply_one(&saved.reversed());}
                let outcome=self.outcome();
                if !matches!(outcome,ReviewState::Uncertain(_)) {
                    if matches!((&outcome,self.undo),(ReviewState::Proposed,false)|(ReviewState::Saved,true)) {
                        return ReviewState::Conflict(format!("{e} The original contents are in place."));
                    }
                }
                return outcome;
            }
        }
        self.outcome()
    }
}
pub struct Comparison{
    pub proposal:Change,
    pub outside:String,
    pub overlap:bool,
    pub earlier:String,
}

impl Project{
    // Rebuild the preview against current bytes. Never write during comparison.
    pub fn compare(&self,mut proposal:Change)->Result<Comparison>{
        let current=self.read(&proposal.path)?;
        if current==proposal.before {
            self.preflight(&proposal)?;
            bail!("The file still matches the preview. No update needed.");
        }
        let Some(live)=current.as_ref() else{bail!("The file is missing. Choose a different file or prepare a new proposal.")};
        let outside=Change{destination:None,after:current.clone(),..proposal.clone()}.diff();
        let earlier=proposal.diff();
        let mut overlap=false;
        match (&proposal.before,&mut proposal.after) {
            (_,Some(new)) if proposal.destination.is_some()=>*new=live.clone(),
            (_,Some(new)) if new.text==live.text=>bail!("This change is already in the file. Leave it unselected or discard the proposal."),
            (before,Some(new))=>{
                let merged=before.as_ref().and_then(|old|{
                    // A last-line replacement and an independent append share a line boundary.
                    if old.text.ends_with('\n')&&new.text.ends_with('\n')&&let Some(extra)=live.text.strip_prefix(&old.text){
                        return Some(format!("{}{extra}",new.text));
                    }
                    if !old.text.is_empty()&&let Some(extra)=live.text.strip_suffix(&old.text)&&extra.ends_with('\n'){
                        return Some(format!("{extra}{}",new.text));
                    }
                    diffy::merge(&old.text,&live.text,&new.text).ok()
                });
                if merged.as_deref()==Some(&live.text){bail!("The current file already includes this change. Nothing to apply.")}
                overlap=merged.is_none();
                new.text=merged.unwrap_or_else(||live.text.clone());
                new.mode=live.mode;
            }
            (_,None)=>{}
        }
        proposal.before=current;
        self.preflight(&proposal)?;
        Ok(Comparison{proposal,outside,overlap,earlier})
    }
}
