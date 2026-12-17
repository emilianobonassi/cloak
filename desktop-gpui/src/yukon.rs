use crate::{Area,Workspace,chat::fresh,ui::*,work::Connection,workbench::Document};
use chrono::{DateTime,Local,Utc};
use cloak_core::{SecurityProfile,yukon::{self as y,YukonRequest as Request,YukonReply as Reply,YukonTrack as Track,YukonReceipt as Receipt}};
use serde::{Serialize,Deserialize};
use std::{collections::HashMap,sync::Arc};
use uuid::Uuid;

#[derive(Clone,Serialize,Deserialize)]
pub struct Snapshot{
    pub track:Arc<Track>,pub read_at:String,
    pub pinned:Option<Pin>,
    #[serde(default)]pub run:Option<crate::trials::Record>,
    #[serde(default)]pub inspection:Option<Arc<y::YukonCheckoutInspectReply>>,
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Pin{pub row:Arc<Receipt>,pub seen:String}

pub fn compact_score(raw:&str)->String{
    let (value,unit)=raw.strip_suffix(" ms").map_or((raw,""),|v|(v," ms"));
    if value.len()>13&&let Ok(number)=value.parse::<f64>()&&number.is_finite()&&number!=0.{
        return format!("≈ {number:.4e}{unit}");
    }
    brief(raw,52)
}

pub fn stamp(raw:&str)->String{
    DateTime::parse_from_rfc3339(raw).map(|v|v.with_timezone(&Local).format("%b %-d, %Y · %H:%M %Z").to_string()).unwrap_or_else(|_|brief(raw,55))
}
pub struct History{
    pub rows:Vec<Arc<Receipt>>,
    pub board:y::YukonLeaderboard,
    pub unranked:bool,
    pub read:String,
}
impl History{
    fn new(rows:Vec<Receipt>,mut board:y::YukonLeaderboard,read:String)->Self{
        // Some public archives have no evaluation identifiers. Show observations only.
        let unranked=board.eval_key.starts_with(":scalar:");
        if unranked{
            board.frontier=rows.iter().filter(|r|r.is_accepted&&r.evaluation_id.is_none())
                .filter_map(|r|Some(y::YukonFrontierPoint{
                    id:r.id,solver:r.solver.clone(),created_at:r.created_at.clone(),score_text:r.score.clone()?,score_value:r.score_value?,
                    promoted:false,is_record:false,
                })).take(200).collect();
            board.frontier.reverse();
        }
        Self{rows:rows.into_iter().map(Arc::new).collect(),board,read,unranked}
    }
}
#[derive(PartialEq,Eq,Clone,Copy)]
pub enum Pane{Brief,Results,Receipt,Chart,Runs,Files,Activity}

pub struct Study{
    pub trial:crate::trials::Trial,
    pub files:crate::checkout::Files,
    pub data:Snapshot,
    pub opened:DateTime<Utc>,
    pub history:Option<History>,
    pub browse:Browse,
    pub selected:Option<Uuid>,
    pub pane:Pane,
    pub leaders:bool,pub result_scroll:ScrollHandle,
}
impl Study{
    pub fn picked(&self)->Option<&Arc<Receipt>>{
        if self.pane==Pane::Receipt&&self.selected.is_none(){return self.data.pinned.as_ref().map(|v|&v.row);}
        let id=self.selected?;
        self.history.as_ref()?.rows.iter().find(|r|r.id==id)
    }
}
pub struct Yukon{
    pub connection:Connection,
    pub tracks:Vec<Arc<Track>>,
    pub read:Option<String>,pub studies:HashMap<String,Study>,
    pub browse:Browse,pub saved:Browse,pub open:Browse,
    pub filter:usize,pub guidance:Option<String>,
}

impl Yukon{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{connection:Connection::default(),tracks:vec![],read:None,studies:HashMap::new(),
            browse:Browse::new(w,cx),saved:Browse::new(w,cx),open:Browse::new(w,cx),filter:0,guidance:None}
    }
    fn active(&self)->Vec<&Arc<Track>>{
        self.tracks.iter().filter(|t|match self.filter{
            0=>t.status=="open",1=>true,2=>t.objectives.as_deref().is_some_and(|o|o.len()>=2),_=>t.can_inspect||t.editable_paths.as_ref().is_some_and(|v|!v.is_empty()),
        }).collect()
    }
}

