//! The shared SIWA service owns identities, pairing, policy checks and receipts.
//! A window owns just its pending decision and (briefly) a masked pairing input.
use super::*;
use super::lookup::Transport;
use chrono::{Local,Utc};
use cloak_core::{
    SiwaAgentRecord as Agent, SiwaAgentStatus as Status, SiwaIdentityManager as Manager,
    SiwaActionGrant as Grant, SiwaGrantProposal as Proposal, SiwaGrantProposalStatus as ProposalState,
    SiwaSigningAuditEntry as Receipt, GrantCaller, SecurityProfile, agent_home::PolicyEpochStore,
};
use zeroize::Zeroizing;
use gpui_kit::component::input::{Textarea,TextareaState};

#[derive(Default)]
pub(super) struct Identities{
    data:Option<Directory>,
    revision:u64,
    active:Option<Pending>,
    message:Option<String>,
}

impl Identities{
    pub(super) fn requests(&self)->usize{
        self.data.as_ref().map_or(0,|d|d.proposals.iter().filter(|p|p.status==ProposalState::Pending).count())
    }
}

struct Pending{
    transport:Transport,
    abort:tokio::task::AbortHandle,
}
impl Drop for Pending{
    fn drop(&mut self){self.abort.abort();}
}

struct Directory{
    agents:Vec<Agent>,
    grants:Vec<Grant>,
    proposals:Vec<Proposal>,
    receipts:Vec<Receipt>,
}

impl Directory{
    fn read(root:&Path)->Result<Self,cloak_core::SiwaError>{
        let store=Manager::open(root,Default::default());
        Ok(Self{
            agents:store.list_identities()?,
            grants:store.list_grants(None)?,
            proposals:store.list_grant_proposals(None)?,
            receipts:store.read_audit_log(50)?,
        })
    }
    fn agent(&self,id:Uuid)->Option<&Agent>{self.agents.iter().find(|a|a.agent_id==id)}
}

#[derive(Clone)]
enum Action{
    Load, Create(String), Pair(Uuid), Check(Uuid), Pause(Uuid,bool), Decide(Arc<Proposal>,bool),
}
impl Action{
    fn label(&self)->&'static str{
        match self{
            Self::Load=>"Read identities",Self::Create(_)=>"Create",Self::Pair(_)=>"Pair",Self::Check(_)=>"Check pairing",
            Self::Pause(_,true)=>"Pause",Self::Pause(_,false)=>"Resume",
            Self::Decide(_,true)=>"Approve",Self::Decide(_,false)=>"Decline"
        }
    }

    async fn perform(self,root:&Path,transport:Transport,code:Zeroizing<String>)->Result<String,&'static str>{
        let manager=Manager::open(root,Default::default());
        let failed="Couldn’t update this identity. Reload the saved records before trying again.";
        match self{
            Self::Load=>Ok("Read on this device.".into()),
            Self::Create(name)=>{
                manager.create_identity(&name,None).map_err(|_|"Couldn’t create the identity. Check local storage.")?;
                Ok("Identity created on this device.".into())
            }
            Self::Pair(id)=>{
                let proxy=transport.proxy().map(str::to_owned);
                manager.with_tor(proxy.is_some(),proxy).pair_with_regents(id,&code,SecurityProfile::PrivateCloud)
                    .await.map_err(|_|"Pairing could not be confirmed. Check pairing before using another code.")?;
                Ok("Paired with Regents. Permissions are managed separately.".into())
            }
            Self::Check(id)=>{
                let proxy=transport.proxy();
                let result=regents_work::agent(SecurityProfile::PrivateCloud,false,proxy.is_some(),proxy,
                    regents_work::AgentRequest::Status{input:id},root).await.map_err(|_|"Couldn’t check pairing. Check the connection and try again.")?;
                result.items.first().map(|i|i.kind.to_owned()).ok_or("No pairing result was returned.")
            }
            Self::Pause(id,pause)=>{
                if pause{manager.pause_identity(id)}else{manager.resume_identity(id)}.map_err(|_|failed)?;
                Ok(if pause{"Signing paused on this device."}else{"Signing resumed on this device."}.into())
            }
            Self::Decide(p,true)=>{
                let reason="The request or security settings changed. Reopen the latest request.";
                if !manager.get_identity(p.agent_id).is_ok_and(|a|a.status==Status::Active){return Err(reason);}
                let live=PolicyEpochStore::open(root).current(Utc::now()).ok().flatten().ok_or(reason)?;
                manager.approve_grant_proposal(p.proposal_id,&p.proposal_hash,live.policy_epoch).map_err(|_|reason)?;
                Ok("Permission granted for the reviewed request.".into())
            }
            Self::Decide(p,false)=>{
                manager.deny_grant_proposal(p.proposal_id,None).map_err(|_|failed)?;
                Ok("Permission request declined.".into())
            }
        }
    }
}

