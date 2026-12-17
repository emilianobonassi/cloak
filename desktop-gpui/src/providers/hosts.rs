//! Offline host planning. A snapshot can describe a possible schedule and its
//! constraints, but never acquires a lease or starts a provider.
use super::*;
use crate::Desk;
use chrono::Timelike;
use cloak_core::memory_governor::{MemoryGovernorSnapshot,physical_usable_budget_bytes};
use gpui_kit::component::progress::Progress;
use std::time::Duration;

const GIB:u64=1<<30;
const MAC:bool=cfg!(all(target_os="macos",target_arch="aarch64"));

#[derive(Clone,Copy,PartialEq,Serialize,Deserialize)]
pub(super) enum Role{Darkbloom,Malibu,Colony,Serve}
use self::Role::*;

impl Role{
    fn name(self)->&'static str{
        match self{Darkbloom=>"Darkbloom",Malibu=>"Malibu",Colony=>"Antseed Colony",Serve=>"Antseed Serve"}
    }
    fn note(self)->&'static str{
        match self{
            Darkbloom=>"Network prompts can be read by Darkbloom and the serving Mac. Local apps use this Mac only.",
            Malibu=>"Pre-beta credits only. No cash payouts. Malibu and the serving host can read prompts.",
            Colony=>"A pool assigns work to your selected model. Peer traffic is direct and the serving host can read prompts.",
            Serve=>"A seller advertises a model directly to peers. Requests bypass Tor and the host can read prompts.",
        }
    }
    fn platform(self,mac:Option<&MacEvent>)->&'static str{
        match self{
            Darkbloom if !MAC=>"Requires Apple silicon and macOS 27 or later",
            Darkbloom=>match mac.and_then(|m|m.os_major){
                Some(n)if n>=27=>"Apple silicon · macOS requirement met",
                Some(_)=>"Needs macOS 27 or later",
                None=>"Apple silicon · Check for macOS 27 or later",
            },
            Malibu if !MAC=>"Requires an Apple silicon Mac",
            Malibu=>"Apple silicon Mac",
            Colony|Serve=>"Planning only · No worker started",
        }
    }
}

#[derive(Clone,Copy,PartialEq)]
pub(super) enum View{Device,Schedule,Models,Inspect,Pool}

#[derive(Clone,Serialize,Deserialize)]
struct Policy{
    role:Role,personal:bool,battery:bool,heat:bool,quiet:bool,model:Option<String>,target:Option<String>,
}
#[derive(Serialize,Deserialize)]
pub(super) struct Plan{
    policy:Policy,need:String,cap:String,start:String,end:String,pool:String,report:String,
}

pub(super) struct Draft{
    tab:View,policy:Policy,need:Entity<InputState>,cap:Entity<InputState>,
    start:Entity<InputState>,end:Entity<InputState>,pool:Entity<InputState>,
    models:Browse,previous:Option<Arc<Plan>>,file:Option<Result<Artifact,String>>,
}

#[derive(Deserialize)]
struct MacEvent{
    state:String,os_major:Option<u32>,low_power:Option<bool>,thermal:Option<String>,battery:Option<bool>,
}
impl MacEvent{
    fn summary(&self)->String{
        let power=match self.battery{Some(true)=>"Battery",Some(false)=>"External power",None=>"Power source unknown"};
        let mode=match self.low_power{Some(true)=>"Low Power Mode on",Some(false)=>"Low Power Mode off",None=>"Power mode unknown"};
        format!("macOS {} · {power} · {mode} · Thermal state {}",
            self.os_major.map_or_else(||"unknown".into(),|n|n.to_string()),self.thermal.as_deref().unwrap_or("unknown"))
    }
}
pub(super) struct Hosts{
    drafts:[Draft;4],
    mac:Option<Result<(DateTime<Utc>,MacEvent),String>>,
    release:Option<(DateTime<Utc>,Release,bool)>,error:Option<String>,local_read:bool,
}
impl Hosts{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let drafts=[Darkbloom,Malibu,Colony,Serve].map(|role|{
            let tab=match role{Colony|Serve=>View::Schedule,Malibu=>View::Pool,Darkbloom=>View::Device};
            Draft{tab,policy:Policy{role,personal:role==Darkbloom,battery:true,heat:true,quiet:false,model:None,target:None},
                need:field("","GiB",w,cx),cap:field("","Auto",w,cx),start:field("9","0–23",w,cx),end:field("18","0–23",w,cx),
                pool:field("","Optional",w,cx),models:Browse::new(w,cx),previous:None,file:None}
        });
        Self{drafts,mac:None,release:None,error:None,local_read:false}
    }
    fn info(&self)->Option<(DateTime<Utc>,&MacEvent)>{
        let (at,c)=self.mac.as_ref()?.as_ref().ok()?;
        Some((*at,c))
    }
}
impl std::ops::Index<Role> for Hosts {
    type Output=Draft;
    fn index(&self,role:Role)->&Draft{&self.drafts[role as usize]}
}
impl std::ops::IndexMut<Role> for Hosts{
    fn index_mut(&mut self,role:Role)->&mut Draft{&mut self.drafts[role as usize]}
}

