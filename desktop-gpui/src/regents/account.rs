//! The core account manager owns the session and challenge. Keep codes in the
//! initiating window. Never persist a code or use an account on a page visit.
use super::*;
use chrono::{DateTime,Local,Utc};
use cloak_core::{
    SecurityProfile,SecretStore,
    regents_account::{
        RegentsAccountManager as Manager, RegentsAccountError as Error,
        RegentsAccountStatusDto as Snapshot, RegentsAccountSummary as Summary,
        PendingDeviceLink as Pending, DeviceLinkPollStatus as Poll,
        RegentsDirectoryResponse as Directory, RegentsInboxResponse as Inbox,
        RegentsTechtreeOrder as Order, RegentsTechtreeDownloadResult as Download,
    },
};
use gpui_kit::component::input::{Textarea,TextareaState};
use std::{path::PathBuf,time::Duration};

#[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord)]
enum Page { Summary, Devices, Inbox, Orders }
impl Page {
    fn key(self)->&'static str {
        match self{Self::Summary=>"summary",Self::Devices=>"devices",Self::Inbox=>"inbox",Self::Orders=>"orders"}
    }
    fn label(self)->&'static str {
        match self{Self::Summary=>"Linked",Self::Devices=>"Directory",Self::Inbox=>"Inbox",Self::Orders=>"Techtree"}
    }
    fn route(self)->crate::Route {
        let route=Area::Regents.at("account");
        if self==Self::Summary{route}else{route.detail(self.key())}
    }
}

#[derive(Clone)]
struct Package {
    order:String,
    digest:Option<String>,
    filename:Option<String>,
}
struct Row {
    id:Uuid,
    title:String,
    note:String,
    details:String,
    package:Option<Package>,
}
impl Row {
    fn new(title:&str,note:&str,details:String)->Self{
        Self{id:Uuid::new_v4(),title:title.into(),note:note.into(),details,package:None}
    }
}

fn unix(time:i64)->String{
    if time>0&&let Some(t)=DateTime::from_timestamp(time,0){
        return t.with_timezone(&Local).format("%b %-d, %Y %H:%M").to_string();
    }
    "Unknown".into()
}
fn timestamp(value:&str)->String{
    DateTime::parse_from_rfc3339(value).map_or_else(|_|"Unknown".into(),|t|unix(t.timestamp()))
}
fn status(value:&str)->String{
    let text=value.trim().replace('_'," ");
    let mut chars=text.chars();
    let Some(first)=chars.next()else{return "No status".into();};
    format!("{}{}",first.to_uppercase(),chars.as_str())
}
fn device(platform:&str,last_seen:i64,id:&str)->String{
    let name=match platform{"ios"=>"iOS","macos"=>"macOS","windows"=>"Windows","linux"=>"Linux","android"=>"Android",other=>other};
    let mut lines=vec![fallback(name,"Device").to_owned()];
    if last_seen>0{lines.push(format!("Last seen {}",unix(last_seen)));}
    lines.push(id.to_owned());
    lines.join("\n")
}
fn fallback<'a>(value:&'a str,default:&'a str)->&'a str{
    if value.trim().is_empty(){default}else{value}
}

fn summary(s:&Summary,id:Option<&str>)->Vec<Row>{
    let devices=s.linked_devices.iter().map(|d|{
        let local=Some(d.device_id.as_str())==id;
        Row::new(fallback(&d.label,"Device"),if local{"This device"}else{"Linked device"},
            device(&d.platform,d.last_seen_at_unix,&d.device_id))
    });
    let wallets=s.linked_wallets.iter().map(|w|{
        let network=status(fallback(&w.chain_type,"Linked"));
        Row::new("Read-only wallet",&format!("{network}{}",address_hint(&w.address)),format!("{}\n{}",w.address,w.wallet_client_type))
    });
    devices.chain(wallets).collect()
}

fn directory(d:Directory)->Vec<Row>{
    let desktops=d.cloak_desktops.into_iter().map(|d|{
        let mut detail=device(&d.platform,d.last_seen_at_unix,&d.device_id);
        if let Some(f)=d.fingerprint{detail.push_str(&format!("\nFingerprint\n{f}"));}
        Row::new(fallback(&d.label,"Desktop"),"Desktop",detail)
    });
    let sprites=d.cloud_sprites.into_iter().map(|s|Row::new(
        fallback(&s.sprite_name,"Cloud workspace"),"Cloud workspace",
        format!("{}\n{}",status(&s.status),s.observed_at.as_deref().map(timestamp).unwrap_or_default())));
    let agents=d.siwa_agents.into_iter().map(|a|Row::new(
        fallback(&a.name,"Agent"),"SIWA agent",
        format!("{}\n{}",a.harness,a.last_contact_at.as_deref().map(timestamp).unwrap_or_default())));
    desktops.chain(sprites).chain(agents).collect()
}

