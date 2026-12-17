use crate::{Desk,ui::*};
use std::{path::Path,sync::Arc,time::Duration};
use cloak_core::secrets_broker::{self as service,SecretsBroker, SecretsBrokerPolicy as Policy, SecretsBrokerAuditEntry,SecretsBrokerApprovalSnapshot,SecretsBrokerKnownHost,KeySetting};
use base64::{Engine as _,engine::general_purpose::STANDARD};

pub struct Broker{
    pub service:Arc<SecretsBroker>,
    pub policy:Policy,
    pub hosts:Vec<SecretsBrokerKnownHost>,
    pub history:Vec<SecretsBrokerAuditEntry>,
    pub active:Vec<SecretsBrokerApprovalSnapshot>,
    pub error:Option<String>,
}
#[derive(Clone,Copy,PartialEq)]
pub enum Kind{Vault,Key,Signing,Host}

#[cfg(target_os="macos")]
pub(crate) fn approve(reason:&str,timeout:usize)->(bool,String){
    use tokio::{process::Command,io::AsyncWriteExt};
    use std::process::Stdio;
    let request=async{
        let mut child=Command::new(crate::bin("cloak-platform")?).arg("owner")
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn()?;
        if let Some(mut pipe)=child.stdin.take(){pipe.write_all(reason.as_bytes()).await?;}
        Ok::<_,anyhow::Error>(child.wait().await?.success())
    };
    crate::inference::runtime().block_on(async{
        match tokio::time::timeout(Duration::from_secs(timeout as u64),request).await{
            Ok(Ok(true))=>(true,"approved".into()),
            Err(_)=>(false,"timed out".into()),
            _=>(false,"declined".into()),
        }
    })
}

#[cfg(not(target_os="macos"))]
pub(crate) fn approve(_reason:&str,_timeout:usize)->(bool,String){(false,"Device approval isn’t available.".into())}

impl Broker{
    pub fn new(root:&Path,cx:&mut Context<Desk>)->Self{
        let (notify,events)=smol::channel::bounded(1);
        let changed=Arc::new(move||{let _=notify.try_send(());});
        let mut service=SecretsBroker::new(root,Arc::new(approve),Some(changed));
        service.base_dir=root.join("broker");
        if let Some(user)=directories::BaseDirs::new(){service.upstream_agent_path=SecretsBroker::default_upstream_agent_path(user.home_dir());}
        let mut this=Self{service:Arc::new(service),policy:Policy::fail_closed_default(),hosts:vec![],history:vec![],active:vec![],error:None};
        this.reload();
        cx.spawn(async move|weak,cx|{
            while events.recv().await.is_ok(){
                let mut live=weak.update(cx,|d,cx|{d.broker.reload();cx.notify();!d.broker.active.is_empty()}).unwrap_or(false);
                while live && events.is_empty(){
                    smol::Timer::after(Duration::from_secs(1)).await;
                    live=weak.update(cx,|d,cx|{
                        d.broker.active=d.broker.service.active_timed_approvals();
                        cx.notify();!d.broker.active.is_empty()
                    }).unwrap_or(false);
                }
            }
        }).detach();
        this
    }
    pub fn reload(&mut self){
        let svc=&self.service;
        self.policy=if svc.policy_path().exists(){svc.load_policy()}else{
            Policy{host_label:"Cloak".into(),ssh_approval_max_minutes:0,..Policy::fail_closed_default()}
        };
        self.hosts=svc.list_known_hosts();
        self.history=svc.recent_audit_entries(250);
        self.active=svc.active_timed_approvals();
    }
    pub fn update(&mut self,edit:impl FnOnce(&mut Policy)){
        let mut next=self.policy.clone();
        edit(&mut next);
        self.error=self.service.save_policy(&next).err().map(|_|"Couldn’t save this policy.".into());
        self.reload();
    }
    pub fn start(&mut self){
        self.error=None;
        if !self.service.policy_path().exists(){self.update(|_|{});}
        if self.error.is_some(){return;}
        self.error=self.service.start("Cloak").err().map(|_|"Couldn’t start here. Check the workspace location and access.".into());
    }
    pub fn stop(&mut self){
        if self.service.is_running(){self.service.stop();}
    }
    pub fn remove(&mut self,kind:Kind,name:&str){
        match kind{
            Kind::Vault=>self.update(|p|p.allowed_vaults.retain(|s|s!=name)),
            Kind::Key|Kind::Signing=>self.update(|p|{p.ssh_keys.retain(|s|s!=name);p.key_settings.remove(name);}),
            Kind::Host=>{
                self.error=self.service.remove_known_host(name).err().map(|_|"Couldn’t remove this host.".into());
                self.service.revoke_all_approvals();
                self.reload();
            }
        }
    }
    pub fn add(&mut self,kind:Kind,name:String,public:String){
        match kind{
            Kind::Vault=>self.update(|p|p.allowed_vaults.push(name)),
            Kind::Key|Kind::Signing=>self.update(|p|{
                p.key_settings.insert(name.clone(),KeySetting{cache_seconds:None,git_signing_only:kind==Kind::Signing});
                p.ssh_keys.push(name);
            }),
            Kind::Host=>{
                self.error=self.service.add_known_host_line(&name,&format!("{name} {public}"),false).err().map(|_|"Couldn’t save the public host key.".into());
                self.service.revoke_all_approvals();
                self.reload();
            }
        }
    }
    pub fn contains(&self,kind:Kind,name:&str)->bool{
        match kind{
            Kind::Vault=>self.policy.allowed_vaults.iter().any(|s|s==name),
            Kind::Key|Kind::Signing=>self.policy.ssh_keys.iter().any(|s|s==name),
            Kind::Host=>self.hosts.iter().any(|h|h.all_names.iter().any(|a|a.eq_ignore_ascii_case(name))),
        }
    }
}
impl Drop for Broker{fn drop(&mut self){self.stop();}}

/// Display the public ED25519 fingerprint before the owner saves a host.
pub fn public_host(text:&str)->Option<(String,String)>{
    let mut fields=text.split_whitespace();
    if fields.next()? != "ssh-ed25519"{return None;}
    let encoded=fields.next()?;
    let data=STANDARD.decode(encoded).ok()?;
    let (kind,offset)=service::get_ssh_string(&data,0)?;
    let (key,end)=service::get_ssh_string(&data,offset)?;
    (kind==b"ssh-ed25519"&&key.len()==32&&end==data.len()).then(||(format!("ssh-ed25519 {encoded}"),service::fingerprint(&data)))
}
