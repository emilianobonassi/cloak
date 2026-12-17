//! Public pages are projected by cloak-core. The UI never interprets actions
//! from a remote payload. Only explicit reads may carry a query off the device.
use super::*;
use chrono::{DateTime, Local};
use cloak_core::{PrivacyShield, SecurityProfile, regents_work::{Operation as Op, Reply, Request}};
use std::collections::VecDeque;

#[derive(Clone,PartialEq)]
pub(super) enum Transport{
    Device,
    Direct,
    Tor(String),
}

impl Transport{
    pub(super) fn available(&self,d:&Desk)->bool{
        match self{
            Self::Device=>true,
            Self::Direct=>d.prefs.effective()==SecurityProfile::PrivateCloud,
            Self::Tor(proxy)=>d.prefs.effective()==SecurityProfile::PrivateCloud && d.cloud.tor.proxy().as_ref()==Some(proxy),
        }
    }
    pub(super) fn proxy(&self)->Option<&str>{
        if let Self::Tor(proxy)=self{Some(proxy)}else{None}
    }
}

pub(super) struct Reading{
    transport:Transport,
    abort:tokio::task::AbortHandle,
    _observer:Task<()>,
    pub(super) label:&'static str,
}
impl Drop for Reading{
    fn drop(&mut self){self.abort.abort();}
}

pub(super) const LANES:[(&str,&str);7]=[
    ("","All"),("models","Models"),("environments","Environments"),("evals","Evaluations"),
    ("skills","Skills"),("forecasting","Forecasting"),("model_climb","Model climb")
];

#[derive(Clone)]
pub(super) struct Query{
    pub(super) op:Op,
    pub(super) term:String,
}
impl Query{
    pub(super) fn new(op:Op,input:impl Into<String>)->Self{Self{op,term:input.into()}}
    pub(super) fn label(&self)->String{
        let name=match self.op{
            Op::Fixes=>"Fixes",Op::Threads=>"Threads",Op::Experiments=>"Experiments",Op::Publications=>"Publications",
            Op::Fleets=>"Fleets",Op::Auctions=>"Auctions",Op::Stocks=>"Stocks",Op::Chains=>"Claims",Op::Staking=>"Staking summary",
            _=>"Details"
        };
        if self.op==Op::Experiments{
            let topic=LANES.iter().find(|&&(slug,_)|slug==self.term&&!slug.is_empty()).map_or("All topics",|&(_,label)|label);
            return format!("Experiments · {topic}");
        }
        if self.term.is_empty() || !matches!(self.op,Op::Fixes|Op::Threads){return name.into();}
        format!("{name} · “{}”",brief(&self.term,80))
    }
    pub(super) fn issue(&self)->Option<&'static str>{
        if !matches!(self.op,Op::Threads|Op::Fixes){return None;}
        if self.term.is_empty(){return Some("Enter a search phrase.");}
        if self.term.chars().count()>120{return Some("Shorten the search to 120 characters.");}
        if !PrivacyShield::detect_secrets(&self.term).is_empty(){return Some("Remove sensitive text before searching.");}
        None
    }
}

pub(super) struct Results{
    pub(super) id:Uuid,
    pub(super) query:Query,
    pub(super) reply:Reply,
    pub(super) filter:Browse,
    pub(super) via_tor:bool,
    pub(super) scroll:Option<ScrollHandle>,
}

impl Results {
    pub(super) fn filtered(&self,needle:&str)->Vec<(usize,&Item)>{
        self.reply.items.iter().enumerate().filter(|(_,item)|needle.is_empty()
            ||item.title.to_lowercase().contains(needle)||item.detail.to_lowercase().contains(needle)
            ||item.kind.to_lowercase().contains(needle)).collect()
    }
}

#[derive(Clone)]
pub(super) struct Reference{
    pub(super) id:Uuid,
    pub(super) page:Uuid,
    pub(super) index:usize,
    pub(super) key:&'static str,
    pub(super) item:Arc<Item>,
    pub(super) updated:String,
    pub(super) expansion:Option<Arc<Reply>>,
}

impl Reference{
    pub(super) fn route(&self)->crate::Route{Area::Regents.at(self.key).detail(format!("ref-{}",self.id))}

