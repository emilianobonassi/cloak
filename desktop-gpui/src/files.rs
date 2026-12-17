use crate::{chat::{Conversation,Source,Turn},profile::SaveState,project::{Project,ReviewState},library::Archive,Desk,ui::Context};
use anyhow::{anyhow,Result};
use cloak_core::{projects::ProjectProfile,rag::{self,LocalFolderRagIndex,RagFolderSummary,RagHit}};
use serde::{Deserialize,Serialize};
use std::{collections::{BTreeSet,HashMap},sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}}};

#[derive(Clone,Serialize,Deserialize,PartialEq,Eq)]
pub struct Origin {
    pub id:String,
    #[serde(alias="passage")] pub location:Option<Location>,
}
#[derive(Clone,Serialize,Deserialize,PartialEq,Eq)]
#[serde(untagged)]
pub enum Location{
    Passage(String,String),
    Media{path:String,digest:String},
}

pub fn note_key(project:&ProjectProfile)->String {
    format!("{}:{}",project.id,project.updated_at.timestamp_micros())
}

#[derive(Clone,Default,Serialize,Deserialize)]
pub struct Memory {
    pub key:String,
    pub about:String,
    pub notes:String,
}
impl Memory {
    pub fn empty(&self)->bool{self.about.is_empty()&&self.notes.is_empty()}
    pub fn sources(&self)->Vec<Source>{
        [("USER.md",&self.about),("MEMORY.md",&self.notes)].into_iter().filter(|(_,text)|!text.is_empty()).map(|(name,text)|
            Source{from_project:None,origin:Some(Origin{id:self.key.clone(),location:None}),name:name.into(),text:text.clone()}
        ).collect()
    }
}

#[derive(Clone,Serialize,Deserialize)]
pub enum Prior {Memory(Memory),Project(ProjectProfile)}

#[derive(Clone,Serialize,Deserialize,Default)]
#[serde(default)]
pub struct Collection {
    pub memory: Memory,
    pub inbox:Vec<cloak_core::PrivateInboxItem>,
    pub pages:Vec<crate::websites::Page>,
    pub voice:Vec<crate::voice::Note>,
    pub recipes:Vec<crate::recipes::Recipe>,
    pub history: Vec<(chrono::DateTime<chrono::Utc>,Prior)>,
    pub folders:Vec<Project>,
    pub projects:Vec<ProjectProfile>,
}

impl Collection {
    pub fn remember(&mut self,prior:Prior){
        self.history.insert(0,(chrono::Utc::now(),prior));
        self.history.truncate(cloak_core::knowledge_history::MAX_KNOWLEDGE_SNAPSHOTS);
    }
    pub fn remove_folder(&mut self,id:&str){
        self.folders.retain(|p|p.generation!=id);
        for project in &mut self.projects{project.approved_folders.retain(|key|key!=id);}
    }
    pub fn folder(&self,id:&str)->Option<&Project> {self.folders.iter().find(|p|p.generation==id)}
    pub fn allows(&self,scope:Option<&str>,id:&str)->bool {
        if let Some(key)=scope {
            return self.projects.iter().any(|p|p.id.to_string()==key &&
                (note_key(p)==id || (p.approved_folders.iter().any(|f|f==id) && self.folder(id).is_some())));
        }
        self.valid(id)
    }
    pub fn valid(&self,id:&str)->bool {
        self.valid_note(id) || self.allows_voice(id) || self.pages.iter().any(|page|page.id==id) || self.folder(id).is_some() || (!self.memory.empty() && self.memory.key==id) || self.projects.iter().any(|p|note_key(p)==id)
    }
}

#[derive(Default)]
pub struct Files {
    pub data:Collection,
    pub indexes:HashMap<String,Index>,
    pub version:u64,
    pub state:SaveState,
    revision:u64,
}

pub enum Index {
    Reading(Arc<AtomicBool>),
    Ready(RagFolderSummary,Arc<Mutex<LocalFolderRagIndex>>),
    Failed(String),
}

