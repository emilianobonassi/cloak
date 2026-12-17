use crate::{Desk,Workspace,settings::Settings,cloud::{self,Route},remote_models::helper,inference::runtime,ui::*};
use cloak_core::{tor::{TorState,TorManager},provider_registry::TorSupportPolicy,security_profile::SecurityProfile};
use cloak_door::NearRoute;
use std::{path::Path,sync::Arc,time::Duration};

pub struct Tor{
    manager:Arc<TorManager>,
    cancel:Option<smol::channel::Sender<()>>,
    error:Option<String>,
}

impl Tor{
    pub fn new(root:&Path)->Self{
        Self{manager:Arc::new(TorManager::new(root).with_binary_override(helper("tor/tor").ok())),cancel:None,error:None}
    }
    pub fn ready(&self)->bool{self.cancel.is_some()&&!self.stopping()&&self.manager.socks_addr().is_some()}
    pub fn proxy(&self)->Option<String>{
        if !self.ready(){return None;}
        self.manager.socks_addr().map(|addr|format!("socks5h://{addr}"))
    }
    pub fn activity(&self)->&'static str{
        if self.stopping(){"Stopping"}else if self.cancel.is_none(){"Off"}else if self.ready(){"Connected"}else{"Connecting"}
    }
    fn stopping(&self)->bool{
        self.cancel.as_ref().is_some_and(|c|c.is_closed())
    }
    pub fn stop(&self){
        if let Some(cancel)=&self.cancel{cancel.close();}
    }
}

impl Settings{
    pub fn require_tor(&self,r:Route)->bool{
        match cloud::provider(r).tor_support{
            TorSupportPolicy::Required=>true,
            TorSupportPolicy::BlockedByProvider|TorSupportPolicy::NotApplicable=>false,
            _=>self.cloud.tor.contains(&r)||self.effective().enforces_tor_and_cover(),
        }
    }
}

impl Desk{
    pub fn connection(&self,r:Route)->Option<NearRoute>{
        if !self.prefs.effective().allows_route(r){return None;}
        if !self.prefs.require_tor(r){return Some(NearRoute::Direct);}
        let tor=&self.cloud.tor;
        if tor.cancel.is_none()||tor.stopping(){return None;}
        tor.manager.socks_addr().map(NearRoute::Tor)
    }

    fn close_tor_routes(&mut self,cx:&mut Context<Self>){
        for r in cloud::routes(){
            if self.prefs.require_tor(r){
                self.stop_cloud(r,cx);
                self.cloud.discovery.cancel(r);
                self.cloud.proofs.clear(r);
            }
        }
    }

    fn toggle_tor(&mut self,cx:&mut Context<Self>){
        let tor=&mut self.cloud.tor;
        if tor.cancel.is_some(){
            tor.stop();
            self.close_tor_routes(cx);
            cx.notify();
            return;
        }
        if self.prefs.effective()==SecurityProfile::LocalOnly{return;}
        let (signal,cancel)=smol::channel::bounded(1);
        tor.cancel=Some(signal);
        tor.error=None;
        let manager=tor.manager.clone();
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let worker=manager.clone();
            let stopped=cancel.clone();
            let job=runtime().spawn_blocking(move||{
                let binary=helper("tor/tor")?;
                Ok::<_,anyhow::Error>(worker.start_cancellable(|path|{
                    if path==binary{Ok(())}else{Err((cloak_core::control::Reason::PartMissing,"Tor is missing from this installation.".into()))}
                },||stopped.is_closed())?)
            });
            let mut percent=0;
            while !job.is_finished(){
                smol::Timer::after(Duration::from_millis(200)).await;
                let value=manager.status().bootstrap_percent;
                if value!=percent{
                    percent=value;
                    let _=weak.update(cx,|_,cx|cx.notify());
                }
            }
            let connected=job.await.map_err(anyhow::Error::from).and_then(|v|v);
            let error=match connected{
                Ok(status) if status.state==TorState::Bootstrapped=>{
                    let _=weak.update(cx,|_,cx|cx.notify());
                    let watcher=manager.clone();
                    tokio::select!{
                        biased;
                        _=cancel.recv()=>{smol::unblock(move||manager.stop()).await;}
                        _=smol::unblock(move||watcher.wait_for_exit())=>{}
                    }
                    "Tor disconnected. Requests using it have stopped.".to_owned()
                }
                Ok(status)=>status.summary,
                Err(error)=>error.to_string(),
            };
            let _=weak.update(cx,|d,cx|{
                let tor=&mut d.cloud.tor;
                tor.error=(!cancel.is_closed()).then_some(error);
                tor.cancel=None;
                d.close_tor_routes(cx);
                cx.notify();
            });
        }).detach();
    }
}

impl Workspace{
    pub fn tor_panel(&self,cx:&Context<Self>)->Div{
        let tor=&self.desk.read(cx).cloud.tor;
        let status=tor.manager.status();
        let stopping=tor.stopping();
        let (title,note,action)=if stopping{
            ("Stopping Tor".into(),"Requests that require Tor are paused.","Stopping…")
        }else if tor.cancel.is_none(){
            ("Tor is off".into(),tor.error.as_deref().unwrap_or("Providers set to require Tor stay paused. Other connections use their own settings."),"Start Tor")
        }else if status.state==TorState::Bootstrapped{
            ("Connected to Tor".into(),"Only routes set to use Tor go through it. A provider can still identify your account.","Stop Tor")
        }else{
            (format!("Connecting to Tor · {}%",status.bootstrap_percent),"Requests that require Tor are paused.","Cancel")
        };
        panel(cx).child(row(title,note,button("tor-connect",action).disabled(stopping)
            .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.toggle_tor(cx)))),self.narrow,cx))
    }
}
