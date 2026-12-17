//! A selected export is a snapshot. Copy only the conversations the user
//! reviewed and selected. Source IDs and history never become live app grants.
use crate::{Area,Workspace,chat::{Conversation,Mode,Outcome,Turn},ui::*};
use chrono::{DateTime,Local,Utc};
use serde::{Deserialize,Serialize};
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,HashMap,HashSet},path::{Path,PathBuf},sync::{Arc,atomic::{AtomicBool,Ordering}}};
use uuid::Uuid;

mod decode;
mod inventory;
mod transfer;
mod view;

#[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord,Serialize,Deserialize)]
enum Format{Mac,Desktop,Trace,Recipe}
impl Format{
    fn label(self)->&'static str{
        match self{Self::Mac=>"Mac",Self::Desktop=>"Windows / Linux",Self::Trace=>"Cloak trace",Self::Recipe=>"Training export"}
    }
}

#[derive(Clone,Serialize,Deserialize)]
struct Link{id:String,title:String}

#[derive(Clone,Serialize,Deserialize)]
struct Attachment{
    id:String,name:String,kind:String,detail:String,truncated:bool,
}

/// Metadata only. Do not deserialize raw application messages, model requests,
/// tool parameters, paths to files or approval receipts from an old export.
#[derive(Clone,Default,Serialize,Deserialize)]
struct Note{
    id:String,at:Option<i64>,route:String,model:String,rewritten:String,files:Vec<Attachment>,
    agent:bool,steps:usize,
    #[serde(default,skip_serializing_if="Option::is_none")] ended:Option<End>,
}
#[derive(Clone,Copy,Serialize,Deserialize)]
enum End{Blocked,Stopped,Failed}
impl End{
    fn message(self)->&'static str{
        match self{
            Self::Blocked=>"The original app blocked this reply.",
            Self::Stopped=>"The reply was stopped in the original chat.",
            Self::Failed=>"The reply failed in the original chat.",
        }
    }
}
#[derive(Clone,Default,Serialize,Deserialize)]
struct Pair{user:Option<Note>,assistant:Option<Note>}

#[derive(Clone,Serialize,Deserialize)]
pub struct Record{
    format:Format,
    original:String,
    digest:String,
    created:i64,
    imported:i64,
    saving:Option<bool>,
    route:String,
    model:String,
    continued:Option<Link>,
    summary:String,
    through:String,
    summarized:Option<u64>,
    draft_files:Vec<Attachment>,
    notes:BTreeMap<String,Pair>,
}

impl Record{
    pub fn contains(&self,turn_id:&str)->bool{self.notes.contains_key(turn_id)}
    fn messages(&self)->usize{
        self.notes.values().map(|p|usize::from(p.user.is_some())+usize::from(p.assistant.is_some())).sum()
    }
    fn files(&self)->usize{
        self.draft_files.len()+self.notes.values().flat_map(|p|p.user.iter().chain(p.assistant.iter())).map(|n|n.files.len()).sum::<usize>()
    }
}

fn identifier(digest:&[u8])->String{
    let mut b=[0u8;16];
    b.copy_from_slice(&digest[..16]);
    b[6]=b[6]&0x0f|0x80;
    b[8]=b[8]&0x3f|0x80;
    Uuid::from_bytes(b).to_string()
}
fn when(ms:i64)->String{
    DateTime::<Utc>::from_timestamp_millis(ms).map_or("Date unavailable".into(),
        |time|time.with_timezone(&Local).format("%b %-d, %Y · %H:%M").to_string())
}


#[derive(Clone,Copy,PartialEq)]
enum Filter{All,New,Changed,Known,Drafts,Issues}

#[derive(Clone,Copy,PartialEq)]
enum Match{New,Changed,Known}