impl Drop for Index {
    fn drop(&mut self){
        if let Self::Reading(active)=self {active.store(false,Ordering::Release);}
    }
}

pub struct Citation {
    folder:Project,
    location:Location,
    text:String,
}

impl Citation {
    pub fn for_hit(folder:&Project,source:&Source)->Option<Self>{
        let origin=source.origin.as_ref()?;
        let location=origin.location.clone()?;
        (folder.generation==origin.id).then(||Self{folder:folder.clone(),location,text:source.text.clone()})
    }
    pub fn check(&self)->Result<()> {
        let valid=||->Result<bool>{
            let project=self.folder.reopen(self.folder.path.clone())?;
            match &self.location{
                Location::Passage(path,citation)=>Ok(rag::verify_open_passage(project.root()?,path,citation,&self.text)?),
                Location::Media{path,digest}=>Ok(crate::project::hash(project.media_bytes(path)?)==*digest)
            }
        };
        if !valid().unwrap_or(false) {return Err(match self.location { Location::Media{..}=>anyhow!("The media file changed or moved. Rescan its folder and choose it again."),Location::Passage(..)=>anyhow!("A source has changed or moved. Refresh the folder and choose the passage again.") });}
        Ok(())
    }
}

pub type Page = Vec<(String,RagHit)>;

impl Files {
    pub fn loading()->Self {Self{state:SaveState::Loading,..Default::default()}}

    pub fn query(&self,scope:Option<&str>,project:Option<&str>,query:String,start:usize,size:usize,prefix:bool)
        ->impl FnOnce()->Result<Page>+Send+'static+use<> {
        let data=&self.data;
        let mut folders=Vec::new();
        for folder in &data.folders {
            let id=&folder.generation;
            if scope.is_some_and(|s|s!=id) || project.is_some_and(|p|!data.projects.iter().any(|v|v.id.to_string()==p && v.approved_folders.contains(id))){continue;}
            if let Some(Index::Ready(summary,index))=self.indexes.get(id) {
                folders.push((id.clone(),summary.id.clone(),summary.chunk_count,index.clone()));
            }
        }
        move || {
            let mut results=Page::new();
            let mut skip=start;
            for (id,key,n,index) in folders {
                let db=index.lock().map_err(|_|anyhow!("Refresh the folder to search it again."))?;
                let hits=if query.is_empty(){
                    if skip>=n {skip-=n;continue;}
                    db.passages(&key,std::mem::take(&mut skip),size-results.len())?
                }else{
                    db.search_passages(Some(&key),&query,start+size,prefix)?
                };
                results.extend(hits.into_iter().map(|h|(id.clone(),h)));
                if query.is_empty() && results.len()>=size {break;}
            }
            if !query.is_empty(){
                results.sort_by(|a,b|b.1.score.total_cmp(&a.1.score));
                results=results.into_iter().skip(start).take(size).collect();
            }
            Ok(results)
        }
    }

    pub fn citations(&self,chat:&Conversation,history:&[&Turn])->Result<(BTreeSet<String>,Vec<Citation>),&'static str> {
        let mut keys=BTreeSet::new();
        let mut checks=vec![];
        for t in history{
            keys.extend(t.preferences.documents.iter().cloned());
        }
        for source in &chat.sources {
            let origin=&source.origin;
            let Some(origin)=origin else{continue;};
            keys.insert(origin.id.clone());
            if origin.location.is_some() && let Some(folder)=self.data.folder(&origin.id) && let Some(check)=Citation::for_hit(folder,source){
                checks.push(check);
            }
        }
        if keys.iter().any(|k|!self.data.allows(chat.scope.as_deref(),k)) {return Err("A source is unavailable. Reopen it in Local to continue.");}
        Ok((keys,checks))
    }
}
impl Desk {
    pub fn load_files(archive:&Archive,cx:&mut Context<Self>){
        archive.load(cx,|lib|lib.read_or_default("local","folders"),|d,result,cx|match result{
            Ok(data)=>{
                d.files.state=SaveState::Ready;
                d.files.data=data;
                d.apps.sync_projects(&d.files.data.projects);
                d.revoke_documents(cx);
                for folder in d.files.data.folders.clone(){d.refresh_folder(&folder.generation,cx);}
            }
            Err(state)=>d.files.state=state,
        });
    }