impl Workspace{
    pub fn study(&self)->Option<&Study>{self.work.yukon.studies.get(self.route.detail.as_ref()?)}
    pub fn study_mut(&mut self)->Option<&mut Study>{self.work.yukon.studies.get_mut(self.route.detail.as_ref()?)}

    pub fn open_track(&mut self,mut data:Snapshot,w:&mut Window,cx:&mut Context<Self>){
        let id=fresh();
        let pane=if data.run.is_some(){Pane::Runs}else if data.inspection.is_some(){Pane::Files}else if data.pinned.is_some(){Pane::Receipt}else{Pane::Brief};
        let trial=crate::trials::Trial::new(data.run.take(),w,cx);
        let files=crate::checkout::Files::new(&data.track,data.inspection.take(),w,cx);
        self.work.yukon.studies.insert(id.clone(),Study{trial,files,data,opened:Utc::now(),pane,selected:None,history:None,browse:Browse::new(w,cx),leaders:false,result_scroll:ScrollHandle::new()});
        self.work.yukon.connection.message=None;
        self.go(Area::Work.at("yukon").detail(id),w,cx);
    }

    pub fn show_yukon(&mut self,pane:Pane,id:Option<Uuid>,cx:&mut Context<Self>){
        self.work.stop();
        self.work.yukon.connection.message=None;
        let scroll=self.scroll.clone();
        if let Some(study)=self.study_mut(){
            if study.pane==Pane::Results{study.result_scroll=scroll;}
            let old=study.pane;
            study.pane=pane;study.selected=id;
            if old!=pane{self.scroll=if pane==Pane::Results{study.result_scroll.clone()}else{ScrollHandle::new()};}
        }
        cx.notify();
    }

    pub fn read_yukon(&mut self,request:Request,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        let connection=&self.work.yukon.connection;
        if !connection.available(d){self.notice("Check your public connection in Settings.",cx);return;}
        let tor=connection.via_tor;
        let proxy=if tor{d.cloud.tor.proxy()}else{None};
        self.work.yukon.connection.message=None;
        self.read_work(w,cx,async move{
            y::run(SecurityProfile::PrivateCloud,false,tor,proxy.as_deref(),request).await.map_err(|e|e.message)
        },|s,result,_,_|{
            let state=&mut s.work.yukon;
            match result{
                Ok(Reply::Catalog{tracks,fetched_at})=>{
                    state.tracks=tracks.into_iter().map(Arc::new).collect();
                    state.read=Some(fetched_at);state.browse.reset();
                }
                Ok(Reply::History{track_id,submissions,leaderboard,fetched_at})=>{
                    if let Some(item)=s.study_mut().filter(|a|a.data.track.id==track_id&&a.data.track.eval_key==leaderboard.eval_key){
                        item.history=Some(History::new(submissions,leaderboard,fetched_at));
                        item.browse.reset();item.leaders=false;item.result_scroll.set_offset(point(px(0.),px(0.)));
                    }
                }
                Ok(Reply::Guidance{content})=>state.guidance=Some(content),
                Ok(Reply::Cancelled)=>{}
                Ok(Reply::RateLimited{message,..})|Err(message)=>state.connection.message=Some(message),
            }
        });
    }

