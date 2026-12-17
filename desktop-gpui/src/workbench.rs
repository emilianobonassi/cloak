mod overview;

use crate::{Desk,Workspace,chat::fresh,library::Archive,proposal::Proposal,taskmarket::Brief,task_view::task_name,ui::*};
use chrono::{DateTime,Local,Utc};
use serde::{Deserialize,Serialize};
use std::{collections::HashSet,sync::Arc};

#[derive(Clone,Serialize,Deserialize)]
pub enum Document{
    Delivery(Arc<Brief>,String),
    Request(Proposal),
    Bounty(crate::poidh::Bookmark),
    Study(Arc<crate::yukon::Snapshot>),
    References(Arc<crate::bio::Collection>),
}

#[derive(Serialize,Deserialize)]
pub struct Record{
    id:String,at:DateTime<Utc>,pub document:Document,
}
impl Record{
    fn service(&self)->&'static str{
        match self.document{
            Document::Bounty(_)=>"poidh",
            Document::References(_)=>"bio",
            Document::Study(_)=>"yukon",
            _=>"taskmarket",
        }
    }
    fn label(&self)->(String,&'static str){
        match &self.document{
            Document::Delivery(task,text)=>(task_name(&task.task.summary),if text.is_empty(){"Brief"}else{"Deliverable"}),
            Document::Request(form)=>(form.label(),"Request"),
            Document::References(book)=>(brief(&book.name,76),"Collection"),
            Document::Study(d)=>match &d.run{
                Some(r)=>(brief(&r.entry.hypothesis,76),"Local run"),
                None=>(brief(&d.track.title,76),if d.inspection.is_some(){"File review"}else if d.pinned.is_some(){"Receipt"}else{"Study"}),
            },
            Document::Bounty(data)=>(brief(&data.item.title,76),"Bounty"),
        }
    }
}

#[derive(Default)]
pub struct Workbench{
    providers:overview::ProviderIndex,
    pub copies_revision:u64,
    entries:Vec<Arc<Record>>,
    changing:HashSet<String>,
    ready:bool,
    failed:usize,
}

impl Desk{
    pub fn load_work(archive:&Archive,cx:&mut Context<Self>){
        let job=archive.run(|db|->anyhow::Result<Workbench>{
            let mut book=Workbench{ready:true,..Default::default()};
            for id in db.ids("work")?{
                if uuid::Uuid::parse_str(&id).is_err(){continue;}
                match db.read::<Record>("work",&id){
                    Ok(entry) if entry.id==id=>book.entries.push(Arc::new(entry)),
                    _=>book.failed+=1,
                }
            }
            book.entries.sort_unstable_by_key(|v|std::cmp::Reverse(v.at));
            Ok(book)
        });
        cx.spawn(async move|weak,cx|{
            let book=job.recv().await.ok().and_then(Result::ok).unwrap_or_else(||Workbench{ready:true,failed:1,..Default::default()});
            let _=weak.update(cx,|d,cx|{d.workbench=book;cx.notify();});
        }).detach();
    }

    /// Never replace an earlier draft. Only publish the encrypted copy once its write completes.
    fn store_work(&mut self,entry:Arc<Record>,remove:bool,view:WeakEntity<Workspace>,cx:&mut Context<Self>){
        if !self.workbench.changing.insert(entry.id.clone()){return;}
        let item=entry.clone();
        let job=self.archive.run(move|db|if remove{db.remove("work",&item.id)}else{db.write("work",&item.id,&*item)});
        cx.spawn(async move|weak,cx|{
            let ok=matches!(job.recv().await,Ok(Ok(())));
            let _=weak.update(cx,|d,cx|{
                d.workbench.changing.remove(&entry.id);
                if ok{
                    if remove{d.workbench.entries.retain(|v|v.id!=entry.id);}
                    else{d.workbench.entries.insert(0,entry);}
                }
                cx.notify();
            });
            let _=view.update(cx,|s,cx|s.notice(match (ok,remove){
                (true,false)=>"Encrypted copy added to Saved.",
                (true,true)=>"Removed the saved copy.",
                (false,false)=>"Couldn’t save a copy. Keep the draft open and try again.",
                (false,true)=>"That copy couldn’t be removed.",
            },cx));
        }).detach();
        cx.notify();
    }
}
impl Workspace{
    pub fn keep_work(&mut self,document:Document,cx:&mut Context<Self>){
        if !self.desk.read(cx).workbench.ready{self.notice("Saved work is still opening.",cx);return;}
        let view=cx.weak_entity();
        let entry=Arc::new(Record{id:fresh(),at:Utc::now(),document});
        self.desk.update(cx,|d,cx|d.store_work(entry,false,view,cx));
    }

    fn reopen_work(&mut self,entry:&Record,w:&mut Window,cx:&mut Context<Self>){
        match &entry.document{
            Document::Delivery(brief,text)=>{
                let mut item=brief.as_ref().clone();
                item.key=fresh();
                let id=item.key.clone();
                self.show_brief(Arc::new(item),w,cx);
                if !text.is_empty(){self.edit_delivery(&id,text.clone(),w,cx);}
            }
            Document::Request(input)=>self.open_request(Some(input.clone()),w,cx),
            Document::References(book)=>self.open_references(book.as_ref().clone(),w,cx),
            Document::Study(d)=>self.open_track(d.as_ref().clone(),w,cx),
            Document::Bounty(data)=>self.open_bounty(data.clone(),w,cx),
        }
    }