struct Budget{
    ceiling:Option<u64>,memory:MemoryGovernorSnapshot,
}
impl Budget{
    fn read(d:&Desk)->Self{
        let memory=d.engine.memory.snapshot();
        let ceiling=memory.memory_budget_bytes.or_else(||d.models.ram.map(|g|physical_usable_budget_bytes(g*GIB,None)));
        Self{ceiling,memory}
    }
    fn left(&self)->Option<f64>{
        self.ceiling.map(|total|total.saturating_sub(self.memory.total_estimated_bytes) as f64/GIB as f64)
    }
    fn limit(&self,cap:Option<f64>)->Option<f64>{
        self.left().map(|n|cap.map_or(n,|v|v.min(n)))
    }
}
pub(super) fn headroom(d:&Desk)->Option<u64>{Budget::read(d).left().map(|g|g as u64)}
pub(super) fn label_link(id:impl Into<ElementId>,name:&str,narrow:bool)->(String,Option<Button>){
    let title=middle(name,if narrow{34}else{76});
    let full=(title!=name).then(||name.to_owned()).map(|text|
        button(id,"Full name")
            .on_click(move|_,w,cx|work_record("Full name",text.clone(),text.clone(),w,cx)));
    (title,full)
}
fn gib(bytes:u64)->String{format!("{:.1} GiB",bytes as f64/GIB as f64)}
fn amount(n:f64)->String{
    if n>0.&&n<0.1{"<0.1".into()}else if n>=1e6{format!("{n:.3e}")}else{format!("{n:.1}")}
}
fn positive(raw:&str)->Option<f64>{
    raw.trim().parse::<f64>().ok().filter(|v|v.is_finite()&&*v>0.)
}
fn hours(from:&str,to:&str)->Option<(u32,u32)>{
    let (a,b)=(from.trim().parse().ok()?,to.trim().parse().ok()?);
    (a<24&&b<24&&a!=b).then_some((a,b))
}
fn quiet(hour:u32,start:u32,end:u32)->bool{(hour+24-start)%24<(end+24-start)%24}