    pub fn yukon_page(&self,cx:&Context<Self>)->Div{
        let state=&self.work.yukon;
        let key=self.route.detail.as_deref();
        let mut tabs=h_flex().flex_wrap().gap_2();
        for (i,(label,target))in [("Challenges",None),("Workspace",Some("open")),("Saved",Some("saved")),("Guide",Some("help"))].into_iter().enumerate(){
            let mut route=Area::Work.at("yukon");route.detail=target.map(str::to_owned);
            tabs=tabs.child(self.link(("yukon-tab",i),label,route,cx).when_else(target==key,|b|b.primary(),|b|b.ghost()));
        }
        let mut body=stack().child(h_flex().gap_2().child(brand("yukon",26.,cx)).child(title("Yukon"))).child(tabs);
        if key==Some("saved"){return body.child(self.saved_market(cx));}
        if key==Some("open"){
            let q=state.open.query(cx);
            let mut rows=state.studies.iter().filter(|(_,a)|a.data.track.title.to_lowercase().contains(&q)).collect::<Vec<_>>();
            rows.sort_by_key(|(_,a)|std::cmp::Reverse(a.opened));
            if state.studies.is_empty(){return body.child(caption("Open a challenge to start a workspace. Save a copy to keep it after closing this window.",cx));}
            let (bar,visible)=state.open.page(&rows,self.narrow,cx);
            let mut list=panel(cx);
            for (i,(id,item))in visible.iter().enumerate(){
                if i>0{list=list.child(divider(cx));}
                list=list.child(row(brief(&item.data.track.title,84),format!("Opened {} · {}",item.opened.with_timezone(&Local).format("%H:%M:%S"),item.data.track.measure),
                    self.link(("resume-study",i),"Resume",Area::Work.at("yukon").detail(*id),cx),self.narrow,cx));
            }
            return body.child(caption("These workspaces stay open in this window. Save a copy before closing.",cx)).child(bar).when(!rows.is_empty(),|v|v.child(list));
        }
        let ready=state.connection.available(self.desk.read(cx))&&!self.work.busy();
        if self.study().is_none_or(|s|matches!(s.pane,Pane::Results)){
            body=body.child(self.work_connection(&state.connection,|work|&mut work.yukon.connection,cx));
        }
        if key==Some("help"){
            body=body.child(panel(cx).child(row("Research guide","Read the official text after Cloak checks its length and fingerprint. No installation or commands.",
                button("yukon-guide","Read guide").disabled(!ready).on_click(cx.listener(|s,_,w,cx|s.read_yukon(Request::Guidance{request_id:Some(fresh())},w,cx))),self.narrow,cx)));
            if let Some(text)=&state.guidance{body=body.child(section("Verified copy")).child(self.text_sections("yukon-guidance",text,cx));}
            return body.child(self.link("yukon-local-guide","Cloak guide",self.route.guide(),cx));
        }
        if key.is_some(){
            let Some(item)=self.study()else{return body.child(caption("This workspace isn’t open here. Choose a challenge or open a saved copy.",cx));};
            let t=&item.data.track;
            let mut tools=h_flex().gap_2().flex_wrap();
            for(i,(name,pane))in [("Brief",Pane::Brief),("Submissions",Pane::Results),("Runs",Pane::Runs),("Files",Pane::Files),("Activity",Pane::Activity)].into_iter().enumerate(){
                tools=tools.child(button(("study-pane",i),name).when_else(item.pane==pane,|b|b.primary(),|b|b.ghost())
                    .on_click(cx.listener(move|s,_,_,cx|s.show_yukon(pane,None,cx))));
            }
            if item.data.pinned.is_some(){
                tools=tools.child(button("study-pin","Saved receipt").ghost().on_click(cx.listener(|s,_,_,cx|s.show_yukon(Pane::Receipt,None,cx))));
            }
            body=body.child(section(brief(&t.title,130))).child(tools);
            if let Some(read)=&state.read&&read!=&item.data.read_at{
                let current=state.tracks.iter().find(|a|a.id==t.id);
                let warning=match current{
                    Some(a)if a.eval_key!=t.eval_key=>"The current evaluation changed. This workspace still uses the previous rules.",
                    Some(a)if a.status!=t.status=>"The track status has changed since you opened this copy.",
                    None=>"This track is missing from the latest catalog.",
                    _=>"",
                };
                if !warning.is_empty(){body=body.child(caption(warning,cx).text_color(cx.theme().danger));}
            }
            return body.child(match item.pane{
                Pane::Brief=>self.study_brief(item,cx),
                Pane::Runs=>self.trial_page(item,cx),
                Pane::Files=>self.checkout_page(item,cx),
                Pane::Activity=>self.observations(item,cx),
                Pane::Results=>self.submissions(item,ready,cx),
                Pane::Receipt=>self.receipt(item,cx),
                Pane::Chart=>self.chart(item,cx),
            });
        }
        let num=state.tracks.iter().filter(|t|t.status=="open").count();
        let read=state.read.as_deref();
        let summary=read.map(|r|format!("{num} open · {} listed\n{}",state.tracks.len(),stamp(r))).unwrap_or_else(||"Find a challenge, compare official results or review a local project. Cloak won’t run code or submit work.".into());
        body=body.child(panel(cx).child(row("Public challenges",summary,
            button("yukon-load",if read.is_some(){"Refresh"}else{"Read catalog"}).primary().disabled(!ready)
                .on_click(cx.listener(|s,_,w,cx|s.read_yukon(Request::Catalog{request_id:Some(fresh())},w,cx))),self.narrow,cx)));
        if read.is_none(){return body;}
        if state.tracks.is_empty(){return body.child(caption("Yukon returned an empty catalog.",cx));}
        let mut filters=h_flex().gap_2().flex_wrap();
        for(i,label)in ["Open","All","Multi-objective","File review"].into_iter().enumerate(){
            filters=filters.child(button(("yukon-filter",i),label).when_else(state.filter==i,|b|b.primary(),|b|b.ghost()).on_click(cx.listener(move|s,_,_,cx|{
                s.work.yukon.filter=i;s.work.yukon.browse.reset();cx.notify();
            })));
        }
        let q=state.browse.query(cx);
        let mut tracks=state.active();
        tracks.retain(|t|q.is_empty()||format!("{} {} {} {} {} {}",t.name,t.title,t.id,t.status,t.requirements,t.category.as_deref().unwrap_or("")).to_lowercase().contains(&q));
        let (bar,items)=state.browse.page(&tracks,self.narrow,cx);
        body=body.child(filters).child(bar);
        if tracks.is_empty()&&state.filter!=1&&!q.is_empty(){
            body=body.child(button("track-all","Search all challenges").on_click(cx.listener(|s,_,_,cx|{
                s.work.yukon.filter=1;s.work.yukon.browse.reset();cx.notify();
            })));
        }
        let mut list=panel(cx);
        for(i,t)in items.iter().enumerate(){
            if i>0{list=list.child(divider(cx));}
            let data=Snapshot{track:Arc::clone(t),read_at:read.unwrap_or_default().to_owned(),pinned:None,run:None,inspection:None};
            let best=t.summary_lines.first().filter(|s|s.starts_with("Catalog best")).map(|s|if self.narrow{format!("\nBest · {}",compact_score(s.trim_start_matches("Catalog best · ")))}else{format!("\n{}",brief(s,75))}).unwrap_or_default();
            let sub=format!("{} · {}{best}",brief(&t.status,25),t.measure);
            list=list.child(row(brief(&t.title,82),sub,button(("open-track",i),"Review").on_click(cx.listener(move|s,_,w,cx|s.open_track(data.clone(),w,cx))),self.narrow,cx));
        }
        body.when(!items.is_empty(),|v|v.child(list))
    }

