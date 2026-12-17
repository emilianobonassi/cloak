use crate::{
    Desk,chat::{Conversation,Outcome,fresh},files::{Collection,Index,Memory},library::{self,Library},
    notebook::Studio,profile::{CATEGORIES,Item,Profile},project::{Project,hash},ui::*
};
use cloak_core::{library_archive::{self as archive,IntelligenceBundle},storage,ai_profile::{AiProfileData,AiProfileEntry,AiProfileEntryStatus}};
use anyhow::{Result,bail,ensure,Context as _};
use chrono::{DateTime,Utc};
use serde::{Deserialize,Serialize};
use std::{collections::{BTreeMap,BTreeSet,HashMap},fs,path::{Path,PathBuf},sync::{Arc,Mutex}};
use zeroize::Zeroizing;
use uuid::Uuid;

#[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord)]
pub enum Set{Personal,Projects,Inbox,Notebooks,Chats}
impl Set{
    pub const ALL:[Self;5]=[Self::Personal,Self::Projects,Self::Inbox,Self::Notebooks,Self::Chats];
    pub fn title(self)->&'static str{
        match self{Self::Personal=>"AI Profile and memory",Self::Projects=>"Projects and recipes",Self::Inbox=>"Inbox, websites and voice notes",Self::Notebooks=>"Notebooks and runs",Self::Chats=>"Saved chats and drafts"}
    }
}