type Copies=HashMap<String,Vec<usize>>;
struct Batch{
    inventory:inventory::Inventory,
    key:String,
    copies:Copies,
    occupied:HashSet<String>,
    selected:HashMap<String,Match>,
}
impl Batch{
    fn new(inventory:inventory::Inventory)->Self{
        let mut copies=Copies::new();
        let mut hash=Sha256::new();
        hash.update(b"cloak-import-v1");
        for (i,c)in inventory.rows.iter().enumerate(){
            hash.update(c.id.as_bytes());
            copies.entry(c.legacy.as_ref().unwrap().original.clone()).or_default().push(i);
        }
        Self{inventory,key:hex::encode(hash.finalize()),copies,occupied:HashSet::new(),selected:HashMap::new()}
    }
    fn selection(&self,known:&LocalCopies)->Vec<Arc<Conversation>>{
        self.inventory.rows.iter().filter(|c|self.selected.get(&c.id)==Some(&known.classify(c,self))).cloned().collect()
    }
    fn reset(&mut self,known:&LocalCopies){
        self.selected=self.inventory.rows.iter().filter(|c|known.classify(c,self)==Match::New)
            .map(|c|(c.id.clone(),Match::New)).collect();
    }
}

#[derive(Default)]
struct LocalCopies<'a>{
    originals:HashMap<&'a str,Vec<&'a Conversation>>,
    versions:HashMap<&'a str,&'a Conversation>,
}
impl<'a> LocalCopies<'a>{
    fn new(d:&'a crate::Desk)->Self{
        let mut index=Self::default();
        for c in d.chats.items.values().filter(|c|!c.deleting){
            if let Some(origin)=&c.legacy{
                index.originals.entry(&origin.original).or_default().push(c);
                index.versions.insert(&origin.digest,c);
            }
        }
        for copies in index.originals.values_mut(){
            copies.sort_unstable_by(|a,b|a.legacy.as_ref().unwrap().imported.cmp(&b.legacy.as_ref().unwrap().imported).then_with(||a.id.cmp(&b.id)));
        }
        index
    }
    fn classify(&self,c:&Conversation,batch:&Batch)->Match{
        let origin=c.legacy.as_ref().unwrap();
        if self.versions.contains_key(origin.digest.as_str()){Match::Known}
        else if batch.occupied.contains(&c.id)||self.originals.contains_key(origin.original.as_str())||batch.copies[&origin.original].len()>1{Match::Changed}
        else{Match::New}
    }
}

#[derive(Clone,PartialEq)]
enum Pick{Incoming(usize),Saved(String)}
struct Detail{
    pick:Pick,turn:Option<usize>,details:Option<bool>,return_at:Point<Pixels>,
}