fn inbox(i:Inbox)->Vec<Row>{
    i.items.into_iter().map(|i|{
        let mut detail=format!("{}\n{}\n{}",status(&i.kind),timestamp(&i.created_at),i.summary);
        if let Some(device)=i.machine_name{detail.push_str(&format!("\nDevice · {device}"));}
        if let Some(expires)=i.expires_at{detail.push_str(&format!("\nExpiry · {}",timestamp(&expires)));}
        Row::new(fallback(&i.title,"Account message"),&status(&i.status),detail)
    }).collect()
}

fn orders(rows:Vec<Order>)->Vec<Row>{
    rows.into_iter().map(|o|{
        let mut lines=vec![format!("Order {}",o.id)];
        if !o.lane.is_empty(){lines.push(status(&o.lane));}
        for (label,value) in [("Model",o.preferred_model),("Stage",o.stage),("Verdict",o.verdict),
            ("Requested",o.requested_at.map(|s|timestamp(&s))),("Delivered",o.delivered_at.map(|s|timestamp(&s))),
            ("File",o.package_filename.clone()),("SHA-256",o.package_sha256.clone())]{
            if let Some(text)=value.filter(|s|!s.is_empty()){lines.push(format!("{label}\n{text}"));}
        }
        let mut note=status(&o.state);
        if let Some(n)=o.progress_percent{note.push_str(&format!(" · {n}%"));}
        let mut row=Row::new(fallback(&o.title,"Techtree order"),&note,lines.join("\n"));
        if o.package_ready{row.package=Some(Package{order:o.id,digest:o.package_sha256,filename:o.package_filename});}
        row
    }).collect()
}

#[derive(Default)]
pub(super) struct Store {
    manager:Option<Arc<Manager>>,
    snapshot:Option<Snapshot>,
    pages:BTreeMap<Page,(i64,Vec<Row>)>,
    saved:Option<Download>,
    active:Option<Busy>,
    revision:u64,
    link:Option<Uuid>,
    message:Option<&'static str>,
    expiry:Option<Task<()>>,
}
struct Busy {
    label:&'static str,
    cloud:bool,
    abort:tokio::task::AbortHandle,
}
impl Drop for Busy{fn drop(&mut self){self.abort.abort();}}

impl Store {
    fn connected(&self)->Option<&Summary>{
        let s=self.snapshot.as_ref()?;
        if !s.connected||s.session_expires_at_unix.is_none_or(|v|v<=now()){return None;}
        s.account.as_ref()
    }

    pub(super) fn recent(&self)->Vec<(&'static str,String,crate::Route)>{
        let mut rows=Vec::new();
        if self.connected().is_some(){
            if let Some((time,list))=self.pages.get(&Page::Inbox)&&!list.is_empty(){
                rows.push(("Account inbox",format!("{} · {}",count(list.len(),"message","messages"),unix(*time)),Page::Inbox.route()));
            }
            if let Some((time,list))=self.pages.get(&Page::Orders)&&!list.is_empty(){
                let ready=list.iter().filter(|r|r.package.is_some()).count();
                let label=if ready==0{count(list.len(),"order","orders")}else{count(ready,"package ready","packages ready")};
                rows.push(("Techtree orders",format!("{label} · {}",unix(*time)),Page::Orders.route()));
            }
        }
        rows
    }

    fn install(&mut self,snapshot:Option<Snapshot>,cx:&mut Context<Desk>){
        let prev=std::mem::replace(&mut self.snapshot,snapshot);
        self.expiry=None;
        if self.connected().is_none()||binding(prev.as_ref())!=binding(self.snapshot.as_ref()){
            self.pages.clear();
            self.saved=None;
        }
        if let Some(s)=self.snapshot.as_ref()&&let Some(account)=self.connected()&&let Some(end)=s.session_expires_at_unix{
            let rows=summary(account,s.device_id.as_deref());
            self.pages.insert(Page::Summary,(now(),rows));
            self.link=None;
            self.expiry=Some(cx.spawn(async move|weak,cx|{
                until(end).await;
                let _=weak.update(cx,|d,cx|{
                    let store=&mut d.regents.account;
                    if binding(store.snapshot.as_ref()).is_some_and(|(_,_,expiry)|expiry==end){
                        store.revision+=1;
                        store.expire();
                        cx.notify();
                    }
                });
            }));
        }else if self.snapshot.as_ref().is_some_and(|s|s.connected){self.expire();}
    }
    fn expire(&mut self){
        if let Some(s)=&mut self.snapshot{
            s.connected=false;s.account=None;s.device_id=None;
        }
        self.pages.clear();self.saved=None;
        self.message=None;
    }
}