impl Desk{
    fn start_identity(&mut self,op:Action,transport:Transport,code:Zeroizing<String>,cx:&mut Context<Self>){
        if self.regents.siwa.active.is_some()||!transport.available(self){return;}
        let root=self.host.root.clone();
        let route=transport.clone();
        let worker=crate::inference::runtime().spawn(async move{
            let note=op.perform(&root,route,code).await;
            (note,Directory::read(&root).ok())
        });
        let state=&mut self.regents.siwa;
        state.active=Some(Pending{abort:worker.abort_handle(),transport});
        state.message=None;
        state.revision+=1;
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let result=worker.await;
            let _=weak.update(cx,|d,cx|{
                let state=&mut d.regents.siwa;
                state.active=None;
                state.revision+=1;
                let (note,data)=match result{
                    Ok((result,data))=>(result.unwrap_or_else(str::to_owned),data),
                    Err(_)=>("The operation stopped. Reload and check the current state before trying again.".into(),None)
                };
                state.message=Some(if data.is_none(){format!("{note} Couldn’t read the latest records.")}else{note});
                state.data=data;
                cx.notify();
            });
        }).detach();
    }
}

pub(super) struct Agents{
    list:Browse,
    requests:Browse,
    name:Entity<TextareaState>,
    creating:bool,
    review:Option<Review>,
    verifying:Option<Task<()>>,
}
struct Review{
    operation:Action,
    transport:Transport,
    revision:u64,
    code:Option<Entity<InputState>>,
}
impl Agents{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let name=cx.new(|cx|TextareaState::new(w,cx).auto_grow(1,6).submit_on_enter(true).placeholder("Agent name"));
        cx.subscribe_in(&name,w,|s,f,e,w,cx|match e{
            InputEvent::Change=>cx.notify(),
            InputEvent::PressEnter{..} if s.route==Area::Regents.at("siwa")&&s.regents.agents.creating&&s.regents.agents.review.is_none()=>{
                let name=label_text(&f,cx);
                if (1..=80).contains(&name.chars().count()){s.review_identity(Action::Create(name),w,cx);}
            }
            _=>{}
        }).detach();
        Self{list:Browse::new(w,cx),requests:Browse::new(w,cx),name,creating:false,review:None,verifying:None}
    }

    pub(super) fn close(&mut self){self.review=None;self.verifying=None;}
    pub(super) fn sync(&mut self,d:&Desk){
        let state=&d.regents.siwa;
        if let Some(job)=&state.active && !job.transport.available(d){job.abort.abort();}
        if self.review.as_ref().is_some_and(|r|!r.transport.available(d)||r.revision!=state.revision){self.close();}
    }
}

fn name(status:Status)->&'static str{
    match status{Status::Active=>"Active",Status::Paused=>"Paused",Status::Revoked=>"Revoked"}
}
fn caller(c:GrantCaller)->String{
    match c{GrantCaller::NativeChat=>"Cloak Chat".into(),GrantCaller::App(id)=>format!("App {id}")}
}
fn scope(p:&Proposal)->String{
    let lifetime=p.ttl_minutes.map_or_else(||"No set expiry".into(),|n|count(n as usize,"minute","minutes"));
    let actions=p.allowed_actions.iter().map(|a|a.summary()).collect::<Vec<_>>().join("\n");
    let task=p.task_label.as_deref().filter(|t|!t.trim().is_empty()).map_or(String::new(),|s|format!("\nTask name from caller\n{s}"));
    format!("{}\n{}\n{}\n{}\n{} · {}\nRequest {}\n{}{task}",
        caller(p.authenticated_caller),p.service_audience,p.allowed_origins.join("\n"),actions,
        count(p.max_calls as usize,"call","calls"),lifetime,p.proposal_id,p.proposal_hash)
}