    fn study_brief(&self,item:&Study,cx:&Context<Self>)->Div{
        let t=&item.data.track;
        let mut facts=vec![format!("{} · {}",t.status,t.measure),t.requirements.clone()];
        if let Some(end)=&t.closes_at{facts.push(format!("Closing date · {}",stamp(end)));}
        facts.extend(t.summary_lines.iter().cloned());
        facts.extend(t.rule_lines.iter().map(|l|l.text.clone()));
        if let Some(url)=&t.source_url{facts.push(url.clone());}
        if let Some(desc)=&t.description{facts.push(desc.clone());}
        let mut tools=h_flex().gap_2().flex_wrap().child(button("save-study","Save copy")
            .on_click(cx.listener(|s,_,_,cx|if let Some(i)=s.study(){s.keep_work(Document::Study(Arc::new(i.data.clone())),cx);})));
        if let Some(url)=t.source_url.clone().filter(|u|y::valid_external_url(u)){
            tools=tools.child(button("study-link","Copy source link").on_click(cx.listener(move|s,_,_,cx|{copy(url.clone(),cx);s.notice("Source link copied.",cx);})));
        }
        stack().child(tools).child(caption(format!("Catalog read {}",stamp(&item.data.read_at)),cx))
            .child(panel(cx).p_4().child(self.text_sections("track-brief",&facts.join("\n\n"),cx)))
    }
}