fn now()->i64{Utc::now().timestamp()}
async fn until(deadline:i64){
    while deadline>now(){
        smol::Timer::after(Duration::from_secs(deadline.saturating_sub(now()).clamp(0,3600) as u64)).await;
    }
}
fn binding(s:Option<&Snapshot>)->Option<(&str,&str,i64)>{
    let s=s?;
    Some((&s.account.as_ref()?.privy_user_id,s.device_id.as_deref()?,s.session_expires_at_unix?))
}


#[derive(Clone)]
enum Action {
    Read, Start(String), Check(Arc<Pending>), Disconnect, Fetch(Page), Save(Package,PathBuf),
}
enum Reply {
    Note(&'static str),
    Link(Arc<Pending>,Option<Arc<qrcode::QrCode>>),
    Poll(Poll),
    Rows(Page,Vec<Row>),
    Saved(Download),
}
impl Action {
    fn label(&self)->&'static str{
        match self{
            Self::Read=>"Reading local status…",Self::Start(_)=>"Requesting a device link…",Self::Check(_)=>"Checking approval…",
            Self::Disconnect=>"Disconnecting…",Self::Fetch(_)=>"Reading this account…",Self::Save(..)=>"Downloading and checking the package…"
        }
    }
    fn allowed(&self,state:&Store,cloud:bool)->bool{
        let connected=state.connected().is_some();
        match self{
            Self::Read=>true,
            Self::Disconnect=>state.snapshot.as_ref().is_some_and(|s|s.session_expires_at_unix.is_some()),
            Self::Start(_)|Self::Check(_)=>cloud&&state.snapshot.is_some()&&!connected,
            _=>cloud&&connected,
        }
    }
    async fn run(self,m:&Manager,profile:SecurityProfile)->Result<Reply,Error>{
        Ok(match self {
            Self::Read=>Reply::Note("Read on this device."),
            Self::Start(label)=>{
                let link=m.start_device_link(profile,&label,std::env::consts::OS,env!("CARGO_PKG_VERSION")).await?;
                let qr=qrcode::QrCode::new(link.qr_url.as_bytes()).ok().map(Arc::new);
                Reply::Link(Arc::new(link),qr)
            }
            Self::Check(link)=>Reply::Poll(m.poll_device_link(profile,&link).await?),
            Self::Disconnect=>Reply::Note(if m.disconnect(profile).await?{"Disconnected on this device and Regents."}
                else{"Disconnected locally. Check Regents to confirm removal there."}),
            Self::Fetch(page)=>Reply::Rows(page,match page{
                Page::Summary=>{m.refresh_summary(profile).await?;return Ok(Reply::Note("Linked devices and wallets updated."));}
                Page::Devices=>directory(m.fetch_directory(profile).await?),
                Page::Inbox=>inbox(m.fetch_inbox(profile).await?),
                Page::Orders=>orders(m.fetch_techtree_orders(profile).await?),
            }),
            Self::Save(p,dir)=>Reply::Saved(m.download_techtree_order_package(profile,&p.order,
                p.digest.as_deref(),p.filename.as_deref(),&dir).await?),
        })
    }
}

fn failure(reason:&Error)->&'static str{
    match reason{
        Error::ChallengeExpired=>"This link expired. Start again.",
        Error::ChallengeRejected(_)=>"Regents declined this link. Check the saved account before trying again.",
        Error::Storage(_)|Error::Io(_)=>"Couldn’t read or save on this device. Check storage and permissions.",
        Error::Network(_)=>"Couldn’t confirm the request. Check the connection and try again.",
        Error::ProfileBlocked(_)=>"The connection settings don’t allow this request.",
        _=>"Couldn’t verify the response. Check the account on Regents."
    }
}