impl Draft{
    fn cap(&self,cx:&App)->Result<Option<f64>,&'static str>{
        let raw=self.cap.read(cx).value();
        if raw.trim().is_empty(){Ok(None)}else{positive(&raw).map(Some).ok_or("Enter a positive memory limit or leave Auto.")}
    }
    fn requirement(&self,d:&Desk,cx:&App)->Result<f64,&'static str>{
        if let Some(id)=&self.policy.model{
            let m=d.models.get(id).filter(|m|d.models.runnable(m)).ok_or("This model is no longer available. Choose another model or enter a size.")?;
            if m.spec.memory_gib>0.{return Ok(m.spec.memory_gib);}
            return Err("Model size unknown. Enter a memory estimate.");
        }
        positive(&self.need.read(cx).value()).ok_or("Enter the expected memory or choose a local model.")
    }
    fn evaluate(&self,d:&Desk,hosts:&Hosts,cx:&App)->Result<(String,String),&'static str>{
        let policy=&self.policy;
        let cap=self.cap(cx)?;
        let need=self.requirement(d,cx)?;
        let memory=Budget::read(d);
        let now=Local::now();
        let mut status=Vec::new();
        let mut observations=Vec::new();
        let network=!policy.personal;
        if network&&d.prefs.effective()!=SecurityProfile::PrivateCloud{status.push("Network work is off in this profile.");}
        if matches!(policy.role,Darkbloom|Malibu)&&!MAC{status.push("Requires Apple silicon.");}
        if policy.role==Darkbloom&&hosts.info().and_then(|(_,m)|m.os_major).is_some_and(|v|v<27){
            status.push("Darkbloom requires macOS 27.");
        }
        if policy.quiet{
            let (start,end)=hours(&self.start.read(cx).value(),&self.end.read(cx).value()).ok_or("Choose two different whole hours from 0 to 23.")?;
            if quiet(now.hour(),start,end){status.push("Quiet hours are active.");}
            observations.push(format!("Quiet from {start:02}:00 to {end:02}:00 · local time"));
        }
        if let Some((at,mac))=hosts.info(){
            observations.push(format!("{} · {}",stamp(at),mac.summary()));
            if policy.battery&&(mac.battery==Some(true)||mac.low_power==Some(true)){status.push("Power pause applies.");}
            if policy.battery&&mac.battery.is_none(){observations.push("Power source unavailable.".into());}
            if policy.heat&&matches!(mac.thermal.as_deref(),Some("serious"|"critical")){status.push("Thermal pause applies.");}
            if policy.heat&&matches!(mac.thermal.as_deref(),None|Some("unknown")){observations.push("Thermal reading unavailable.".into());}
            if Utc::now().signed_duration_since(at).num_minutes()>=5{observations.push("Refresh the device reading before using this plan.".into());}
        }else if policy.battery||policy.heat{observations.push("Power and temperature are unchecked.".into());}
        if memory.memory.active_work_leases.iter().any(|lease|lease.kind.is_background_gpu_serving()){status.push("Another host has the background GPU slot.");}
        if memory.memory.resident_heavy_slots.iter().any(|slot|slot.in_flight>0){status.push("Local inference takes priority.");}
        let summary=if let Some(room)=memory.limit(cap){
            if need>room{status.push("The model exceeds this allowance.");}
            format!("{} GiB needed · {} GiB allowed",amount(need),amount(room))
        }else{format!("{} GiB needed · Device budget unknown",amount(need))};
        observations.insert(0,format!("{} · {summary}",stamp(now.to_utc())));
        let outcome=if status.is_empty(){"No pause from the available readings.".into()}else{status.join(" ")};
        observations.push(outcome);
        Ok((summary,observations.join("\n")))
    }
    fn save(&self,report:String,cx:&App)->Plan{
        let value=|f:&Entity<InputState>|f.read(cx).value().trim().to_owned();
        let (start,end)=if self.policy.quiet{(value(&self.start),value(&self.end))}else{("9".into(),"18".into())};
        let pool=if self.policy.role==Colony{cloak_core::privacy_shield::PrivacyShield::scrub_secrets(&value(&self.pool)).0}else{String::new()};
        Plan{policy:self.policy.clone(),need:if self.policy.model.is_some(){String::new()}else{value(&self.need)},
            cap:value(&self.cap),start,end,pool,report}
    }
}


async fn machine()->Result<(DateTime<Utc>,MacEvent),String>{
    let mut cmd=crate::audio::platform().map_err(|_|"Cloak’s Mac helper is missing.")?;
    let reply=tokio::time::timeout(Duration::from_secs(8),cmd.arg("conditions").output()).await
        .map_err(|_|"The device check timed out.")?.map_err(|_|"Couldn’t read this Mac.")?;
    let event=serde_json::from_slice::<MacEvent>(&reply.stdout).map_err(|_|"This Mac returned an unreadable status.")?;
    if !reply.status.success()||event.state!="ready"{return Err("Mac conditions unavailable.".into());}
    Ok((Utc::now(),event))
}