    pub fn saved_market(&self,cx:&Context<Self>)->Div{
        let book=&self.desk.read(cx).workbench;
        let mut body=stack().child(section("Saved work")).child(caption("Copies are encrypted on this device. Opening one creates a new working draft.",cx));
        if !book.ready{return body.child(caption("Opening your saved work…",cx));}
        if book.failed>0{body=body.child(caption("Some saved work couldn’t be opened. The original files are still here.",cx));}
        let area=self.route.key.as_str();
        let browse=match area{
            "poidh"=>&self.work.photos.saved,
            "bio"=>&self.work.bio.saved,
            "yukon"=>&self.work.yukon.saved,
            _=>&self.work.saved,
        };
        let query=browse.query(cx);
        let rows=book.entries.iter().filter(|item|area==item.service()).filter_map(|entry|{
            let (name,kind)=entry.label();
            format!("{kind} {name}").to_lowercase().contains(&query).then_some((entry,name,kind))
        }).collect::<Vec<_>>();
        if rows.is_empty()&&query.is_empty(){
            return body.child(caption(match area{
                "bio"=>"Use Save copy in a collection to keep it here.",
                "yukon"=>"Save a challenge or a result to keep a copy here.",
                "poidh"=>"Choose Save copy on a bounty to keep its brief, your note and the last contract check.",
                _=>"Use Save copy on a brief, a deliverable or a task request to keep it here.",
            },cx));
        }
        let (bar,list)=browse.page(&rows,self.narrow,cx);
        let mut cards=panel(cx);
        for (i,(record,title,kind)) in list.iter().enumerate(){
            let entry=Arc::clone(record);
            let id=entry.id.clone();
            let deleting=self.work.removing.as_ref()==Some(&id);
            let busy=book.changing.contains(&id);
            let note=match &entry.document{
                Document::Request(form)=>form.terms_label(),
                Document::References(book)=>book.summary(),
                Document::Study(data)=>if let Some(r)=&data.run{
                    format!("{} · {}",brief(&data.track.title,52),crate::trials::median(&r.entry))
                }else if let Some(report)=&data.inspection{
                    format!("{} · {} bytes",count(report.files.len(),"file","files"),number(report.total_bytes))
                }else{data.pinned.as_ref().map(|p|format!("{} · {}",brief(&p.row.solver,55),brief(&p.row.decision,32))).unwrap_or_else(||data.track.measure.clone())},
                Document::Bounty(b)=>format!("{} #{} · {}",b.item.network.display_name(),b.item.id,b.item.amount_eth),
                Document::Delivery(item,text)=>format!("{} · {}",crate::task_view::reference(&item.task.summary),if text.is_empty(){"Brief only".into()}else{format!("{} bytes",number(text.len()))}),
            };
            let detail=format!("{} · {note}\n{}",kind,entry.at.with_timezone(&Local).format("%b %-d, %Y · %H:%M:%S"));
            let mut actions=h_flex().gap_2().flex_wrap();
            if deleting{
                actions=actions.child(button(("leave-copy",i),"Cancel").on_click(cx.listener(|s,_,_,cx|{s.work.removing=None;cx.notify();})))
                    .child(button(("remove-copy",i),"Remove copy").danger().disabled(busy).on_click(cx.listener(move|s,_,_,cx|{
                        let view=cx.weak_entity();
                        s.desk.update(cx,|d,cx|d.store_work(entry.clone(),true,view,cx));
                        s.work.removing=None;
                    })));
            }else{
                actions=actions.child(button(("open-copy",i),"Open").disabled(busy).on_click(cx.listener(move|s,_,w,cx|s.reopen_work(&entry,w,cx))))
                    .child(tool(("forget-copy",i),Glyph::Trash,"Remove saved copy").disabled(busy).on_click(cx.listener(move|s,_,_,cx|{
                        s.work.removing=Some(id.clone());cx.notify();
                    })));
            }
            if i>0{cards=cards.child(divider(cx));}
            cards=cards.child(row(title.clone(),detail,actions,self.narrow,cx));
        }
        body=body.child(bar);
        if !list.is_empty(){body=body.child(cards);}
        body
    }
}
impl Workspace{
    pub fn open_market(&self,cx:&Context<Self>)->Div{
        let mut body=stack().child(section("Open in this window"))
            .child(caption("Return to a working draft or a brief you opened. Choose Save copy to keep a version after closing.",cx));
        let browse=&self.work.working;
        let q=browse.query(cx);
        let tasks=&self.work.tasks;
        let mut rows=self.work.requests.forms.iter().map(|(id,form)|(form.created,id,form.working_name(cx),"Request".to_owned()))
            .chain(tasks.details.iter().map(|(key,item)|{
                let kind=if tasks.writing.contains_key(key){"Draft"}else{"Brief"};
                (item.opened,key,task_name(&item.task.summary),format!("{kind} · {}",crate::task_view::reference(&item.task.summary)))
            })).filter(|(_,_,name,kind)|format!("{kind} {name}").to_lowercase().contains(&q)).collect::<Vec<_>>();
        rows.sort_by_key(|(date,id,_,_)|(std::cmp::Reverse(*date),*id));
        let (bar,list)=browse.page(&rows,self.narrow,cx);
        body=body.child(bar);
        let mut cards=panel(cx);
        for (i,(time,id,name,kind))in list.iter().enumerate(){
            if i>0{cards=cards.child(divider(cx));}
            cards=cards.child(row(name.clone(),format!("{kind} · {}",time.with_timezone(&Local).format("%H:%M:%S")),
                self.link(("continue-work",i),"Resume",crate::Area::Work.at("taskmarket").detail(*id),cx),self.narrow,cx));
        }
        if !list.is_empty(){body=body.child(cards);}
        body
    }
}