struct Challenge {
    pending:Arc<Pending>,
    qr:Option<Arc<qrcode::QrCode>>,
    expires:i64,
    retry_at:i64,
}
struct Review {
    action:Action,
    revision:u64,
    profile:SecurityProfile,
}

pub(super) struct View {
    name:Entity<TextareaState>,
    review:Option<Review>,
    challenge:Option<Challenge>,
    request:Option<(Uuid,tokio::task::AbortHandle)>,
    link:Option<Uuid>,
    note:Option<&'static str>,
    clock:Option<Task<()>>,
    picker:Option<Task<()>>,
    lists:[Browse;4],
    expanded:Option<Uuid>,
}

impl View {
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let label=match std::env::consts::OS{"macos"=>"My Mac","windows"=>"My PC",_=>"My desktop"};
        let name=cx.new(|cx|TextareaState::new(w,cx).auto_grow(1,5).submit_on_enter(true)
            .default_value(label).placeholder("Device name"));
        cx.subscribe(&name,|s,f,e,cx|match e{
            InputEvent::Change=>cx.notify(),
            InputEvent::PressEnter{..} if s.route.area==Area::Regents&&s.route.key=="account"=>{
                let label=label_text(&f,cx);
                if (1..=80).contains(&label.chars().count())&&s.regents.account.review.is_none(){s.review_account(Action::Start(label),cx);}
            }
            _=>{}
        }).detach();
        Self{name,review:None,challenge:None,request:None,link:None,note:None,clock:None,picker:None,
            lists:std::array::from_fn(|_|Browse::new(w,cx)),expanded:None}
    }
    pub(super) fn close(&mut self){
        if let Some((_,abort))=self.request.take(){abort.abort();}
        self.link=None;self.challenge=None;self.review=None;self.note=None;self.clock=None;self.picker=None;
    }
    pub(super) fn sync(&mut self,d:&Desk){
        let state=&d.regents.account;
        let profile=d.prefs.effective();
        let cloud=profile==SecurityProfile::PrivateCloud;
        if !cloud{
            if let Some(job)=&state.active&&job.cloud{job.abort.abort();}
            self.picker=None;
        }
        if self.review.as_ref().is_some_and(|r|r.revision!=state.revision||r.profile!=profile){
            self.review=None;
            self.note=Some("Account or connection settings changed. Review again before continuing.");
        }
        if self.link.is_some()&&(!cloud||self.link!=state.link){
            self.close();
            if !cloud{self.note=Some("The connection changed. The device link closed.");}
        }
    }

    fn advance(&mut self,id:Uuid,reply:Option<Reply>,cx:&mut Context<Workspace>){
        if self.request.as_ref().is_none_or(|(token,_)|*token!=id){return;}
        self.request=None;
        match reply {
            Some(Reply::Link(pending,qr))=>{
                let expires=pending.expires_at_unix;
                self.challenge=Some(Challenge{pending,qr,expires,retry_at:now()});
            }
            Some(Reply::Poll(Poll::Pending{expires_at_unix}))=>{
                if let Some(c)=&mut self.challenge{c.expires=c.expires.min(expires_at_unix);}
                self.note=Some("Still waiting for approval.");
            }
            Some(Reply::Poll(_))=>self.close(),
            _=>{}
        }
        if let Some(c)=&mut self.challenge{
            let expires=c.expires;
            c.retry_at=now().saturating_add(c.pending.poll_interval_seconds as i64);
            let retry_at=c.retry_at.min(expires);
            self.clock=Some(cx.spawn(async move |weak,cx|{
                until(retry_at).await;
                let _=weak.update(cx,|_,cx|cx.notify());
                until(expires).await;
                let _=weak.update(cx,|s,cx|{
                    s.regents.account.close();
                    s.regents.account.note=Some("This code expired. Start a new link.");
                    cx.notify();
                });
            }));
        }else{self.link=None;}
        cx.notify();
    }
}

impl Drop for View{fn drop(&mut self){self.close();}}