impl Workspace{
    pub(super) fn host_tab(&mut self,role:Role,tab:View,cx:&mut Context<Self>){
        self.work.stop();self.work.providers.proxy=None;
        self.work.providers.hosts[role].tab=tab;
        self.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
    }
    pub(super) fn plan_service(&mut self,role:Role,id:String,cx:&mut Context<Self>){
        self.work.providers.hosts[role].policy.target=Some(id);
        self.host_tab(role,View::Schedule,cx);
    }
    pub(super) fn open_host(&mut self,plan:Arc<Plan>,w:&mut Window,cx:&mut Context<Self>){
        let role=plan.policy.role;
        if matches!(role,Colony|Serve){self.work.providers.market.host(role==Colony);}
        let draft=&mut self.work.providers.hosts[role];
        draft.policy=plan.policy.clone();
        for(f,value)in [(&draft.need,&plan.need),(&draft.cap,&plan.cap),(&draft.start,&plan.start),(&draft.end,&plan.end),(&draft.pool,&plan.pool)]{
            f.update(cx,|v,cx|v.set_value(value.clone(),w,cx));
        }
        draft.previous=Some(plan);
        self.host_tab(role,View::Schedule,cx);
    }
    fn host_button(&self,role:Role,tab:View,id:&'static str,label:&'static str,cx:&Context<Self>)->Button{
        button(id,label).on_click(cx.listener(move|s,_,_,cx|s.host_tab(role,tab,cx)))
    }
    pub(super) fn host_workspace(&self,role:Role,body:Div,cx:&Context<Self>)->Div{
        use self::View::*;
        let state=&self.work.providers.hosts;
        let draft=&state[role];
        let mut choices=vec![(Device,"Device"),(Schedule,"Plan"),(Models,"Models")];
        if role==Malibu{choices.insert(0,(Pool,"Pool"));}
        if matches!(role,Darkbloom|Malibu){choices.push((Inspect,if role==Darkbloom{"Release"}else{"Verify"}));}
        let tabs=select("host-screen",&choices,draft.tab,cx,move|s,t,_,cx|s.host_tab(role,t,cx));
        let body=body.child(tabs);
        let note=caption(format!("Planning only. Cloak won’t start a host. {}",role.note()),cx);
        if draft.tab==Pool&&self.narrow&&self.work.providers.pool.in_detail(){
            return self.malibu_pool(body,cx).child(note);
        }
        let body=body.child(note);
        match draft.tab{
            Pool=>self.malibu_pool(body,cx),
            Device=>self.host_device(role,body,cx),
            Schedule=>self.host_schedule(role,body,cx),
            Models=>self.host_models(role,body,cx),
            Inspect=>self.host_inspect(role,body,cx),
        }
    }
    fn condition_button(&self,cx:&Context<Self>)->Button{
        let busy=self.work.busy();
        button("host-measure",if busy{"Cancel"}else{"Check Mac"}).primary()
            .on_click(cx.listener(|s,_,w,cx|{
                if s.work.busy(){s.work.stop();cx.notify();return;}
                s.read_work(w,cx,machine(),|s,result,_,_|s.work.providers.hosts.mac=Some(result));
            }))
    }
    fn host_device(&self,role:Role,body:Div,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let state=&self.work.providers.hosts;
        let mut system=panel(cx).p_3().gap_2().child(section(role.platform(state.info().map(|v|v.1))));
        let mut actions=line();
        if cfg!(target_os="macos"){
            let message=match &state.mac{
                Some(Ok((time,reading)))=>format!("{} · {}",reading.summary(),stamp(*time)),
                Some(Err(error))=>error.clone(),
                None=>"Read the macOS version, power source and thermal state on this Mac.".into(),
            };
            actions=actions.child(self.condition_button(cx));
            system=system.child(caption(message,cx));
        }
        if role==Darkbloom{actions=actions.child(self.link("host-apps","Apps",Area::Apps.home(),cx));}
        if role==Malibu{actions=actions.child(self.link("host-cloud","Cloud",Area::Cloud.at("malibu"),cx));}
        let plan=self.host_button(role,View::Schedule,"host-plan","Plan",cx);
        let b=Budget::read(d);
        let mem=&b.memory;
        let ram=d.models.ram.map_or("Memory unknown".into(),|n|format!("{n} GiB installed"));
        let mut capacity=panel(cx).p_3().gap_2().child(section(format!("{ram} · {}",d.models.backend.label())));
        if let Some((limit,left))=b.ceiling.zip(b.left()){
            let used=mem.total_estimated_bytes;
            let pct=(used as f64/limit.max(1) as f64*100.).min(100.);
            capacity=capacity.child(Progress::new("host-budget").accessibility_label("Reserved model memory").value(pct as f32))
                .child(section(format!("{left:.1} GiB left in Cloak’s model budget")))
                .child(caption(format!("{} estimated in use · {} allowed",gib(used),gib(limit)),cx));
        }
        capacity=capacity.child(caption(format!("Models {} · Other tools {} · Background work {}",
            gib(mem.active_heavy_bytes),gib(mem.active_auxiliary_bytes),gib(mem.active_work_lease_bytes)),cx))
            .child(divider(cx))
            .child(caption(format!("{} · {}. Local work takes priority. Only one host can use the background GPU slot.",
                count(d.models.ready().count(),"ready model","ready models"),count(mem.active_work_leases.len(),"reservation","reservations")),cx));
        for slot in &mem.resident_heavy_slots{
            capacity=capacity.child(caption(format!("{} · {} · {}",d.models.label(&slot.model_id),gib(slot.estimated_bytes),
                if slot.in_flight>0{"In use"}else{"Loaded"}),cx));
        }
        capacity=capacity.child(line().child(self.host_button(role,View::Models,"host-library","Model fit",cx))
            .child(self.link("host-local","Local models",Area::Local.at("models"),cx)));
        body.child(system.child(actions.child(plan))).child(capacity)
    }

