use crate::{apps::Apps,files::{Collection,Location,Origin,Citation},gateway::Gateway,inbox,chat::Source};
use chrono::Utc;
use cloak_core::{
    AiProfileCategory as Category,AiProfileEntry,AiProfileEntryStatus,ContextPermissionScope as Scope,
    PermissionAuditEntry,PermissionCenter,PermissionCheckOutcome as Check,PermissionDuration as Duration,
    PermissionGrant,PrivateInboxSource,ProjectProfile,SecurityProfile,
};
use cloak_door::{BoxFuture,ContextBackend,ContextDraftRequest,ContextDraftResult,ContextMemorySnapshot,ContextPermissionDecision as Decision,ContextSearchHit,DoorFailure};
use smol::channel::{self,Sender};
use std::path::{Path,PathBuf};
use uuid::Uuid;

pub struct Request{
    pub id:Uuid,pub client:Uuid,pub name:String,pub scope:Scope,pub detail:String,
    pub answer:Sender<Decision>,
}
impl Drop for Request{
    fn drop(&mut self){self.answer.close();}
}
pub struct Access{
    pub center:PermissionCenter,
    pub waiting:Vec<Request>,
    pub grants:Vec<PermissionGrant>,
    pub log:Vec<PermissionAuditEntry>,
}

impl Access{
    pub fn open(root:&Path)->Self{
        let mut access=Self{center:PermissionCenter::open(root),waiting:vec![],grants:vec![],log:vec![]};
        access.refresh();
        access
    }
    pub fn refresh(&mut self){
        self.grants=self.center.list_active_grants(Utc::now());
        self.log=self.center.list_audit();
        self.waiting.retain(|p|!p.answer.is_closed());
    }
    pub fn revoke(&mut self,id:Uuid){self.center.revoke(id);self.refresh();}
    pub fn remove(&mut self,client:Uuid){
        self.waiting.retain(|p|p.client!=client);
        for grant in self.grants.iter().filter(|g|g.app_id==client){self.center.revoke(grant.id);}
        self.refresh();
    }
    pub fn answer(&mut self,id:Uuid,choice:Option<Duration>,categories:Vec<Category>){
        if let Some(index)=self.waiting.iter().position(|p|p.id==id){
            let request=self.waiting.remove(index);
            let _=request.answer.try_send(Decision{allowed:choice.is_some(),duration:choice,allowed_profile_categories:categories});
        }
    }
}

impl Apps{
    fn available(&self,client:Uuid)->bool{
        if !self.running()||self.door.config().door_paused{return false;}
        if let Some(local)=self.door.list_apps().into_iter().find(|a|a.id==client){return !local.policy.is_paused;}
        let c=self.door.config();
        let remote=cloak_core::remote_mcp_status(&self.root,c.effective_security_profile(),c.offline_session_enforced);
        remote.allowed_by_profile&&remote.active_leases.iter().any(|l|l.id==client.to_string())
    }
}

fn deny()->Decision{Decision{allowed:false,duration:None,allowed_profile_categories:vec![]}}