impl Workspace{
    fn run_account(&mut self,op:Action,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let d=desk.read(cx);
        let state=&d.regents.account;
        let profile=d.prefs.effective();
        let cloud=profile==SecurityProfile::PrivateCloud;
        if state.active.is_some()||!op.allowed(state,cloud){return;}
        let start=matches!(op,Action::Start(_));
        let download=matches!(op,Action::Save(..));
        let check=matches!(op,Action::Check(_));
        let view=&mut self.regents.account;
        if let Action::Check(p)=&op && (view.link!=state.link||view.challenge.as_ref()
            .is_none_or(|c|!Arc::ptr_eq(&c.pending,p)||now()>=c.expires||now()<c.retry_at)){return;}
        let network=cloud&&!matches!(op,Action::Read);
        let label=op.label();
        let identity=|s:&Snapshot|(s.device_id.clone(),s.account.as_ref().map(|a|a.privy_user_id.clone()),s.session_expires_at_unix);
        let expected=state.snapshot.as_ref().map(identity);
        let root=d.host.root.clone();
        let current=state.manager.clone();
        let worker=crate::inference::runtime().spawn(async move{
            let manager=match current{
                Some(manager)=>manager,
                None=>Arc::new(Manager::new(&root,SecretStore::new(&root))?),
            };
            let result=if matches!(op,Action::Read){
                Ok(Reply::Note("Read on this device."))
            }else{
                let s=manager.status(profile)?;
                if Some(identity(&s))!=expected{
                    Ok(Reply::Note("The saved account changed. Review the new status first."))
                }else{op.run(&manager,profile).await}
            };
            let snapshot=manager.status(profile)?;
            Ok::<_,Error>((manager,snapshot,result))
        });
        let id=Uuid::new_v4();
        view.note=None;
        if start{view.link=Some(id);}
        if start||check{view.request=Some((id,worker.abort_handle()));}
        desk.update(cx,|d,cx|{
            let state=&mut d.regents.account;
            state.revision+=1;
            state.message=None;
            if start{state.link=Some(id);}
            state.active=Some(Busy{label,cloud:network,abort:worker.abort_handle()});
            cx.notify();
        });
        cx.spawn(async move |weak,cx|{
            let answer=worker.await;
            let mut signal=None;
            let _=desk.update(cx,|d,cx|{
                let still_online=d.prefs.effective()==SecurityProfile::PrivateCloud;
                let state=&mut d.regents.account;
                state.active=None;
                state.revision+=1;
                let (snapshot,result)=match answer{
                    Ok(Ok((manager,snapshot,result)))=>{
                        state.manager=Some(manager);
                        (Some(snapshot),result.map_err(|e|{
                            if matches!(e,Error::ChallengeExpired|Error::ChallengeRejected(_)){state.link=None;}
                            failure(&e)
                        }))
                    }
                    Ok(Err(e))=>(None,Err(failure(&e))),
                    Err(_) if download=>(None,Err("Stopped waiting. Check your selected folder in case the package finished saving.")),
                    Err(_)=>(None,Err("Stopped waiting. Read local status before trying again."))
                };
                if snapshot.is_none(){state.link=None;}
                state.install(snapshot,cx);
                let message=match result{
                    Err(note)=>Some(note),
                    Ok(_) if network&&!still_online=>Some("The connection changed. Check the saved status before trying again."),
                    Ok(Reply::Note(note))=>Some(note),
                    Ok(response@Reply::Link(..))=>{signal=Some(response);None}
                    Ok(Reply::Poll(p))=>{
                        let note=match &p{
                            Poll::Pending{..}=>None,
                            Poll::Approved{..}=>Some("Linked with Regents."),
                            Poll::Denied=>Some("This request was declined."),
                            Poll::Expired=>Some("This code expired. Start a new link."),
                            Poll::Consumed=>Some("This code was already used."),
                        };
                        signal=Some(Reply::Poll(p));note
                    }
                    Ok(Reply::Rows(page,rows))=>{
                        if state.connected().is_some(){state.pages.insert(page,(now(),rows));}
                        None
                    }
                    Ok(Reply::Saved(result))=>{state.saved=Some(result);Some("Package verified and saved.")}
                };
                state.message=message;
                cx.notify();
            });
            if start||check{
                let _=weak.update(cx,|s,cx|s.regents.account.advance(id,signal,cx));
            }
        }).detach();
    }

    fn choose_package(&mut self,package:Package,w:&mut Window,cx:&mut Context<Self>){
        let revision=self.desk.read(cx).regents.account.revision;
        let paths=cx.prompt_for_paths(PathPromptOptions{files:false,directories:true,multiple:false,prompt:Some("Save package here".into())});
        self.regents.account.picker=Some(cx.spawn_in(w,async move|weak,cx|{
            let choice=paths.await;
            let _=weak.update(cx,|s,cx|{
                s.regents.account.picker=None;
                cx.notify();
                if s.desk.read(cx).regents.account.revision!=revision{
                    s.notice("Account data changed. Check the order again.",cx);
                    return;
                }
                match choice{
                    Ok(Ok(Some(mut paths)))=>if let Some(dir)=paths.pop(){s.run_account(Action::Save(package,dir),cx);},
                    Ok(Ok(None))=>{},
                    _=>s.notice("Couldn’t open the folder chooser. Try again.",cx),
                }
            });
        }));
        cx.notify();
    }