    fn host_schedule(&self,role:Role,body:Div,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let state=&self.work.providers.hosts;
        let draft=&state[role];
        let policy=&draft.policy;
        let mut size=panel(cx).p_3().gap_2().child(section("Memory plan"));
        if role==Darkbloom{
            size=size.child(select("host-mode",&[(true,"My apps"),(false,"Network")],policy.personal,cx,
                move|s,personal,_,_|s.work.providers.hosts[role].policy.personal=personal));
        }
        if role==Colony{
            size=size.child(caption("Public pool name · no invite codes",cx))
                .child(Input::new(&draft.pool).text_align(TextAlign::Left).id("host-pool").aria_label("Public pool name").w_full().small());
        }
        if let Some(target)=&policy.target{
            let (name,full)=label_link("host-target-name",target,self.narrow);
            size=size.child(caption(format!("Network target · {name}"),cx))
                .child(line().children(full).child(button("host-clear-target","Remove target").on_click(cx.listener(move|s,_,_,cx|{
                    s.work.providers.hosts[role].policy.target=None;cx.notify();
                }))));
        }
        let mut inputs=line().w_full();
        if let Some(id)=&policy.model{
            let (name,full)=label_link("host-model-name",&d.models.label(id),self.narrow);
            size=size.child(caption(format!("Based on local model · {name}"),cx));
            inputs=inputs.children(full).child(button("host-manual","Use a size").on_click(cx.listener(move|s,_,_,cx|{
                s.work.providers.hosts[role].policy.model=None;cx.notify();
            })));
        }else{inputs=inputs.child(number_field("host-size","Need · GiB",&draft.need,cx));}
        size=size.child(inputs.child(number_field("host-cap","Limit · GiB",&draft.cap,cx))
            .child(self.host_button(role,View::Models,"host-choose","Pick model",cx)))
            .child(caption("Auto uses Cloak’s remaining memory budget. Check provider compatibility separately.",cx));
        let mut pauses=panel(cx).p_3().gap_2().child(section("Pause conditions"));
        let mut toggles=line();
        for(i,(label,on))in [("Battery",policy.battery),("Heat",policy.heat),("Quiet hours",policy.quiet)].into_iter().enumerate(){
            toggles=toggles.child(button(("host-pause",i),label).selected(on).when(on,|b|b.icon(Glyph::Check))
                .on_click(cx.listener(move|s,_,_,cx|{
                    let policy=&mut s.work.providers.hosts[role].policy;
                    match i{0=>policy.battery=!on,1=>policy.heat=!on,_=>policy.quiet=!on}
                    cx.notify();
                })));
        }
        pauses=pauses.child(toggles);
        if policy.battery||policy.heat{pauses=pauses.child(caption("Battery includes Low Power Mode. Heat covers serious or critical thermal pressure.",cx));}
        if policy.quiet{
            pauses=pauses.child(line().w_full().child(number_field("host-start","Start hour",&draft.start,cx))
                .child(number_field("host-end","End hour",&draft.end,cx)));
            if let Some((a,b))=hours(&draft.start.read(cx).value(),&draft.end.read(cx).value()){
                let accent=cx.theme().link;
                let muted=cx.theme().border;
                let timeline=h_flex().w_full().gap(px(2.)).children((0..24).map(|hour|{
                    div().flex_1().h(px(12.)).rounded_sm().bg(if quiet(hour,a,b){muted}else{accent})
                }));
                let ticks=h_flex().w_full().justify_between().children(["00","06","12","18","24"].into_iter().map(|n|caption(n,cx)));
                pauses=pauses.child(v_flex().gap_1().child(timeline).child(ticks))
                    .child(caption(format!("{a:02}:00 to {b:02}:00 local · {}",count(((a+24-b)%24) as usize,"hour outside quiet time","hours outside quiet time")),cx));
            }else{pauses=pauses.child(caption("Use different hours from 0 to 23. Overnight ranges are fine.",cx).text_color(cx.theme().danger));}
        }
        let mut result=panel(cx).p_3().gap_2().child(section("Preview"));
        let mut actions=line().child(self.host_button(role,View::Device,"host-conditions","Device",cx));
        if cfg!(target_os="macos"){actions=actions.child(self.condition_button(cx));}
        match draft.evaluate(d,state,cx){
            Ok((_,report))=>{
                actions=actions.child(button("host-save","Save plan").primary().disabled(self.work.providers.shelf.busy)
                    .on_click(cx.listener(move|s,_,_,cx|{
                        let hosts=&s.work.providers.hosts;
                        let draft=&hosts[role];
                        if let Ok((label,report))=draft.evaluate(s.desk.read(cx),hosts,cx){
                            let copy=Arc::new(draft.save(report,cx));
                            s.store_copy(format!("{} · {label}",role.name()),shelf::Document::Host(copy),cx);
                        }
                    })));
                result=result.child(caption(report,cx));
            }
            Err(error)=>result=result.child(caption(error,cx)),
        }
        if let Some(saved)=&draft.previous{
            let report=saved.report.clone();
            actions=actions.child(button("host-previous","Original reading")
                .on_click(move|_,w,cx|work_record("Saved plan",report.clone(),report.clone(),w,cx)));
        }
        body.child(size).child(pauses).child(result.child(actions))
    }