enum Operation{
    Reading{cancel:Arc<AtomicBool>,_task:Task<()>},
    Writing{cancel:Arc<AtomicBool>,done:usize,total:usize},
}
impl Operation{
    fn cancel(&self)->&AtomicBool{match self{Self::Reading{cancel,..}|Self::Writing{cancel,..}=>cancel}}
}
pub struct Legacy{
    batch:Option<Batch>,
    operation:Option<Operation>,
    detail:Option<Detail>,
    browse:Browse,
    jump:Entity<InputState>,
    filter:Filter,
    note:Option<String>,
    waiting:bool,
    pending:HashMap<String,transfer::Pending>,
}
impl Drop for Legacy{
    fn drop(&mut self){
        if let Some(op)=&self.operation{op.cancel().store(true,Ordering::Release);}
    }
}
impl Legacy{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let jump=cx.new(|cx|InputState::new(w,cx).placeholder("Turn #"));
        cx.subscribe_in(&jump,w,|s,_,e,w,cx|match e{
            InputEvent::PressEnter{..}=>s.jump_legacy(w,cx),
            InputEvent::Change=>cx.notify(),
            _=>{}
        }).detach();
        cx.on_app_quit(|s,_|{
            if let Some(op)=&s.legacy.operation{op.cancel().store(true,Ordering::Release);}
            async{}
        }).detach();
        let weak=cx.weak_entity();
        cx.defer(move|cx|{let _=weak.update(cx,|s,cx|s.legacy_pending(cx));});
        Self{batch:None,operation:None,detail:None,jump,browse:Browse::new(w,cx),filter:Filter::All,
            note:None,waiting:true,pending:HashMap::new()}
    }
    fn reset(&mut self,w:&mut Window,cx:&mut Context<Workspace>){
        self.filter=Filter::All;self.browse.reset();
        self.browse.field.update(cx,|v,cx|v.set_value("",w,cx));
        self.jump.update(cx,|v,cx|v.set_value("",w,cx));
        self.detail=None;self.note=None;
    }
}
fn pick_source(folder:bool,cx:&mut App)->impl Future<Output=Result<Option<PathBuf>,String>>+Send+'static{
    let picker=cx.prompt_for_paths(PathPromptOptions{
        directories:folder,files:!folder,multiple:false,prompt:Some("Review chats".into()),
    });
    async move{
        match picker.await{
            Ok(Ok(paths))=>Ok(paths.and_then(|mut v|v.pop())),
            _=>Err("Couldn’t open the file picker. Try again.".into()),
        }
    }
}
impl Workspace{
    fn legacy_top(&self){
        if self.route==Area::Local.at("legacy"){self.scroll.set_offset(point(px(0.),px(0.)));}
    }
    fn choose_legacy(&mut self,folder:bool,w:&mut Window,cx:&mut Context<Self>){
        let picker=pick_source(folder,cx);
        let d=self.desk.read(cx);
        let incomplete=(d.chats.failed()>0).then(||d.archive.clone());
        let cancel=Arc::new(AtomicBool::new(false));
        let stop=cancel.clone();
        let job=cx.spawn_in(w,async move|weak,cx|{
            let mut result=match picker.await{
                Ok(Some(path))=>smol::unblock(move||inventory::scan(&path,&stop).map(Batch::new)).await.map(Some),
                other=>other.map(|_|None),
            };
            if let Ok(Some(batch))=&mut result&&let Some(archive)=incomplete{
                batch.occupied=archive.run(|lib|lib.ids("chats").unwrap_or_default().into_iter().collect())
                    .recv().await.unwrap_or_default();
            }
            let _=weak.update_in(cx,|s,w,cx|{
                let op=s.legacy.operation.take();
                if op.is_some_and(|op|op.cancel().load(Ordering::Acquire)){
                    s.legacy.note=Some("Review cancelled. No chats were imported.".into());cx.notify();return;
                }
                match result{
                    Ok(Some(mut batch))=>{
                        let d=s.desk.read(cx);
                        batch.occupied.retain(|id|!d.chats.items.contains_key(id));
                        let copies=LocalCopies::new(d);
                        if let Some(prior)=s.legacy.pending.get(&batch.key){
                            prior.reselect(&mut batch,&copies);
                        }else{batch.reset(&copies);}
                        s.legacy.reset(w,cx);
                        s.legacy.batch=Some(batch);s.legacy_top();
                    }
                    Ok(None)=>{}
                    Err(e)=>s.legacy.note=Some(e),
                }
                cx.notify();
            });
        });
        self.legacy.note=None;
        self.legacy.operation=Some(Operation::Reading{cancel,_task:job});self.legacy_top();cx.notify();
    }
    fn inspect_legacy(&mut self,pick:Pick,turn:Option<usize>,w:&mut Window,cx:&mut Context<Self>){
        self.legacy.jump.update(cx,|v,cx|v.set_value("",w,cx));
        let return_at=self.legacy.detail.as_ref().map_or_else(||self.scroll.offset(),|v|v.return_at);
        let details=turn.and_then(|_|self.legacy.detail.as_ref()?.details);
        self.legacy.detail=Some(Detail{pick,turn,details,return_at});self.legacy_top();cx.notify();
    }
}