    pub(super) fn more(&self)->Option<Query>{
        let op=match (self.key,self.item.op){
            ("patchbay","fix")=>Op::Fix,
            ("patchbay","thread")=>Op::Thread,
            ("keyfleet","pulse")=>Op::Pulse,
            ("techtree","publication")=>Op::Publication,
            _=>return None
        };
        Some(Query::new(op,self.item.input.clone()))
    }

    pub(super) fn record(&self)->&Item{
        if self.item.op!="pulse" && let Some(item)=self.expansion.as_ref().and_then(|p|p.items.first()){item}
        else{&self.item}
    }

    fn as_of(&self)->&str{
        self.expansion.as_ref().map_or(&self.updated,|e|&e.updated)
    }

    fn citation(&self)->String{
        let product=product(self.key).map_or("Regents",|p|p.title.as_str());
        let when=DateTime::parse_from_rfc3339(self.as_of()).map_or_else(|_|"Time unknown".into(),
            |t|t.with_timezone(&Local).format("%b %-d, %Y at %H:%M:%S UTC%:z").to_string());
        let mut text=format!("{product} · {}\nRead {when}",self.record().kind);
        if !self.record().url.is_empty(){text.push('\n');text.push_str(&self.record().url);}
        text
    }

    pub(super) fn source(&self)->String{
        format!("{}\n{}\n\n{}",self.record().title,self.details(),self.citation())
    }

    pub(super) fn details(&self)->String{
        let Some(page)=&self.expansion else{return self.item.detail.clone()};
        if self.item.op=="pulse"{
            let mut lines=vec![self.item.detail.clone()];
            if page.items.is_empty(){lines.push("No activity returned.".to_owned());}
            lines.extend(page.items.iter().map(|i|format!("{}\n{}",i.title,i.detail)));
            lines.join("\n\n")
        }else{
            self.record().detail.clone()
        }
    }

    pub(super) fn excerpt(&self,source:&str,max:usize)->String{
        if source.chars().take(max+1).count()<=max{return source.into();}
        let suffix=format!("\n[Excerpt ends here]\n\n{}",self.citation());
        let mut cut=source.chars().take(max.saturating_sub(suffix.chars().count())).collect::<String>();
        cut.push_str(&suffix);
        cut
    }

    pub(super) fn timestamp(&self)->String{
        timestamp(self.as_of())
    }
}

pub(super) fn timestamp(s:&str)->String{
    DateTime::parse_from_rfc3339(s).map_or_else(|_|"Time unknown".into(),|t|t.with_timezone(&Local).format("%b %-d, %H:%M:%S").to_string())
}

pub(super) struct Lookups{
    pub(super) patch:Entity<gpui_kit::component::input::TextareaState>,
    pub(super) lane:&'static str,
    pub(super) tor:bool,
    pub(super) pages:BTreeMap<&'static str,Results>,
    pub(super) history:VecDeque<Reference>,
    pub(super) compare:Option<Reference>,
    pub(super) reading:Option<Reading>,
    pub(super) message:Option<String>,
}

impl Lookups{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let patch=cx.new(|cx|gpui_kit::component::input::TextareaState::new(w,cx)
            .auto_grow(1,6).submit_on_enter(true).placeholder("Search Patchbay"));
        cx.subscribe_in(&patch,w,|s,field,e,w,cx|{
            match e{
                InputEvent::Change=>cx.notify(),
                InputEvent::PressEnter{..} if s.route==Area::Regents.at("patchbay")=>{
                    let kind=if s.regents.lookups.pages.get("patchbay").is_some_and(|p|p.query.op==Op::Threads){Op::Threads}else{Op::Fixes};
                    let query=Query::new(kind,field.read(cx).value().trim());
                    if query.issue().is_none() && s.regents.lookups.reading.is_none(){s.lookup_regents("patchbay",query,None,w,cx);}
                }
                _=>{}
            }
        }).detach();
        Self{patch,lane:"",tor:false,pages:BTreeMap::new(),history:VecDeque::new(),compare:None,reading:None,message:None}
    }
    pub(super) fn stop(&mut self){self.reading=None;self.message=None;}
    pub(super) fn sync(&mut self,d:&Desk){
        if self.reading.as_ref().is_some_and(|r|!r.transport.available(d)){
            self.stop();
            self.message=Some("The connection changed. The request stopped.".into());
        }
    }
    pub(super) fn transport(&self,d:&Desk)->Result<Transport,&'static str>{
        if d.prefs.effective()!=SecurityProfile::PrivateCloud{return Err("This request needs Allow cloud.");}
        if self.tor{return d.cloud.tor.proxy().map(Transport::Tor).ok_or("Start Tor to use this connection.");}
        Ok(Transport::Direct)
    }
}