    fn host_models(&self,role:Role,mut body:Div,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let draft=&self.work.providers.hosts[role];
        let left=draft.cap(cx).ok().and_then(|limit|Budget::read(d).limit(limit));
        let caption_=left.map_or_else(||"Set a limit in Plan or check the device budget.".into(),
            |g|format!("{g:.1} GiB available for this plan · Install and verify models in Local."));
        body=body.child(section("Local model fit")).child(caption(caption_,cx))
            .child(line().child(self.link("host-store","Local models",Area::Local.at("models"),cx)));
        let query=draft.models.query(cx);
        let mut rows=d.models.ready().filter(|m|m.spec.display_name.to_lowercase().contains(&query)||m.spec.id.to_lowercase().contains(&query)).collect::<Vec<_>>();
        if rows.is_empty()&&query.is_empty(){return body.child(caption("No local model is ready. You can still plan by memory size.",cx));}
        rows.sort_by(|a,b|a.spec.memory_gib.total_cmp(&b.spec.memory_gib));
        let (tools,page)=draft.models.page(&rows,self.narrow,cx);
        if rows.len()>5||!query.is_empty(){body=body.child(tools);}
        for(i,m)in page.iter().enumerate(){
            let id=m.spec.id.clone();
            let key=id.clone();
            let use_it=button(("host-use",i),"Plan").selected(draft.policy.model.as_ref()==Some(&key))
                .on_click(cx.listener(move|s,_,_,cx|{
                    s.work.providers.hosts[role].policy.model=Some(id.clone());
                    s.host_tab(role,View::Schedule,cx);
                }));
            let chat=button(("host-try",i),"Try locally").on_click(cx.listener(move|s,_,w,cx|{
                if !s.desk.read(cx).models.ready().any(|m|m.spec.id==key){s.notice("The model is unavailable. Check Local models.",cx);return;}
                s.isolated_chat(format!("{} · Model check",role.name()),"Describe three ways to keep a shared computer responsive while running a local model.".into(),w,cx);
                let id=s.route.key.clone();
                s.desk.update(cx,|d,cx|d.edit_chat(&id,false,cx,|c|c.model=key.clone()));
            }));
            let g=m.spec.memory_gib;
            let fit=match left{Some(_) if g<=0.=>"Unknown size",Some(n)if n>=g=>"Fits",Some(_)=>"Over limit",None=>"Unchecked"};
            let status=if d.catalog.verified.contains_key(&m.spec.id){"Verified"}else{"Installed"};
            let detail=format!("{status} · {g:.1} GiB · {fit} · {} token context",number(m.spec.context_tokens as usize));
            let (name,full)=label_link(("host-full-name",i),&m.spec.display_name,self.narrow);
            body=body.child(panel(cx).child(row(name,detail,line().child(use_it).child(chat).children(full),self.narrow,cx)));
        }
        body
    }
}