    pub fn change_files(&mut self,cx:&mut Context<Self>,edit:impl FnOnce(&mut Collection)){
        if !self.files.state.available(){return;}
        let files=&mut self.files;
        edit(&mut files.data);
        self.apps.sync_projects(&files.data.projects);
        files.indexes.retain(|id,_|files.data.folder(id).is_some());
        files.revision+=1;
        files.version+=1;
        self.persist_files(cx);
        self.revoke_documents(cx);
    }

    pub fn persist_files(&mut self,cx:&mut Context<Self>){
        self.files.state=SaveState::Saving;
        let value=self.files.data.clone();
        self.archive.save(cx,self.files.revision,|d|(d.files.revision,&mut d.files.state),move|lib|lib.write("local","folders",&value));
    }

    pub fn revoke_documents(&mut self,cx:&mut Context<Self>){
        if !self.files.state.available(){return;}
        if matches!(&self.audio,crate::voice::Audio::Working(active) if active.media.as_ref().is_some_and(|id|self.files.data.folder(id).is_none())){
            self.audio=crate::voice::Audio::Idle;
        }
        let affected=self.chats.items.values().filter_map(|chat|{
            let revoked=|key:&str|!self.files.data.allows(chat.scope.as_deref(),key);
            let turns=chat.turns.iter().enumerate().filter_map(|(ix,t)|
                (!t.preferences.withdrawn && t.preferences.documents.iter().any(|key|revoked(key))).then_some(ix)).collect::<Vec<_>>();
            let stop=chat.running() && turns.last().is_some_and(|ix|*ix+1==chat.turns.len());
            let removed=chat.sources.iter().filter_map(|f|f.origin.as_ref().filter(|o|revoked(&o.id)).map(|o|o.id.clone())).collect::<BTreeSet<_>>();
            (!turns.is_empty() || !removed.is_empty()).then_some((chat.id.clone(),turns,stop,removed))
        }).collect::<Vec<_>>();
        for (id,turns,stop,removed) in affected {
            if stop {self.stop_chat(&id,cx);}
            self.edit_chat(&id,false,cx,|chat|{
                chat.sources.retain(|s|s.origin.as_ref().is_none_or(|o|!removed.contains(&o.id)));
                for ix in turns {
                    chat.modified_turn=Some(chat.modified_turn.map_or(ix,|prior|prior.min(ix)));
                    let t=&mut chat.turns[ix];
                    t.preferences.withdrawn=true;
                    t.sources.retain(|s|s.origin.is_none());
                    if let Some(r)=t.review.as_mut() && r.state==ReviewState::Proposed {
                        r.state=ReviewState::Discarded;
                        r.changes.clear();
                    }
                }
            });
        }
    }

    pub fn refresh_folder(&mut self,id:&str,cx:&mut Context<Self>){
        let Some(folder)=self.files.data.folder(id).cloned() else{return;};
        let id=id.to_owned();
        let active=Arc::new(AtomicBool::new(true));
        self.files.indexes.insert(id.clone(),Index::Reading(active.clone()));
        self.files.version+=1;
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let token=active.clone();
            let result=smol::unblock(move||->Result<Index>{
                let opened=folder.reopen(folder.path.clone())?;
                let mut db=LocalFolderRagIndex::in_memory()?;
                let summary=db.index_open_folder(&folder.path,opened.root()?,||token.load(Ordering::Acquire))?;
                opened.root()?;
                Ok(Index::Ready(summary,Arc::new(Mutex::new(db))))
            }).await;
            let _=weak.update(cx,|d,cx|{
                if !active.load(Ordering::Acquire){return;}
                let index=result.unwrap_or_else(|_|Index::Failed("Can’t read this folder. Reconnect the original and refresh, or remove it.".into()));
                d.files.indexes.insert(id,index);
                d.files.version+=1;
                cx.notify();
            });
        }).detach();
    }
}