    fn review_account(&mut self,action:Action,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        if !action.allowed(&d.regents.account,d.prefs.effective()==SecurityProfile::PrivateCloud)||d.regents.account.active.is_some()||self.regents.account.challenge.is_some(){return;}
        let review=Review{action,profile:d.prefs.effective(),revision:d.regents.account.revision};
        self.regents.account.note=None;
        self.regents.account.review=Some(review);
        self.scroll.set_offset(point(px(0.),px(0.)));
        cx.notify();
    }
}


impl Workspace{
    pub(super) fn regents_account(&self,mut page:Div,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let state=&d.regents.account;
        let view=&self.regents.account;
        let cloud=d.prefs.effective()==SecurityProfile::PrivateCloud;
        if let Some(review)=&view.review{return page.child(self.account_confirmation(review,cx));}
        let busy=state.active.is_some();
        if let Some(job)=&state.active{
            page=page.child(h_flex().flex_wrap().gap_2()
                .child(LiveRegion::new("account-busy",job.label).text_sm())
                .when(job.cloud,|v|{
                    let abort=job.abort.clone();
                    v.child(button("account-stop","Stop waiting").on_click(move|_,_,_|abort.abort()))
                }));
        }else if let Some(note)=view.note.or(state.message){
            page=page.child(LiveRegion::new("account-message",note).text_sm());
        }
        if let Some(c)=&view.challenge&&cloud&&now()<c.expires{
            return page.child(self.account_code(&c.pending.short_code,c.qr.clone(),c.expires,c.retry_at,cx));
        }
        let local=button("account-read",if state.snapshot.is_none(){"Read local status"}else{"Read again"}).disabled(busy)
            .on_click(cx.listener(|s,_,_,cx|s.run_account(Action::Read,cx)));
        let Some(snapshot)=&state.snapshot else{
            return page.child(panel(cx).p_4().gap_3()
                .child(section("This device"))
                .child(caption("Check this desk for a saved device link. This stays on your computer.",cx))
                .child(h_flex().child(local.primary())));
        };
        let pages=[Page::Summary,Page::Devices,Page::Inbox,Page::Orders];
        let selected=pages.into_iter().find(|p|Some(p.key())==self.route.detail.as_deref()).unwrap_or(Page::Summary);
        let mut controls=h_flex().flex_wrap().gap_2().child(local);
        if snapshot.session_expires_at_unix.is_some(){
            controls=controls.child(button("account-disconnect","Disconnect").disabled(busy)
                .on_click(cx.listener(|s,_,_,cx|s.review_account(Action::Disconnect,cx))));
        }
        if !cloud{
            page=page.child(panel(cx).p_4().gap_2()
                .child(section("Account requests paused"))
                .child(caption("Choose Allow cloud to contact Regents. Your local tools work without an account.",cx))
                .child(h_flex().child(self.link("account-settings","Settings",Area::Settings.home(),cx))));
        }
        let Some(account)=state.connected()else{
            let expired=snapshot.session_expires_at_unix.is_some();
            let text=match selected{
                Page::Orders=>"Link this device to read your Techtree orders.",
                Page::Devices=>"Link this device to see your Regents directory.",
                Page::Inbox=>"Link this device to read your Regents inbox.",
                _=>"Link this device by scanning a code or using your browser.",
            };
            let mut form=panel(cx).p_4().gap_3().child(section(if expired{"Session expired"}else{"No saved link"}))
                .child(caption(text,cx));
            if cloud{
                let label=label_text(&view.name,cx);
                let valid=(1..=80).contains(&label.chars().count());
                form=form.child(section("Device name"))
                    .child(Textarea::new(&view.name).accessibility_id("account-name").aria_label("Device name"))
                    .child(caption(if valid{"Visible to the account owner."}else{"Enter a device name up to 80 characters."},cx))
                    .when(valid,|v|v.children(name_advice(&label,cx)))
                    .child(h_flex().child(button("account-review","Review link").primary().disabled(!valid||busy)
                        .on_click(cx.listener(move|s,_,_,cx|s.review_account(Action::Start(label.clone()),cx)))));
            }
            return page.child(form).child(controls);
        };
        let mut who=vec![];
        if let Some(n)=account.display_name.as_ref().filter(|v|!v.trim().is_empty()){who.push(n.clone());}
        if let Some(h)=account.handle.as_ref().filter(|v|!v.trim().is_empty()){who.push(format!("@{}",h.trim_start_matches('@')));}
        let mut summary=panel(cx).p_4().gap_2().child(section("Linked on this device"));
        if !who.is_empty(){summary=summary.child(self.text_sections("linked-owner",&who.join("\n"),cx));}
        if let Some(end)=snapshot.session_expires_at_unix{
            summary=summary.child(caption(format!("Session expires {}",unix(end)),cx));
        }
        page=page.child(summary.child(controls));
        let mut tabs=h_flex().flex_wrap().gap_2();
        for p in pages{
            tabs=tabs.child(button(format!("account-{}",p.key()),p.label())
                .ghost().selected(p==selected).icon(if p==selected{Glyph::Check}else{Glyph::ChevronRight})
                .on_click(cx.listener(move|s,_,w,cx|{
                    // Tabs follow the same summary, which can fill several screens at large sizes.
                    let offset=s.scroll.offset();
                    s.go(p.route(),w,cx);
                    s.scroll.set_offset(offset);
                })));
        }
        page=page.child(tabs);
        let (label,description,empty)=match selected{
            Page::Summary=>("Refresh","Linked devices and read-only wallet addresses.","No devices or addresses were listed."),
            Page::Devices=>("Read directory","Your desktops, cloud workspaces and SIWA agents.","No entries were returned."),
            Page::Inbox=>("Read inbox","Review requests here. Make decisions on the original device.","Your inbox is empty."),
            Page::Orders=>("Read orders","Your Techtree orders and delivered packages.","No Techtree orders were returned."),
        };
        page=page.child(caption(description,cx))
            .child(h_flex().flex_wrap().gap_2()
                .child(button("account-fetch",label).primary().disabled(busy||!cloud)
                    .on_click(cx.listener(move|s,_,_,cx|s.run_account(Action::Fetch(selected),cx))))
                .child(caption("Direct to regents.sh",cx)));
        if selected==Page::Orders&&let Some(file)=&state.saved{
            page=page.child(panel(cx).p_4().gap_2().child(section("Saved package"))
                .child(self.text_sections("account-saved",&format!("{}\n{}\nSHA-256\n{}",file.saved_path,count(file.size_bytes,"byte","bytes"),file.sha256),cx)));
        }
        let Some((updated,rows))=state.pages.get(&selected)else{return page;};
        if selected!=Page::Summary{page=page.child(caption(format!("Read {}",unix(*updated)),cx));}
        if rows.is_empty(){return page.child(caption(empty,cx));}
        self.account_rows(page,selected,rows,cloud&&!busy,cx)
    }