impl ContextBackend for Gateway{
    fn taskmarket_data_dir(&self)->PathBuf{self.root.clone()}
    fn taskmarket_runtime_context(&self)->Option<(SecurityProfile,Option<u16>,Option<String>)>{
        self.request(|d,_|(d.prefs.effective(),None,None)).recv_blocking().ok()
    }
    fn on_agent_home_proposal(&self){
        let _=self.request(|d,cx|d.reload_home(cx)).recv_blocking();
    }
    fn offline_session_enforced(&self)->bool{
        self.request(|d,_|d.prefs.effective()!=SecurityProfile::PrivateCloud).recv_blocking().unwrap_or(true)
    }
    fn check_permission(&self,client:Uuid,name:&str,scope:Scope)->Check{
        let name=name.to_owned();
        self.request(move|d,cx|{
            if !d.apps.available(client){return Check::HardBlocked{reason:"This app has disconnected.".into()};}
            let access=&mut d.apps.access;
            let result=access.center.check_and_consume(client,&name,scope,Utc::now());
            access.refresh();
            cx.notify();
            result
        }).recv_blocking().unwrap_or(Check::HardBlocked{reason:"Cloak is closed.".into()})
    }
    fn prompt_user<'a>(&'a self,client:Uuid,name:&'a str,scope:Scope,detail:&'a str)->BoxFuture<'a,Decision>{
        Box::pin(async move{
            let (answer,received)=channel::bounded(1);
            let id=Uuid::new_v4();
            let item=Request{id,client,name:name.to_owned(),scope,detail:detail.to_owned(),answer};
            let _=self.request(move|d,cx|{
                if d.apps.available(client){
                    let closed=item.answer.clone();
                    d.apps.access.waiting.push(item);
                    cx.notify();
                    cx.spawn(async move|weak,cx|{
                        closed.closed().await;
                        let _=weak.update(cx,|d,cx|{d.apps.access.waiting.retain(|p|p.id!=id);cx.notify();});
                    }).detach();
                }
            }).recv().await;
            let result=tokio::time::timeout(std::time::Duration::from_secs(90),received.recv()).await;
            result.ok().and_then(Result::ok).unwrap_or_else(deny)
        })
    }
    fn record_grant_and_consume(&self,client:Uuid,name:&str,scope:Scope,decision:&Decision)->Result<Vec<Category>,String>{
        let name=name.to_owned();
        let duration=decision.duration.unwrap_or(Duration::Once);
        let cats=decision.allowed_profile_categories.clone();
        self.request(move|d,cx|{
            if !d.apps.available(client){return Err("The connection changed.".to_owned());}
            let access=&mut d.apps.access;
            access.center.grant(client,name.clone(),scope,duration,cats,Utc::now())?;
            let result=access.center.check_and_consume(client,&name,scope,Utc::now());
            access.refresh();
            cx.notify();
            match result{
                Check::Allowed{grant}=>Ok(grant.allowed_profile_categories),
                _=>Err("The permission could not be applied.".into())
            }
        }).recv_blocking().map_err(|_|"Cloak is closed.".to_owned())?
    }
    fn record_denial(&self,client:Uuid,name:&str,scope:Scope,detail:&str){
        let (name,detail)=(name.to_owned(),detail.to_owned());
        let _=self.request(move|d,cx|{
            d.apps.access.center.record_audit(client,&name,scope,"denied",&detail);
            d.apps.access.refresh();
            cx.notify();
        }).recv_blocking();
    }
    fn read_profile(&self,categories:Option<&[Category]>)->Vec<AiProfileEntry>{
        let categories=categories.map(<[_]>::to_vec);
        self.request(move|d,_|{
            d.profile.items.iter().filter(|i|d.profile.active(i)&&i.scope.is_none()&&i.guide.is_none()
                &&categories.as_ref().is_none_or(|c|c.contains(&i.category)))
                .filter_map(|i|Some(AiProfileEntry{id:Uuid::parse_str(&i.id).ok()?,category:i.category,text:i.text.clone(),
                    status:AiProfileEntryStatus::Approved,source:"Cloak".into(),created_at:i.updated,updated_at:i.updated})).collect()
        }).recv_blocking().unwrap_or_default()
    }
    fn read_memory(&self)->ContextMemorySnapshot{
        self.request(|d,_|ContextMemorySnapshot{user_md:d.files.data.memory.about.clone(),memory_md:d.files.data.memory.notes.clone()})
            .recv_blocking().unwrap_or(ContextMemorySnapshot{user_md:String::new(),memory_md:String::new()})
    }
    fn read_projects(&self)->Vec<ProjectProfile>{
        self.request(|d,_|d.files.data.projects.clone()).recv_blocking().unwrap_or_default()
    }
    fn search_library(&self,query:&str,limit:usize)->Vec<ContextSearchHit>{
        let text=query.to_owned();
        let Ok((search,folders))=self.request(move|d,_|(d.files.query(None,None,text,0,limit,false),d.files.data.folders.clone())).recv_blocking()else{return vec![];};
        let hits=search().unwrap_or_default().into_iter().filter_map(|(key,h)|{
            let folder=folders.iter().find(|f|f.generation==key)?;
            let source=Source{origin:Some(Origin{id:key.clone(),location:Some(Location::Passage(h.relative_path.clone(),h.citation))}),
                from_project:None,name:h.relative_path.clone(),text:h.snippet.clone()};
            Citation::for_hit(folder,&source)?.check().ok()?;
            Some((key,ContextSearchHit{title:h.title.unwrap_or_else(||h.relative_path.clone()),path:h.relative_path,snippet:h.snippet}))
        }).collect::<Vec<_>>();
        self.request(move|d,_|hits.into_iter().filter_map(|(k,v)|d.files.data.folder(&k).map(|_|v)).collect()).recv_blocking().unwrap_or_default()
    }
    fn write_draft(&self,client:Uuid,name:&str,request:&ContextDraftRequest,_folder:Option<&str>)->Result<ContextDraftResult,DoorFailure>{
        if request.folder_path.is_some()||request.destination.as_deref().is_some_and(|v|v!="inbox"&&v!="private_inbox"){
            return Err(DoorFailure::invalid("Use the Private Inbox for drafts."));
        }
        let item=inbox::draft(PrivateInboxSource::Note,request.title.trim().into(),request.content.trim().into(),Some(name.to_owned()));
        let id=item.id;
        let title=item.title.clone();
        let ack=self.request(move|d,cx|{
            if !d.apps.available(client)||!d.files.state.available(){return None;}
            d.change_files(cx,|data|data.inbox.insert(0,item));
            Some(d.archive.run(move|db|db.read::<Collection>("local","folders").is_ok_and(|c|c.inbox.iter().any(|v|v.id==id))))
        }).recv_blocking().ok().flatten();
        if !ack.is_some_and(|r|r.recv_blocking().unwrap_or(false)){return Err(DoorFailure::invalid("Couldn’t confirm the draft was saved. Check the Private Inbox."));}
        Ok(ContextDraftResult{destination:"inbox".into(),title,path:None,inbox_item_id:Some(id)})
    }
}