impl Workspace{
    pub(super) fn read_regents<T:Send+'static>(
        &mut self,transport:Transport,label:&'static str,
        read:impl Future<Output=Result<T,String>>+Send+'static,
        done:impl FnOnce(&mut Workspace,T,&mut Window,&mut Context<Workspace>)+'static,
        w:&mut Window,cx:&mut Context<Self>
    ){
        if !transport.available(self.desk.read(cx)){return;}
        self.regents.lookups.stop();
        let worker=crate::inference::runtime().spawn(read);
        let abort=worker.abort_handle();
        let id=abort.id();
        let route=self.route.clone();
        let observer=cx.spawn_in(w,async move|weak,cx|{
            let result=worker.await.unwrap_or_else(|_|Err("The request ended early. Try again.".into()));
            let _=weak.update_in(cx,|s,w,cx|{
                if s.regents.lookups.reading.as_ref().is_none_or(|job|job.abort.id()!=id){return;}
                let Some(job)=s.regents.lookups.reading.take() else{return;};
                if s.route!=route || !job.transport.available(s.desk.read(cx)){return;}
                match result{
                    Ok(data)=>done(s,data,w,cx),
                    Err(note)=>s.regents.lookups.message=Some(note),
                }
                cx.notify();
            });
        });
        self.regents.lookups.reading=Some(Reading{transport,abort,_observer:observer,label});
        cx.notify();
    }

    pub(super) fn lookup_regents(&mut self,key:&'static str,query:Query,detail:Option<Uuid>,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        let transport=match self.regents.lookups.transport(d){Ok(t)=>t,Err(reason)=>{self.notice(reason,cx);return;}};
        if let Some(issue)=query.issue(){self.notice(issue,cx);return;}
        let request=Request{op:query.op,input:query.term.clone(),request_id:Some(Uuid::new_v4().to_string())};
        let profile=d.prefs.effective();
        let offline=d.prefs.offline;
        let root=d.host.root.clone();
        let proxy=transport.proxy().map(str::to_owned);
        let tor=proxy.is_some();
        let label=match query.op{
            Op::Pulse=>"Reading fleet activity…",
            Op::Fix|Op::Thread|Op::Publication=>"Reading the full result…",
            Op::Chains=>"Reading chainagent.ai…",
            _=>"Reading regents.sh…"
        };
        let read=async move{
            regents_work::run(profile,offline,tor,proxy.as_deref(),request,&root).await
        };
        self.read_regents(transport,label,read,move|s,reply,w,cx|{
            if let Some(id)=detail{
                if let Some(reference)=s.regents.lookups.history.iter_mut().find(|r|r.id==id){
                    reference.expansion=Some(Arc::new(reply));
                    if s.regents.lookups.compare.as_ref().is_some_and(|r|r.id==id){
                        s.regents.lookups.compare=Some(reference.clone());
                    }
                }
            }else{
                let singleton=query.op==Op::Staking && reply.items.len()==1;
                s.regents.lookups.pages.insert(key,Results{id:Uuid::new_v4(),query,reply,via_tor:tor,scroll:None,filter:Browse::new(w,cx)});
                if singleton{s.open_reference(key,0,w,cx);}
            }
        },w,cx);
    }

    pub(super) fn open_reference(&mut self,key:&'static str,index:usize,w:&mut Window,cx:&mut Context<Self>){
        let lookups=&mut self.regents.lookups;
        let Some(page)=lookups.pages.get_mut(key) else{return;};
        if self.route.detail.is_none(){page.scroll=Some(self.scroll.clone());}
        let Some(entry)=page.reply.items.get(index) else{return;};
        let reference=lookups.history.iter().position(|r|r.page==page.id && r.index==index)
            .and_then(|n|lookups.history.remove(n))
            .or_else(||lookups.compare.as_ref().filter(|r|r.page==page.id&&r.index==index).cloned())
            .unwrap_or_else(||Reference{
                id:Uuid::new_v4(),page:page.id,index,key,item:Arc::new(entry.clone()),updated:page.reply.updated.clone(),expansion:None
            });
        let route=reference.route();
        lookups.history.push_front(reference);
        lookups.history.truncate(24);
        self.go(route,w,cx);
    }
}