#[derive(Deserialize)]
struct Release{
    version:String,platform:String,bundle_hash:String,binary_hash:Option<String>,metallib_hash:Option<String>,
    changelog:Option<String>,created_at:Option<String>,active:Option<bool>,
}
impl Release{
    async fn fetch(proxy:Option<String>)->Result<Self,String>{
        let body=public_bytes("Darkbloom","https://api.darkbloom.dev/v1/releases/latest?platform=macos-arm64",1<<20,proxy).await?;
        let release=serde_json::from_slice::<Release>(&body).map_err(|_|"Darkbloom didn’t return release details.")?;
        let valid=|s:&str|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit());
        if release.version.trim().is_empty()||release.platform!="macos-arm64"||!valid(&release.bundle_hash)
            ||[&release.binary_hash,&release.metallib_hash].into_iter().flatten().any(|s|!valid(s)){
            return Err("The release version or SHA-256 value is unreadable.".into());
        }
        Ok(release)
    }
}

struct Artifact{checked:DateTime<Utc>,bytes:usize,digest:String,signature:Option<bool>}
async fn inspect(role:Role,path:std::path::PathBuf,root:std::path::PathBuf)->Result<Artifact,String>{
    use std::io::Write;
    let (temp,digest,bytes)=smol::unblock(move||{
        let (_,bytes)=cloak_core::taskmarket::read_safe_mcp_staging_bytes(&root,&path,256<<20,false)
            .map_err(|_|"Choose a readable CLI file up to 256 MiB.")?;
        let mut tmp=tempfile::NamedTempFile::new().map_err(|_|"Couldn’t create a private temporary file.")?;
        tmp.write_all(&bytes).map_err(|_|"Couldn’t finish copying the file.")?;
        Ok::<_,String>((tmp,cloak_core::taskmarket::sha256_hex_bytes(&bytes),bytes.len()))
    }).await?;
    let signature=if let Ok(mut cmd)=crate::audio::platform(){
        let app=if role==Darkbloom{"darkbloom"}else{"malibu"};
        let status=tokio::time::timeout(Duration::from_secs(20),
            cmd.arg("provider-signature").arg(app).arg(temp.path()).output()).await.ok().and_then(Result::ok);
        status.filter(|o|o.status.success()).and_then(|o|serde_json::from_slice::<MacEvent>(&o.stdout).ok())
            .and_then(|v|match v.state.as_str(){"ready"=>Some(true),"mismatch"=>Some(false),_=>None})
    }else{None};
    Ok(Artifact{checked:Utc::now(),bytes,digest,signature})
}