    fn account_rows(&self,mut page:Div,selected:Page,rows:&[Row],online:bool,cx:&Context<Self>)->Div{
        let view=&self.regents.account;
        let filter=&view.lists[selected as usize];
        let query=filter.query(cx);
        let filtered=rows.iter().filter(|row|query.is_empty()||[&row.title,&row.note,&row.details].iter()
            .any(|s|s.to_lowercase().contains(&query))).collect::<Vec<_>>();
        let (tools,list)=filter.page(&filtered,self.narrow,cx);
        if rows.len()>5||!query.is_empty(){page=page.child(tools);}
        if list.is_empty(){return page;}
        let mut panel=panel(cx);
        for (i,row) in list.iter().enumerate(){
            if i>0{panel=panel.child(divider(cx));}
            let id=row.id;
            let open=view.expanded==Some(id);
            let toggle=cx.listener(move |s,_,_,cx|{
                s.regents.account.expanded=(!open).then_some(id);cx.notify();
            });
            if !open{
                panel=panel.child(entry_button(("account-row",i),&row.title,&brief(&row.note,96),Glyph::ChevronRight,self.narrow,cx)
                    .on_click(toggle));
            }else{
                let mut body=v_flex().w_full().min_w_0().p_4().gap_2()
                    .child(h_flex().w_full().min_w_0().items_start().gap_2()
                        .child(section(row.title.clone()).min_w_0().flex_1().whitespace_normal())
                        .child(tool(("account-row",i),Glyph::ChevronUp,"Close details").on_click(toggle)))
                    .child(caption(row.note.clone(),cx))
                    .child(self.text_sections(&format!("account-{id}"),&row.details,cx));
                if let Some(p)=&row.package{
                    let p=p.clone();
                    body=body.child(caption("Choose a folder. Cloak checks the package before saving. Nothing is opened.",cx))
                        .child(h_flex().child(button("account-download","Download…").primary().disabled(!online||view.picker.is_some())
                            .on_click(cx.listener(move|s,_,w,cx|s.choose_package(p.clone(),w,cx)))));
                }
                panel=panel.child(body);
            }
        }
        page.child(panel)
    }
}


