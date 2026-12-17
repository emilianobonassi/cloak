use crate::{wiring::{Setup,Target},Desk,gateway::Gateway,settings::Settings,inference::runtime,ui::Context};
use cloak_core::{CloakConfig,ConnectedAppPolicy,ConnectedAppRecord as Client,DoorRoute,
    SecurityProfile,generate_app_api_key,spend_guard::SpendLedger,storage};
use cloak_door::{DoorFailure,DoorServer,DoorState};
use serde::{Serialize,Deserialize};
use smol::channel::WeakSender;
use std::path::{PathBuf,Path};
use uuid::Uuid;
use zeroize::Zeroizing;

pub enum Server{Off,Starting{resume:bool},On(DoorServer),Stopping}

#[derive(Default,Serialize,Deserialize)]
#[serde(default)]
struct Saved{
    port:u16,
    apps:Vec<Client>,
    links:std::collections::BTreeMap<Uuid,Target>,
}
pub struct Apps{
    pub pin:Option<String>,
    pub door:DoorState,
    pub setup:Setup,
    pub leases:crate::leases::Leases,
    pub server:Server,
    pub access:crate::permissions::Access,
    pub error:Option<String>,
    pub active:Vec<(Uuid,WeakSender<()>)>,
    pub root:PathBuf,
    port:u16,
    damaged:bool,
}

impl Apps{
    pub fn open(root:&Path,cx:&mut Context<Desk>)->Self{
        let gateway=Gateway::new(root.into(),cx);
        let mut config=CloakConfig{door_paused:true,default_route:DoorRoute::Local,smart_auto_failover:false,..Default::default()};
        config.firewall_snapshot.security_profile=SecurityProfile::LocalOnly;
        config.door_model.clear();
        let door=DoorState::new(config,SpendLedger::open(None,100),gateway.clone());
        door.set_context_backend(gateway);
        let mut changes=door.watch_activity();
        cx.spawn(async move|weak,cx|{
            while changes.changed().await.is_ok(){
                if weak.update(cx,|d,cx|{if !d.apps.leases.list.is_empty(){d.apps.sync_leases(cx);}cx.notify();}).is_err(){break;}
            }
        }).detach();
        let stored=storage::read_bounded_regular_file_if_present(&root.join("apps.json"),8<<20,"connected apps")
            .and_then(|s|s.map(|b|serde_json::from_slice::<Saved>(&b).map_err(std::io::Error::other)).transpose());
        let damaged=stored.is_err();
        let saved=stored.ok().flatten().unwrap_or_default();
        for app in saved.apps{door.insert_app_record(app);}
        let mut service=Self{door,pin:None,leases:Default::default(),setup:Setup::open(saved.links),server:Server::Off,port:saved.port,root:root.to_owned(),access:crate::permissions::Access::open(root),
             active:vec![],damaged,error:damaged.then(||"Can’t open the saved app list. It’s preserved on disk.".into())};
        service.sync_leases(cx);
        service
    }
    pub fn running(&self)->bool{matches!(self.server,Server::On(_))}
    pub fn port(&self)->u16{self.port}
    pub fn url(&self)->Option<String>{(self.port!=0).then(||format!("http://127.0.0.1:{}",self.port))}
    pub fn admit(&self,id:Uuid)->Result<ConnectedAppPolicy,DoorFailure>{
        if !self.running()||self.door.config().door_paused{return Err(DoorFailure::connected_apps_paused());}
        let app=self.door.list_apps().into_iter().find(|a|a.id==id).ok_or_else(DoorFailure::unauthorized)?;
        if app.policy.is_paused{return Err(DoorFailure::app_paused(&app.name));}
        Ok(app.policy)
    }
    fn cancel(&mut self,id:Option<Uuid>){
        self.access.waiting.retain(|p|id.is_some_and(|id|id!=p.client));
        self.active.retain(|(client,token)|{
            let Some(job)=token.upgrade()else{return false;};
            if id.is_none_or(|i|i==*client){job.close();false}else{true}
        });
    }
    pub fn apply_settings(&mut self,prefs:&Settings){
        let paused=prefs.pause_apps||!self.running();
        if paused{self.cancel(None);}
        if prefs.effective()!=SecurityProfile::PrivateCloud{
            let clients=self.door.list_apps();
            self.access.waiting.retain(|request|clients.iter().any(|c|c.id==request.client));
        }
        self.door.update_config(|c|{
            c.door_paused=paused;
            c.offline_session_enforced=prefs.offline;
            c.firewall_snapshot.security_profile=prefs.effective();
            c.default_model=self.pin.clone().unwrap_or_else(||prefs.default_model.clone());
        });
    }
    pub(crate) fn save(&mut self,apps:Vec<Client>)->bool{
        if self.damaged{return false;}
        let bytes=serde_json::to_vec(&Saved{apps,links:self.setup.links.clone(),port:self.port}).map_err(std::io::Error::other);
        self.error=bytes.and_then(|b|storage::write_owner_only_atomically(&self.root.join("apps.json"),&b)).err()
            .map(|_|"Couldn’t save this change. Check available storage and file access.".into());
        self.error.is_none()
    }
    pub fn add(&mut self,name:&str)->Option<(Uuid,Zeroizing<String>)>{
        let key=Zeroizing::new(generate_app_api_key());
        let mut record=Client::new(name.trim(),&key);
        record.policy.local_only=true;
        let mut rows=self.door.app_records();
        rows.push(record.clone());
        if !self.save(rows){return None;}
        let id=record.id;
        self.door.insert_app_record(record);
        Some((id,key))
    }
    pub fn edit(&mut self,id:Uuid,change:impl FnOnce(&mut ConnectedAppPolicy)){
        let mut rows=self.door.app_records();
        let Some(app)=rows.iter_mut().find(|a|a.id==id)else{return;};
        change(&mut app.policy);
        let policy=app.policy.clone();
        if self.save(rows){
            self.door.set_app_policy(id,policy);
            self.door.forget_app_context(id);
            self.cancel(Some(id));
        }
    }
    pub fn remove(&mut self,id:Uuid)->bool{
        let rows=self.door.app_records().into_iter().filter(|a|a.id!=id).collect();
        if self.save(rows){
            self.door.remove_app(id);
            self.cancel(Some(id));
            self.access.remove(id);
            return true;
        }
        false
    }
    pub fn sync_projects(&mut self,projects:&[cloak_core::ProjectProfile]){
        let old=self.door.config().project_profiles;
        if old.len()==projects.len()&&old.iter().zip(projects).all(|(a,b)|a.id==b.id&&a.private_terms==b.private_terms){return;}
        self.door.update_config(|c|c.project_profiles=projects.iter().cloned().map(|mut p|{
            p.local_notes.clear();p.approved_folders.clear();p.door_model_override.clear();p
        }).collect());
        for app in self.door.list_apps(){
            if let Some(id)=app.policy.project_id{
                let terms=|p:&cloak_core::ProjectProfile|p.id==id;
                if old.iter().find(|p|terms(p)).map(|p|&p.private_terms)!=projects.iter().find(|p|terms(p)).map(|p|&p.private_terms){
                    self.reset_context(app.id);
                }
            }
        }
    }
    pub fn reset_context(&mut self,id:Uuid){
        self.cancel(Some(id));
        self.door.forget_app_context(id);
    }
    pub fn shutdown(&mut self){
        self.door.update_config(|c|c.door_paused=true);
        self.cancel(None);
        for app in self.door.list_apps(){self.door.forget_app_context(app.id);}
        if self.port!=0{self.save(self.door.app_records());}
    }
}