impl Workspace{
    fn host_inspect(&self,role:Role,mut body:Div,cx:&Context<Self>)->Div{
        let state=&self.work.providers.hosts;
        let draft=&state[role];
        let busy=self.work.busy();
        let local=busy&&state.local_read;
        if role==Darkbloom{
            let mut source=panel(cx).p_3().gap_2().child(section("Mac release"))
                .child(caption("Read the version and published hashes. No installer download.",cx));
            if !local{
                source=source.child(self.public_work("api.darkbloom.dev",cx))
                    .child(line().child(button("host-release","Check release").primary().disabled(busy||self.provider_connection(cx).is_err())
                        .on_click(cx.listener(|s,_,w,cx|{
                            s.work.providers.hosts.local_read=false;
                            s.work.providers.hosts.error=None;
                            let tor=s.work.providers.tor.contains(&s.route.key);
                            s.read_provider(w,cx,Release::fetch,move|s,result,_,_|{
                                let state=&mut s.work.providers.hosts;
                                match result{
                                    Ok(r)=>state.release=Some((Utc::now(),r,tor)),
                                    Err(e)=>state.error=Some(e),
                                }
                            });
                        }))));
            }
            if let Some(error)=&state.error{source=source.child(caption(error.clone(),cx).text_color(cx.theme().danger));}
            if let Some((time,release,tor))=&state.release{
                source=source.child(divider(cx)).child(section(release.version.clone()))
                    .child(caption(format!("Checked {} · {}",stamp(*time),if *tor{"Tor"}else{"Direct"}),cx))
                    .child(caption("Bundle SHA-256",cx)).child(self.text_sections("host-bundle",&release.bundle_hash,cx));
                if release.active==Some(false){source=source.child(caption("The publisher marked this release inactive.",cx));}
                let mut more=line();
                if let Some(digest)=&release.binary_hash{
                    source=source.child(caption("CLI SHA-256",cx)).child(self.text_sections("host-binary",digest,cx));
                    more=more.child(clipboard("db-copy-bin","Copy CLI hash",digest.clone(),cx));
                }
                if let Some(digest)=&release.metallib_hash{
                    more=more.child(clipboard("db-copy-metal","Metal hash",digest.clone(),cx));
                }
                if let Some(notes)=&release.changelog{
                    let date=release.created_at.as_deref().and_then(|s|s.parse::<DateTime<Utc>>().ok()).map(stamp).unwrap_or_default();
                    let text=format!("{} · {date}\n\n{notes}",release.version);
                    more=more.child(button("host-notes","Release notes").on_click(move|_,w,cx|work_record("Notes",text.clone(),text.clone(),w,cx)));
                }
                source=source.child(more);
            }
            body=body.child(source);
        }
        let policy=if role==Darkbloom{"Darkbloom CLI · Team SLDQ2GJ6TL and pinned certificate"}
            else{"Malibu CLI · Team YF7XNRJUG4 and hardened runtime"};
        let open=button("host-file",if local{"Cancel"}else{"Choose CLI…"}).disabled(busy&&!local)
            .on_click(cx.listener(move|s,_,w,cx|{
                if s.work.busy(){s.work.stop();cx.notify();return;}
                let picker=work_file(if role==Darkbloom{"Check Darkbloom"}else{"Check Malibu"},cx);
                let root=s.desk.read(cx).host.root.clone();
                s.work.providers.hosts.local_read=true;
                s.read_work(w,cx,async move{
                    let Some(path)=picker.await?else{return Ok(None)};
                    inspect(role,path,root).await.map(Some)
                },move|s,result,_,_|{
                    let state=&mut s.work.providers.hosts;
                    state.local_read=false;
                    let draft=&mut state[role];
                    match result{
                        Ok(Some(info))=>draft.file=Some(Ok(info)),
                        Err(error)=>draft.file=Some(Err(error)),
                        Ok(None)=>return,
                    }
                    s.scroll.scroll_to_bottom();
                });
            }));
        let mut panel_=panel(cx).p_3().gap_2().child(section("Inspect a local file"))
            .child(caption(policy,cx)).child(caption("Cloak checks a temporary copy offline, without installing or running the file.",cx))
            .child(line().child(open));
        if !local&&let Some(result)=&draft.file{
            match result{
                Err(e)=>panel_=panel_.child(caption(e.clone(),cx).text_color(cx.theme().danger)),
                Ok(info)=>{
                    let status=match info.signature{Some(true)=>"Signature matches this provider",Some(false)=>"Signature could not be confirmed",None=>"Signature check unavailable"};
                    panel_=panel_.child(divider(cx)).child(section(status))
                        .child(caption(format!("{} bytes · {} · SHA-256",number(info.bytes),stamp(info.checked)),cx))
                        .child(self.text_sections("host-digest",&info.digest,cx));
                    if role==Darkbloom&&let Some((_,r,_))=&state.release{
                        let note=match &r.binary_hash{
                            Some(hash)if hash.eq_ignore_ascii_case(&info.digest)=>"Matches the published CLI hash.",
                            Some(_)=>"Different from the listed CLI. Check the version.",
                            None=>"No separate CLI hash was published.",
                        };
                        panel_=panel_.child(caption(note,cx));
                    }
                    panel_=panel_.child(caption("This checks only the chosen copy. Installation permissions and online revocation status remain unchecked.",cx))
                        .child(line().child(clipboard("host-copy","Copy hash",info.digest.clone(),cx)));
                }
            }
        }
        body.child(panel_)
    }
}

