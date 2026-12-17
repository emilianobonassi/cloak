//! The existing single library writer owns the entire append. A checkpoint
//! contains opaque IDs, choices and a cursor, never a source path or transcript.
use super::*;
use crate::library::Library;
use smol::channel::{Sender,unbounded};

const SECTION:&str="legacy-imports";
const STEP:usize=24;

#[derive(Clone,Serialize,Deserialize)]
pub(super) struct Pending{
    pub(super) when:i64,
    ids:Vec<(String,bool)>,
    next:usize,
}
impl Pending{
    pub(super) fn label(&self)->String{
        format!("{} of {} checked · {}",number(self.next),number(self.ids.len()),when(self.when))
    }
    pub(super) fn reselect(&self,batch:&mut Batch,local:&LocalCopies){
        let todo=self.ids.iter().skip(self.next).map(|(id,both)|(id.as_str(),*both)).collect::<HashMap<_,_>>();
        batch.selected.clear();
        for c in &batch.inventory.rows{
            if let Some(both)=todo.get(c.id.as_str()){
                let status=local.classify(c,batch);
                if status==Match::New||status==Match::Changed&&*both{batch.selected.insert(c.id.clone(),status);}
            }
        }
    }
}

struct Progress{done:usize,copies:Vec<Conversation>}
#[derive(Default)]
struct Report{copied:usize,existing:usize,unreadable:Vec<String>,error:Option<&'static str>}

fn save(lib:&mut Library,chat:&Conversation,model:&str,imported:i64,separate:bool)->anyhow::Result<Conversation>{
    let mut c=chat.clone();
    c.model=model.to_owned();
    let record=Arc::make_mut(c.legacy.as_mut().unwrap());
    record.imported=imported;
    if separate{
        // Keep the source fingerprint for repeat imports. These local IDs belong
        // to a separate copy, even if the unreadable item is recovered later.
        c.id=crate::chat::fresh();
        for turn in &mut c.turns{
            let note=record.notes.remove(&turn.id).unwrap();
            turn.id=crate::chat::fresh();
            record.notes.insert(turn.id.clone(),note);
        }
    }
    if record.format==Format::Recipe{
        c.updated=imported;
        for turn in &mut c.turns{turn.when=imported;}
    }
    lib.write("chats",&c.id,&c)?;
    let stored:Conversation=lib.read("chats",&c.id)?;
    anyhow::ensure!(serde_json::to_vec(&stored)?==serde_json::to_vec(&c)?,"Couldn’t verify saved chat.");
    Ok(stored)
}

fn transfer(
    lib:&mut Library,key:&str,mut cursor:Pending,items:Vec<Arc<Conversation>>,model:&str,
    stop:&AtomicBool,progress:Sender<Progress>,
)->(Report,Option<Pending>){
    let mut report=Report::default();
    let Ok(found)=lib.ids("chats")else{
        report.error=Some("The local chat library is unavailable. Check access and try again.");
        return (report,None);
    };
    let known=found.into_iter().collect::<HashSet<_>>();
    if lib.write(SECTION,key,&cursor).is_err(){
        report.error=Some("Couldn’t save the list of remaining chats. Check disk space and library access.");
        return (report,None);
    }
    let mut copies=Vec::new();
    for c in &items{
        if stop.load(Ordering::Acquire){break;}
        let occupied=known.contains(&c.id);
        let (_,keep_both)=&cursor.ids[cursor.next];
        let should_save=if occupied{
            // Never overwrite a file, even if that file was absent during review.
            match lib.read::<Conversation>("chats",&c.id){
                Ok(existing)if existing.id==c.id&&existing.legacy.as_ref().map(|r|&r.digest)==c.legacy.as_ref().map(|r|&r.digest)=>{
                    report.existing+=1;copies.push(existing);false
                }
                _ if *keep_both=>true,
                _=>{report.unreadable.push(c.id.clone());false}
            }
        }else{true};
        if should_save{
            match save(lib,c,model,cursor.when,occupied){
                Ok(copy)=>{report.copied+=1;copies.push(copy);}
                Err(_)=>{
                    report.error=Some("Cloak couldn’t verify a local copy. Check disk space and library access, then try again.");
                    break;
                }
            }
        }
        cursor.next+=1;
        if cursor.next%STEP==0{
            if lib.write(SECTION,key,&cursor).is_err(){
                report.error=Some("Couldn’t update the remaining chat list. Reopen the source to check which copies were saved.");
                break;
            }
            if progress.try_send(Progress{done:cursor.next,copies:std::mem::take(&mut copies)}).is_err(){break;}
        }
    }
    if !copies.is_empty(){let _=progress.try_send(Progress{done:cursor.next,copies});}
    if cursor.next==items.len(){
        if lib.remove(SECTION,key).is_err(){report.error=Some("Copies checked. Couldn’t clear the saved progress for this import.");}
        (report,None)
    }else{
        if lib.write(SECTION,key,&cursor).is_err(){report.error=Some("Couldn’t update saved progress. Reopen this source to see the remaining chats.");}
        (report,Some(cursor))
    }
}

impl Workspace{
    pub(super) fn legacy_pending(&mut self,cx:&mut Context<Self>){
        let job=self.desk.read(cx).archive.run(|lib|{
            let mut pending=HashMap::new();
            let mut missing=0;
            let Ok(ids)=lib.ids(SECTION)else{return (pending,1)};
            for id in ids{
                if id.len()!=64||!id.bytes().all(|c|c.is_ascii_hexdigit()){continue;}
                match lib.read::<Pending>(SECTION,&id){
                    Ok(item)if item.next<item.ids.len()=>{pending.insert(id,item);}
                    Ok(_)=>{}
                    Err(_)=>missing+=1,
                }
            }
            (pending,missing)
        });
        cx.spawn(async move|weak,cx|{
            let (pending,missing)=job.recv().await.unwrap_or_else(|_|(HashMap::new(),1));
            let _=weak.update(cx,|s,cx|{
                s.legacy.pending=pending;
                s.legacy.waiting=false;
                if missing>0{s.legacy.note=Some("Couldn’t read saved progress. Review the original export to continue.".into());}
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn forget_legacy(&mut self,key:String,cx:&mut Context<Self>){
        let archive=self.desk.read(cx).archive.clone();
        self.legacy.waiting=true;cx.notify();
        cx.spawn(async move|weak,cx|{
            let id=key.clone();
            let result=archive.run(move|lib|lib.remove(SECTION,&id)).recv().await;
            let _=weak.update(cx,|s,cx|{
                s.legacy.waiting=false;
                s.legacy.note=Some(if matches!(result,Ok(Ok(()))){
                    s.legacy.pending.remove(&key);
                    "Cleared the saved progress. Imported chats are still here."
                }else{"Couldn’t clear saved progress. Check library access."}.into());
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn import_selected(&mut self,cx:&mut Context<Self>){
        let Some(batch)=&self.legacy.batch else{return};
        let d=self.desk.read(cx);
        let local=LocalCopies::new(d);
        let items=batch.selection(&local);
        let total=items.len();
        if total==0{return;}
        let model=d.local_default();
        let ids=items.iter().map(|c|(c.id.clone(),batch.selected[&c.id]==Match::Changed)).collect();
        let cursor=Pending{ids,when:Utc::now().timestamp_millis(),next:0};
        let cancel=Arc::new(AtomicBool::new(false));
        let stop=cancel.clone();
        let (tx,rx)=unbounded();
        let key=batch.key.clone();
        let scope=key.clone();
        let job=d.archive.run(move|lib|transfer(lib,&key,cursor,items,&model,&stop,tx));
        let desk=self.desk.clone();
        self.legacy.operation=Some(Operation::Writing{cancel,done:0,total});
        self.legacy.note=None;self.legacy.detail=None;self.legacy_top();cx.notify();
        cx.spawn(async move|weak,cx|{
            while let Ok(update)=rx.recv().await{
                let _=desk.update(cx,|d,cx|{
                    for c in update.copies{d.chats.items.entry(c.id.clone()).or_insert(c);}
                    cx.notify();
                });
                let _=weak.update(cx,|s,cx|{
                    if let Some(Operation::Writing{done,..})=&mut s.legacy.operation{*done=update.done;}
                    cx.notify();
                });
            }
            let result=job.recv().await;
            let _=weak.update(cx,|s,cx|{
                let legacy=&mut s.legacy;
                legacy.operation=None;
                let Ok((report,pending))=result else{
                    legacy.note=Some("The library stopped. Reopen the source to continue.".into());cx.notify();return;
                };
                let mut note=if pending.is_some(){"Paused. ".to_owned()}else{String::new()};
                note.push_str(&format!("{} saved and reopened.",count(report.copied,"chat","chats")));
                if report.existing>0{note.push_str(&format!(" {} already saved.",number(report.existing)));}
                if !report.unreadable.is_empty(){
                    note.push_str(&format!(" {} couldn’t be verified. Review the separate copy option.",count(report.unreadable.len(),"existing file","existing files")));
                    if let Some(batch)=&mut legacy.batch{batch.occupied.extend(report.unreadable);}
                }
                if let Some(why)=report.error{note.push(' ');note.push_str(why);}
                legacy.note=Some(note);
                if matches!(legacy.filter,Filter::Changed|Filter::New){
                    legacy.filter=Filter::All;legacy.browse.reset();
                }
                if let Some(resume)=pending{
                    if let Some(batch)=&mut legacy.batch{resume.reselect(batch,&LocalCopies::new(s.desk.read(cx)));}
                    legacy.pending.insert(scope,resume);
                }else if report.error.is_none(){
                    legacy.pending.remove(&scope);
                    if let Some(batch)=&mut legacy.batch{batch.selected.clear();}
                }
                s.legacy_top();cx.notify();
            });
        }).detach();
    }
}