impl Workspace{
    fn review_identity(&mut self,op:Action,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        if d.regents.siwa.active.is_some(){return;}
        let transport=if matches!(op,Action::Pair(_)|Action::Check(_)){
            let Ok(route)=self.regents.lookups.transport(d)else{return;};
            route
        }else{Transport::Device};
        let revision=d.regents.siwa.revision;
        let code=if matches!(op,Action::Pair(_)){
            let code=cx.new(|cx|InputState::new(w,cx).masked(true).placeholder("One-time code"));
            cx.subscribe(&code,|_,_,e,cx|if matches!(e,InputEvent::Change){cx.notify();}).detach();
            code.update(cx,|field,cx|field.focus(w,cx));
            Some(code)
        }else{None};
        self.regents.agents.review=Some(Review{operation:op,transport,revision,code});
        self.scroll.set_offset(point(px(0.),px(0.)));
        cx.notify();
    }

    fn commit_identity(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let Some(review)=self.regents.agents.review.as_ref()else{return;};
        let desk=self.desk.read(cx);
        if review.revision!=desk.regents.siwa.revision||!review.transport.available(desk){return;}
        if let Action::Decide(proposal,true)=&review.operation{
            if self.regents.agents.verifying.is_some(){return;}
            let candidate=proposal.clone();
            let epoch=candidate.policy_epoch;
            let available=self.desk.update(cx,|d,cx|{
                d.observe_policy(cx);
                d.home.policy.as_ref().is_some_and(|p|p.policy_epoch==epoch&&epoch!=0)
            });
            if !available{
                self.regents.agents.close();
                self.notice("The app permissions changed. Request a new review.",cx);
                return;
            }
            let prompt=format!("Approve {} for agent {}? Request {} · {}",
                count(candidate.max_calls as usize,"call","calls"),candidate.agent_id,candidate.proposal_id,candidate.proposal_hash);
            self.regents.agents.verifying=Some(cx.spawn_in(w,async move|weak,cx|{
                let approved=smol::unblock(move||crate::broker::approve(&prompt,45).0).await;
                let _=weak.update(cx,|s,cx|{
                    let Some(Review{operation:Action::Decide(current,true),revision,..})=&s.regents.agents.review else{return;};
                    if !Arc::ptr_eq(current,&candidate){return;}
                    let revision=*revision;
                    s.regents.agents.review=None;
                    s.regents.agents.verifying=None;
                    if !approved{s.notice("Owner approval was not completed.",cx);return;}
                    let accepted=s.desk.update(cx,|d,cx|{
                        d.observe_policy(cx);
                        if d.home.policy.as_ref().is_none_or(|p|p.policy_epoch!=epoch)
                            || d.regents.siwa.revision!=revision{return false;}
                        d.start_identity(Action::Decide(candidate,true),Transport::Device,Zeroizing::default(),cx);
                        true
                    });
                    if !accepted{s.notice("The request changed before approval. Review the latest details.",cx);}
                });
            }));
        }else if let Some(review)=self.regents.agents.review.take(){
            let code=Zeroizing::new(review.code.as_ref().map_or_else(String::new,|field|field.read(cx).value().trim().to_owned()));
            if matches!(review.operation,Action::Create(_)){
                self.regents.agents.creating=false;
                self.regents.agents.name.update(cx,|i,cx|i.set_value("",w,cx));
            }
            self.desk.update(cx,move|d,cx|d.start_identity(review.operation,review.transport,code,cx));
        }
        cx.notify();
    }