impl Desk{
    pub fn toggle_server(&mut self,cx:&mut Context<Self>){
        let apps=&mut self.apps;
        if apps.damaged{return;}
        match apps.server{
            Server::Off=>{
                apps.error=None;
                apps.server=Server::Starting{resume:self.prefs.pause_apps};
                let port=apps.port;
                let door=apps.door.clone();
                let started=runtime().spawn(DoorServer::bind(door,port));
                cx.spawn(async move|weak,cx|{
                    let result=started.await;
                    let _=weak.update(cx,|d,cx|{
                        let a=&mut d.apps;
                        let resume=matches!(a.server,Server::Starting{resume:true});
                        a.server=Server::Off;
                        if let Ok(Ok(server))=result{
                            a.port=server.port();
                            if a.save(a.door.app_records()){
                                a.server=Server::On(server);
                                if resume&&d.prefs.pause_apps{d.prefs.pause_apps=false;d.prefs.changed_connections();d.prefs.persist(&d.host.root,&mut d.warning);}
                                a.apply_settings(&d.prefs);
                            }
                        }else{
                            a.error=Some(if port==0{"Couldn’t start the local API.".into()}else{format!("Local port {port} is busy. Close the other listener and try again.")});
                        }
                        cx.notify();
                    });
                }).detach();
            }
            Server::On(_)=>{
                apps.shutdown();
                if let Server::On(server)=std::mem::replace(&mut apps.server,Server::Stopping){
                    let ended=runtime().spawn(server.shutdown());
                    cx.spawn(async move|weak,cx|{
                        let _=ended.await;
                        let _=weak.update(cx,|d,cx|{d.apps.server=Server::Off;cx.notify();});
                    }).detach();
                }
            }
            Server::Starting{..}|Server::Stopping=>return,
        }
        cx.notify();
    }
}