#[derive(Clone,Default,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
struct Desktop {
    profile:Option<Profile>,
    guides:BTreeMap<String,String>,
    memory_id:Option<String>,
    pages:Vec<crate::websites::Page>,
    voice:Vec<crate::voice::Note>,
    studio:Studio,
    chats:Vec<Conversation>,
}
#[derive(Deserialize,Default)]
struct Extra{#[serde(default)] desktop:Desktop}

pub struct Contents {
    profile:Profile, data:Collection, extras:Desktop,
    pub date:Option<DateTime<Utc>>,pub source:Option<archive::Collection>,
    pub format:u8, pub skipped:usize,
}
impl Contents{
    pub fn totals(&self)->[usize;5]{
        [self.profile.items.len()+usize::from(!self.data.memory.empty()),self.data.projects.len()+self.data.recipes.len(),
        self.data.inbox.len()+self.extras.voice.len()+self.extras.pages.len(),self.extras.studio.books.len(),self.extras.chats.len()]
    }
    pub fn summary(&self)->String{
        let mut parts=self.totals().into_iter().zip(Set::ALL).filter(|(n,_)|*n>0)
            .map(|(n,kind)|format!("{} · {}",number(n),kind.title())).collect::<Vec<_>>();
        if let Some(files)=&self.source{parts.push(count(files.file_count(),"source file","source files"));}
        parts.join("\n")
    }
}
fn detach(chat:&mut Conversation){
    chat.project=None;
    chat.queued=None;
    chat.saved=true;
    for t in &mut chat.turns{
        t.review=None;t.receipts.clear();
        if t.outcome==Outcome::Working{t.outcome=Outcome::Interrupted;}
    }
}

pub struct Selection {
    pub sets:BTreeSet<Set>,
    pub folder:Option<String>,
}
impl Default for Selection{
    fn default()->Self{
        Self{sets:Set::ALL.into_iter().filter(|k|*k!=Set::Chats).collect(),folder:None}
    }
}
pub struct Folder{
    handle:Project,key:String,index:Arc<Mutex<cloak_core::rag::LocalFolderRagIndex>>,
}
pub struct Capture{
    bundle:IntelligenceBundle,extras:Desktop,folder:Option<Folder>,
}
impl Desk{
    pub fn backup_counts(&self)->[usize;5]{
        let c=&self.files.data;
        [self.profile.items.len()+usize::from(!c.memory.empty()),c.projects.len()+c.recipes.len(),
         c.inbox.len()+c.pages.len()+c.voice.len(),self.studio.books.len(),self.chats.items.values().filter(|c|c.saved&&!c.deleting&&c.started()).count()]
    }
    pub fn capture(&self,request:&Selection)->Result<Capture>{
        let wants=|key|request.sets.contains(&key);
        let c=&self.files.data;
        let mut bundle=IntelligenceBundle{profile:AiProfileData::default(),user_memory:String::new(),notes_memory:String::new(),projects:vec![],
            recipes:vec![],inbox_items:None,exported_at:Utc::now()};
        let mut extras=Desktop::default();
        if wants(Set::Personal)||wants(Set::Projects)||wants(Set::Inbox){
            ensure!(self.files.state.available(),"Wait for the local library to open.");
        }
        if wants(Set::Personal){
            ensure!(self.profile.state.available(),"Wait for AI Profile to open.");
            let p=&self.profile;
            bundle.user_memory=c.memory.about.clone();
            bundle.notes_memory=c.memory.notes.clone();
            extras.memory_id=Some(c.memory.key.clone());
            extras.profile=Some(p.clone());
            bundle.profile.enabled_categories.retain(|cat|!p.disabled.contains(cat));
            for item in &p.items{
                if let Some(g)=&item.guide{extras.guides.insert(g.digest.clone(),g.body.clone());}
                else if item.scope.is_none(){
                    bundle.profile.entries.push(AiProfileEntry{id:Uuid::parse_str(&item.id).unwrap_or_else(|_|Uuid::new_v4()),category:item.category,
                        text:item.text.clone(),status:if item.enabled{AiProfileEntryStatus::Approved}else{AiProfileEntryStatus::Pending},
                        source:item.source.clone(),created_at:item.updated,updated_at:item.updated});
                }
            }
        }
        if wants(Set::Projects){
            bundle.projects=c.projects.clone();
            for p in &mut bundle.projects{p.approved_folders.clear();}
            bundle.recipes=c.recipes.iter().map(serde_json::to_value).collect::<Result<_,_>>()?;
        }
        if wants(Set::Inbox){
            bundle.inbox_items=Some(c.inbox.clone());
            extras.pages=c.pages.clone();
            extras.voice=c.voice.clone();
        }
        if wants(Set::Notebooks){
            ensure!(self.studio.available(),"Wait for notebooks to open.");
            extras.studio=self.studio.clone();
        }
        if wants(Set::Chats){
            ensure!(!self.chats.loading(),"Wait for saved chats to open.");
            extras.chats=self.chats.items.values().filter(|v|v.saved&&!v.deleting&&v.started()).cloned().collect();
            for chat in &mut extras.chats{detach(chat);}
        }
        let folder=if let Some(id)=&request.folder{
            let Some(Index::Ready(summary,index))=self.files.indexes.get(id)else{bail!("Refresh this folder in Files & Search.");};
            Some(Folder{handle:c.folder(id).context("Folder access changed.")?.clone(),key:summary.id.clone(),index:index.clone()})
        }else{None};
        Ok(Capture{bundle,extras,folder})
    }
}
impl Capture{
    pub fn seal(self,password:&str)->Result<Zeroizing<Vec<u8>>>{
        let files=if let Some(f)=self.folder{
            f.handle.root()?;
            let mut index=f.index.lock().map_err(|_|anyhow::anyhow!("Reopen this folder and try again."))?;
            let collection=archive::Collection::from_folder(&mut index,&f.key).map_err(anyhow::Error::msg)?;
            f.handle.root()?;
            Some(collection)
        }else{None};
        let mut payload=archive::portable_archive_payload(&self.bundle,files);
        payload["desktop"]=serde_json::to_value(self.extras)?;
        let plain=Zeroizing::new(serde_json::to_vec(&payload)?);
        let encrypted=archive::seal_raw_envelope(2,password,&plain).map_err(anyhow::Error::msg)?;
        ensure!(encrypted.len()<=archive::ARCHIVE_LIMIT,"This backup is over 128 MB. Select fewer items or export the folder separately.");
        let (_,opened)=archive::open_raw_envelope(&encrypted,password).map_err(anyhow::Error::msg)?;
        ensure!(Zeroizing::new(opened).as_slice()==plain.as_slice(),"Couldn’t verify this backup.");
        Ok(Zeroizing::new(encrypted))
    }
}

pub fn read(path:&Path,password:&str)->Result<Contents>{
    let encrypted=library::source_file(path,archive::ARCHIVE_LIMIT as u64,&["cloaklibrary"]).context("Choose an existing .cloaklibrary file up to 128 MB.")?;
    let (version,plain)=archive::open_raw_envelope(&encrypted,password).map_err(anyhow::Error::msg)?;
    let plain=Zeroizing::new(plain);
    let opened=archive::parse_opened_archive(version,&plain).map_err(anyhow::Error::msg)?;
    let mut extra=serde_json::from_slice::<Extra>(&plain).context("The desktop records are damaged.")?.desktop;
    let mut profile=extra.profile.take().unwrap_or_default();
    let mut data=Collection::default();
    let mut date=None;
    let mut skipped=0;
    if let Some(bundle)=opened.intelligence{
        date=Some(bundle.exported_at);
        if profile.items.is_empty(){
            profile.disabled=CATEGORIES.into_iter().filter(|c|!bundle.profile.enabled_categories.contains(c)).collect();
            for e in bundle.profile.entries{
                let mut item=Item::new(e.text,e.category,e.source);
                item.id=e.id.to_string();
                item.enabled=e.status==AiProfileEntryStatus::Approved;
                item.updated=e.updated_at;
                profile.items.push(item);
            }
        }
        for item in &mut profile.items{
            if let Some(g)=&mut item.guide{
                let text=extra.guides.get(&g.digest).context("An included guide is missing.")?;
                ensure!(hash(text)==g.digest,"A guide’s contents don’t match the backup.");
                g.body=text.clone();
            }
        }
        data.memory=Memory{key:extra.memory_id.take().unwrap_or_else(fresh),about:bundle.user_memory,notes:bundle.notes_memory};
        data.projects=bundle.projects;
        for p in &mut data.projects{p.approved_folders.clear();}
        data.inbox=bundle.inbox_items.unwrap_or_default();
        for mut v in bundle.recipes{
            if let Some(o)=v.as_object_mut(){o.entry("id").or_insert_with(||serde_json::Value::String(fresh()));}
            match serde_json::from_value(v){Ok(recipe)=>data.recipes.push(recipe),Err(_)=>skipped+=1}
        }
    }
    for book in &mut extra.studio.books{book.pending=false;}
    let mut ids=BTreeSet::new();
    for chat in &mut extra.chats{
        let id=Uuid::parse_str(&chat.id).context("A saved chat has an invalid identifier.")?;
        ensure!(ids.insert(id),"This archive has two copies of the same chat.");
        chat.id=id.to_string();
        detach(chat);
    }
    Ok(Contents{date,source:opened.collection,format:version,profile,data,extras:extra,skipped})
}
/// A workspace has a private, stable path from the first encrypted write. Only advertise it after reopening every record.
#[derive(Serialize,Deserialize,Clone)]
pub struct CopyInfo {pub id:Uuid,pub when:DateTime<Utc>,pub folder:Option<String>}
impl CopyInfo{
    pub fn path(&self,home:&Path)->PathBuf{home.join("recovered").join(self.id.to_string())}
    pub fn title(&self)->String{format!("{} · {}",self.when.with_timezone(&chrono::Local).format("%b %-d, %Y %H:%M"),&self.id.simple().to_string()[..6])}
    pub fn list(home:&Path)->Vec<Self>{
        let mut list=Vec::new();
        for dir in fs::read_dir(home.join("recovered")).into_iter().flatten().flatten(){
            let meta=dir.path().join("copy.json");
            if let Ok(Some(bytes))=storage::read_bounded_regular_file_if_present(&meta,4096,"Restored workspace")
                && let Ok(info)=serde_json::from_slice::<CopyInfo>(&bytes) && info.path(home)==dir.path(){
                list.push(info);
            }
        }
        list.sort_by_key(|v|std::cmp::Reverse(v.when));
        list
    }
}

pub struct Copies{
    pub parent:Option<Entity<Desk>>,
    pub list:Vec<CopyInfo>,
    pub live:HashMap<Uuid,WeakEntity<Desk>>,
}
impl Copies{
    pub fn new(root:&Path)->Self{Self{parent:None,list:CopyInfo::list(root),live:HashMap::new()}}
}

fn same<T:Serialize>(a:&T,b:&T)->Result<()>{
    ensure!(serde_json::to_vec(a)?==serde_json::to_vec(b)?,"Recovered records changed during verification.");
    Ok(())
}
impl Contents{
    pub fn restore(mut self,home:&Path)->Result<CopyInfo>{
        let mut info=CopyInfo{id:Uuid::new_v4(),when:Utc::now(),folder:None};
        let dir=info.path(home);
        storage::reject_symlink_path(&dir)?;
        storage::make_owner_only_dir(dir.parent().unwrap())?;
        fs::create_dir(&dir)?;
        storage::make_owner_only_dir(&dir)?;
        let mut lib=Library::new(dir.clone());
        self.data.voice=std::mem::take(&mut self.extras.voice);
        self.data.pages=std::mem::take(&mut self.extras.pages);
        self.profile.save(&mut lib)?;
        lib.write("local","folders",&self.data)?;
        lib.write("local","studio",&self.extras.studio)?;
        for chat in &self.extras.chats{lib.write("chats",&chat.id,chat)?;}
        drop(lib);
        let mut reopen=Library::new(dir.clone());
        same(&self.profile,&Profile::load(&mut reopen)?)?;
        same(&self.data,&reopen.read("local","folders")?)?;
        same(&self.extras.studio,&reopen.read("local","studio")?)?;
        for chat in &self.extras.chats{same(chat,&reopen.read("chats",&chat.id)?)?;}
        if let Some(files)=self.source{
            let path=files.restore(&dir).map_err(anyhow::Error::msg)?;
            info.folder=path.file_name().map(|s|s.to_string_lossy().into_owned());
        }
        storage::write_owner_only_atomically(&dir.join("copy.json"),&serde_json::to_vec(&info)?)?;
        Ok(info)
    }
}