    pub(super) fn siwa_page(&self,mut page:Div,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let state=&d.regents.siwa;
        let view=&self.regents.agents;
        if let Some(r)=&view.review{return page.child(self.identity_confirmation(r,cx));}
        let busy=state.active.is_some();
        let mut controls=h_flex().flex_wrap().gap_2();
        let requests=self.route.detail.as_deref()==Some("requests");
        if self.route.detail.is_some(){
            controls=controls.child(self.link("siwa-list","Identities",Area::Regents.at("siwa"),cx).icon(Glyph::ChevronLeft));
        }
        controls=controls.child(button("siwa-load",if state.data.is_some(){"Refresh"}else{"Read identities"})
            .when(state.data.is_none(),|b|b.primary()).disabled(busy)
            .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.start_identity(Action::Load,Transport::Device,Zeroizing::default(),cx)))));
        if state.data.is_some()&&self.route.detail.is_none(){
            let pending=state.requests();
            if pending>0{
                controls=controls.child(self.link("siwa-requests",count(pending,"request","requests"),
                    Area::Regents.at("siwa").detail("requests"),cx));
            }
            controls=controls.child(button("siwa-new",if view.creating{"Close"}else{"New identity"}).disabled(busy)
                .on_click(cx.listener(|s,_,w,cx|{
                    let view=&mut s.regents.agents;
                    view.creating=!view.creating;
                    if view.creating{view.name.update(cx,|f,cx|f.focus(w,cx));}
                    cx.notify();
                })));
        }
        page=page.child(controls);
        if let Some(job)=&state.active{
            page=page.child(LiveRegion::new("siwa-active",if job.transport==Transport::Device{"Updating local identities…"}else{"Contacting Regents…"}).text_sm());
            if job.transport!=Transport::Device{
                let abort=job.abort.clone();
                page=page.child(h_flex().child(button("siwa-stop","Stop waiting").on_click(move|_,_,_|abort.abort())));
            }
        }else if let Some(note)=&state.message{
            page=page.child(LiveRegion::new("siwa-notice",note.clone()).text_sm());
        }
        let Some(data)=&state.data else{
            return page.child(caption("Pairing links an agent to your Regents account. Each app needs separate permission to use it.",cx));
        };
        if let Some(id)=self.route.detail.as_ref().and_then(|v|v.strip_prefix("identity-")).and_then(|s|s.parse().ok()){
            return match data.agent(id){
                Some(agent)=>self.siwa_detail(page,agent,data,busy,cx),
                None=>page.child(caption("This identity is no longer available.",cx))
            };
        }
        if requests{
            page=page.child(section("Agents with requests"));
            if state.requests()==0{return page.child(caption("No pending requests.",cx));}
        }else if view.creating{
            let name=label_text(&view.name,cx);
            let valid=(1..=80).contains(&name.chars().count());
            page=page.child(panel(cx).p_4().gap_2()
                .child(Textarea::new(&view.name).accessibility_id("siwa-name").aria_label("Agent name"))
                .child(caption(if !valid&&!name.is_empty(){"Shorten the name to 80 characters."}else{"Use a name up to 80 characters."},cx))
                .when(valid,|v|v.children(name_advice(&name,cx)))
                .child(h_flex().child(button("siwa-create","Review").primary().disabled(!valid||busy)
                    .on_click(cx.listener(move|s,_,w,cx|s.review_identity(Action::Create(name.clone()),w,cx))))));
        }
        if data.agents.is_empty(){page=page.child(caption("No agent identities in this desk.",cx));}
        else{
            let mut pending=BTreeMap::<Uuid,usize>::new();
            for p in data.proposals.iter().filter(|p|p.status==ProposalState::Pending){*pending.entry(p.agent_id).or_default()+=1;}
            let source=if requests{&view.requests}else{&view.list};
            let query=source.query(cx);
            let agents=data.agents.iter().filter(|a|(!requests||pending.contains_key(&a.agent_id))
                &&(query.is_empty()||a.name.to_lowercase().contains(&query)||a.address.to_lowercase().contains(&query))).collect::<Vec<_>>();
            let (filter,list)=source.page(&agents,self.narrow,cx);
            if data.agents.len()>5||!query.is_empty()||agents.is_empty(){page=page.child(filter);}
            let mut group=panel(cx);
            for (i,agent) in list.iter().enumerate(){
                let id=agent.agent_id;
                let mut note=format!("{}{}",name(agent.status),address_hint(&agent.address));
                if let Some(&n)=pending.get(&id){note.push_str(&format!(" · {}",count(n,"request","requests")));}
                if i>0{group=group.child(divider(cx));}
                group=group.child(entry_button(("siwa-agent",i),&agent.name,&note,Glyph::FingerprintPattern,self.narrow,cx)
                    .on_click(cx.listener(move|s,_,w,cx|s.go(Area::Regents.at("siwa").detail(format!("identity-{id}")),w,cx))));
            }
            if !list.is_empty(){page=page.child(group);}
        }
        page.child(h_flex().flex_wrap().gap_2().child(self.link("siwa-apps","App permissions",Area::Apps.at("permissions"),cx)))
    }

    fn identity_confirmation(&self,r:&Review,cx:&Context<Self>)->Div{
        let agent_id=match &r.operation{
            Action::Pair(id)|Action::Check(id)|Action::Pause(id,_)=>Some(*id),
            Action::Decide(p,_)=>Some(p.agent_id),
            _=>None
        };
        let agent=agent_id.and_then(|id|self.desk.read(cx).regents.siwa.data.as_ref()?.agent(id));
        let note=match &r.operation{
            Action::Load=>String::new(),
            Action::Create(name)=>format!("Create “{name}” with a new signing identity on this device. No pairing or app permission will be added."),
            Action::Pause(_,true)=>"Stop new signatures from this identity. Previously issued external permissions stay unchanged.".into(),
            Action::Pause(_,false)=>"Resume signing under the permissions that are still active for this identity.".into(),
            Action::Pair(_)=>"Send this agent’s public identity, name and one-time code to regents.sh. No app permission is granted.".into(),
            Action::Check(_)=>"Send a signed request to regents.sh to check this identity’s pairing.".into(),
            Action::Decide(p,_)=>scope(p)
        };
        let mut form=panel(cx).p_4().gap_3().child(section(format!("{}?",r.operation.label())));
        if let Some(a)=agent{
            form=form.child(self.text_sections("siwa-who",&format!("{}\n{}",a.name,a.address),cx));
        }
        form=form.children(match &r.operation{
            Action::Create(n)=>name_advice(n,cx),
            Action::Pair(_)=>agent.and_then(|a|name_advice(&a.name,cx)),
            _=>None
        }).child(self.text_sections("siwa-scope",&note,cx));
        if r.transport!=Transport::Device{
            form=form.child(caption(if r.transport.proxy().is_some(){"Connection via Tor"}else{"Direct connection"},cx));
        }
        let mut blocked=self.regents.agents.verifying.is_some();
        if let Some(code)=&r.code{
            let value=code.read(cx).value();
            let value=value.trim();
            let invalid=value.len()>128||value.starts_with("kfp_");
            blocked|=invalid||value.is_empty();
            form=form.child(Input::new(code).id("siwa-code").text_align(TextAlign::Left).aria_label("One-time pairing code"))
                .child(caption(if invalid{"Use a one-time agent pairing code."}else{"Use the one-time code from Pair New Agent on Regents."},cx));
        }
        if blocked&&r.code.is_none(){form=form.child(caption("Waiting for device approval…",cx));}
        form.child(h_flex().flex_wrap().gap_2()
            .child(button("siwa-cancel","Cancel").on_click(cx.listener(|s,_,_,cx|{s.regents.agents.close();cx.notify();})))
            .child(button("siwa-confirm",r.operation.label()).primary().disabled(blocked)
                .on_click(cx.listener(|s,_,w,cx|s.commit_identity(w,cx)))))
    }
}