impl Workspace{
    fn account_confirmation(&self,r:&Review,cx:&Context<Self>)->Div{
        let connect=matches!(r.action,Action::Start(_));
        let label=if connect{"Start link"}else{"Disconnect"};
        let mut detail=match &r.action{
            Action::Start(name)=>format!("Device name\n{name}\n\nCloak sends this name, platform, app version and public device keys directly to regents.sh. After your approval, Cloak can read your account identity, pair devices and read linked wallet addresses. It can’t use them to sign.\n\nA new link replaces any code open in another window."),
            _ if r.profile==SecurityProfile::PrivateCloud=>"Remove the saved link here and ask regents.sh to revoke this device’s session. Local notes and chat history stay on this device.".into(),
            _=>"Remove the saved link here only. You’ll need to revoke this device separately on Regents. Local notes and chat history stay on this device.".into(),
        };
        if !connect&&let Some(a)=self.desk.read(cx).regents.account.connected(){
            let name=a.display_name.as_deref().or(a.handle.as_deref()).unwrap_or("Linked account");
            detail=format!("{name}\n\n{detail}");
        }
        panel(cx).p_4().gap_3().child(section(format!("{label}?")))
            .children(match &r.action{Action::Start(name)=>name_advice(name,cx),_=>None})
            .child(self.text_sections("account-confirmation",&detail,cx))
            .child(h_flex().flex_wrap().gap_2()
                .child(button("account-cancel","Cancel").on_click(cx.listener(|s,_,_,cx|{
                    s.regents.account.review=None;cx.notify();
                })))
                .child(button("account-confirm",label).when_else(connect,|b|b.primary(),|b|b.danger())
                    .on_click(cx.listener(|s,_,_,cx|{
                        let Some(review)=s.regents.account.review.take()else{return;};
                        let d=s.desk.read(cx);
                        if review.revision==d.regents.account.revision&&review.profile==d.prefs.effective(){
                            s.run_account(review.action,cx);
                        }
                        cx.notify();
                    }))))
    }

    fn account_code(&self,code:&str,matrix:Option<Arc<qrcode::QrCode>>,expires:i64,retry:i64,cx:&Context<Self>)->Div{
        let busy=self.desk.read(cx).regents.account.active.is_some();
        let mut content=panel(cx).p_4().gap_3().child(section("Approve on Regents"));
        if let Some(qr)=matrix{
            content=content.child(super::qr(qr,self.narrow))
                .child(caption("Scan on your phone or open the link in your browser. Keep this code private.",cx));
        }else{content=content.child(caption("Use your browser to approve this link on Regents.",cx));}
        content.child(self.text_sections("account-short-code",code,cx))
            .child(caption(format!("Match the code before approving. Expires {}.",unix(expires)),cx))
            .child(h_flex().flex_wrap().gap_2()
                .child(button("account-browser",if self.narrow{"Browser"}else{"Open regents.sh"}).icon(Glyph::ArrowUpRight).disabled(busy)
                    .on_click(cx.listener(|s,_,_,cx|{
                        let view=&s.regents.account;
                        let d=s.desk.read(cx);
                        if d.prefs.effective()==SecurityProfile::PrivateCloud&&view.link==d.regents.account.link
                            &&let Some(c)=&view.challenge&&now()<c.expires{
                            cx.open_url(&c.pending.qr_url);
                        }
                    })))
                .child(button("account-check","Check approval").primary().disabled(busy||now()<retry)
                    .on_click(cx.listener(|s,_,_,cx|{
                        if let Some(c)=&s.regents.account.challenge{s.run_account(Action::Check(c.pending.clone()),cx);}
                    })))
                .child(button("account-dismiss","Cancel").on_click(cx.listener(|s,_,_,cx|{
                    s.regents.account.close();
                    s.regents.account.note=Some("The code closed on this device. An unused link expires automatically.");
                    cx.notify();
                }))))
    }
}