impl Workspace{
    fn siwa_detail(&self,mut page:Div,agent:&Agent,data:&Directory,busy:bool,cx:&Context<Self>)->Div{
        let id=agent.agent_id;
        let actions=|key:&str,op:Action,enabled:bool|{
            button(format!("siwa-{key}"),op.label()).disabled(!enabled||busy)
                .on_click(cx.listener(move|s,_,w,cx|s.review_identity(op.clone(),w,cx)))
        };
        let status=name(agent.status);
        let active=agent.status==Status::Active;
        let online=self.regents.lookups.transport(self.desk.read(cx));
        let mut pairs=agent.pairings.iter().map(|p|format!("{} · {}",p.service_origin,p.paired_at.with_timezone(&Local).format("%b %-d, %Y"))).collect::<Vec<_>>();
        if pairs.is_empty(){pairs.push("No saved pairing".into());}
        let mut info=panel(cx).p_4().gap_2().child(section(status))
            .child(self.text_sections("siwa-identity",&format!("{}\n{}\n{}\n\n{}",agent.name,agent.address,agent.custody_label,pairs.join("\n")),cx));
        if agent.status!=Status::Revoked{
            let paired=agent.pairings.iter().any(|p|p.audience==cloak_core::DEFAULT_SIWA_AUDIENCE&&p.service_origin==cloak_core::DEFAULT_REGENTS_SERVICE_URL);
            let mut controls=h_flex().flex_wrap().gap_2().child(actions("pause",Action::Pause(id,active),true));
            if active{
                if !paired{controls=controls.child(actions("pair",Action::Pair(id),online.is_ok()));}
                controls=controls.child(actions("check",Action::Check(id),online.is_ok()))
                    .child(self.regents_browser("https://regents.sh/account/agents","Regents",cx));
                if let Err(problem)=online{
                    info=info.child(caption(problem,cx));
                }
            }
            info=info.child(controls);
        }
        page=page.child(info);
        if active{
            page=page.child(self.siwa_connection(cx));
        }
        for (n,p) in data.proposals.iter().filter(|p|p.agent_id==id&&p.status==ProposalState::Pending).enumerate(){
            let p=Arc::new(p.clone());
            let auth=cfg!(target_os="macos")&&active;
            page=page.child(panel(cx).p_4().gap_3().child(section("Permission request"))
                .child(self.text_sections(&format!("siwa-proposal-{n}"),&scope(&p),cx))
                .when(!auth,|panel|panel.child(caption("Approval needs an active identity and device approval on macOS.",cx)))
                .child(h_flex().flex_wrap().gap_2()
                    .child(actions(&format!("decline-{n}"),Action::Decide(p.clone(),false),true))
                    .child(actions(&format!("approve-{n}"),Action::Decide(p,true),auth))));
        }
        let mut grants=vec![];
        for g in data.grants.iter().filter(|g|g.agent_id==id){
            let status=if !g.is_active(Utc::now()){"Inactive"}else if active{"Active"}else{status};
            let life=g.expires_at.map_or_else(||"No set expiry".into(),|d|format!("{} {}",if d>Utc::now(){"Expires"}else{"Expired"},d.with_timezone(&Local).format("%b %-d, %Y %H:%M")));
            let allowed=g.allowed_actions.iter().map(|a|a.summary()).collect::<Vec<_>>().join("\n");
            grants.push(format!("{} · {}\n{}\n{}\n{}\n{} · {life}",status,caller(g.authenticated_caller),g.service_audience,
                g.allowed_origins.join("\n"),allowed,count(g.max_calls.saturating_sub(g.used_calls) as usize,"call remaining","calls remaining")));
        }
        page=page.child(section(count(grants.len(),"permission","permissions")));
        if !grants.is_empty(){page=page.child(panel(cx).p_4().child(self.text_sections("siwa-grants",&grants.join("\n\n"),cx)));}
        let audit=data.receipts.iter().filter(|r|r.agent_id==id)
            .map(|r|format!("{} · {}\n{} · {}",r.recorded_at.with_timezone(&Local).format("%b %-d, %H:%M"),r.decision,caller(r.caller),r.summary))
            .collect::<Vec<_>>();
        if !audit.is_empty(){
            page=page.child(section("Recent decisions")).child(panel(cx).p_4().child(self.text_sections("siwa-audit",&audit.join("\n\n"),cx)));
        }
        page
    }

    fn siwa_connection(&self,cx:&Context<Self>)->Div{
        let view=&self.regents.lookups;
        let d=self.desk.read(cx);
        if d.prefs.effective()!=SecurityProfile::PrivateCloud{
            return h_flex().child(self.link("siwa-network","Connection settings",Area::Settings.home(),cx));
        }
        let mut controls=v_flex().w_full().min_w_0().gap_2()
            .child(h_flex().gap_2()
                .child(gpui_kit::component::switch::Switch::new("siwa-use-tor").small().checked(view.tor)
                    .accessibility_label("Use Tor for public reads and SIWA in this window")
                    .on_change(cx.listener(|s,&value,_,cx|{s.regents.lookups.tor=value;cx.notify();})))
                .child(caption("Use Tor for public reads and SIWA in this window",cx).min_w_0().flex_1()));
        if view.tor&&!d.cloud.tor.ready(){controls=controls.child(self.tor_panel(cx));}
        controls
    }
}

