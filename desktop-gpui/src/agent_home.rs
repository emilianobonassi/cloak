use crate::{Desk,ui::*};
use chrono::Utc;
use cloak_core::agent_home::{AgentHomeError as Error,ProjectContextPackStore as Store,ProjectContextPack as Pack,
    PolicyEpochStore,PolicyDimensions,PolicySnapshot,Proposal,ProposalStatus,Principal,PrincipalKind,
    ExecutionReceiptRecord,VerifiedHandoffReadResult,StagedHandoffPreview};
use std::path::{Path,PathBuf};
use uuid::Uuid;

#[derive(Default)]
pub struct Home{
    pub packs:Vec<Pack>,
    pub proposals:Vec<Proposal>,
    pub policy:Option<PolicySnapshot>,
    pub revision:u64,
    pub saving:bool,
    pub loading:bool,
    pub error:Option<String>,
    expiry:Option<Task<()>>,
}

pub enum Operation{
    Update(Pack),
    Propose(Uuid,String,String,String),
    Renew(Uuid),
    Approve(Proposal),
    Decline(Proposal),
}
pub enum Document{
    Preview(StagedHandoffPreview),
    Saved(VerifiedHandoffReadResult),
}

type Result<T>=std::result::Result<T,Error>;

pub fn describe(e:Error)->String{
    match e.code(){
        "secret_detected"|"handoff_secret_detected"=>"This handoff appears to contain a secret. Remove it before sharing.",
        "handoff_tampered_or_stale"|"receipt_invalid"|"receipt_corrupt"=>"The saved handoff or receipt no longer matches. Check the original file.",
        "not_found"=>"This item is no longer available. Refresh the project.",
        "proposal_expired"=>"The review expired. Create a new proposal from the draft.",
        "proposal_not_pending"=>"Someone already decided this proposal.",
        "state_snapshot_drift"|"policy_epoch_drift"|"proposal_hash_mismatch"|"pack_changed"=>"The project or privacy settings changed. Review a fresh proposal.",
        "invalid_request"=>"Use a short title and up to 64 KB of text.",
        "storage_failed_closed"=>"Can’t open the local project records. Check storage and file permissions.",
        _=>"Cloak couldn’t verify this handoff. Refresh the pack and review its latest version.",
    }.to_owned()
}

pub fn inspect(root:&Path,pack:Option<Uuid>,id:Uuid)->Result<Document>{
    let store=Store::open(root)?;
    if let Some(pid)=pack{
        let saved=store.read_verified_handoff(pid,id)?;
        let receipt=ExecutionReceiptRecord::load_verified(root,saved.artifact.receipt_id)?;
        let digest=format!("sha256:{}",saved.verified_sha256);
        if !receipt.is_some_and(|r|r.payload.project_id==Some(pid)&&r.payload.output_digests.contains(&digest)){
            return Err(Error::integrity("receipt_invalid","This receipt does not describe this handoff."));
        }
        Ok(Document::Saved(saved))
    }else{
        store.inspect_staged_handoff(id).map(Document::Preview)
    }
}
fn owner()->Principal{
    Principal{principal_id:Uuid::nil(),label:"You".into(),kind:PrincipalKind::Owner,parent_principal_id:None,harness_id:None}
}
impl Operation{
    fn write(self,root:&Path,policy:PolicySnapshot)->Result<(Uuid,&'static str)>{
        let mut store=Store::open(root)?;
        let now=Utc::now();
        match self{
            Self::Update(pack)=>{
                if !pack.pack_sha256.is_empty()&&store.get_pack(pack.project_id)?.pack_sha256!=pack.pack_sha256{
                    return Err(Error::integrity("pack_changed","Changed project"));
                }
                let updated=store.upsert_pack(pack,now)?;
                Ok((updated.project_id,"Pack saved"))
            }
            Self::Propose(id,sha,title,body)=>{
                if store.get_pack(id)?.pack_sha256!=sha{return Err(Error::integrity("pack_changed","Changed project"));}
                let author=Principal{principal_id:Uuid::new_v4(),label:"Cloak Desktop".into(),kind:PrincipalKind::LocalApp,..owner()};
                let draft=store.rehearse_handoff(&author,&policy,id,&title,&body,now)?;
                Ok((draft.proposal_id,"Ready for review"))
            }
            Self::Renew(id)=>{
                let fresh=store.renew_handoff_proposal(id,&policy,now)?;
                Ok((fresh.proposal_id,"Ready for review"))
            }
            Self::Decline(p)=>{
                let item=store.deny_proposal(p.proposal_id,&owner(),None)?;
                Ok((item.project_id.unwrap_or_default(),"Proposal declined"))
            }
            Self::Approve(p)=>{
                let item=store.approve_staged_handoff_proposal(p.proposal_id,&p.proposal_hash,&owner(),&policy,now)?;
                Ok((item.artifact.artifact_id,"Handoff saved"))
            }
        }
    }
}
impl Home{
    pub fn pack(&self,id:Uuid)->Option<&Pack>{self.packs.iter().find(|p|p.project_id==id)}
    pub fn paused_reason(&self,p:&Proposal)->Option<&'static str>{
        if p.status!=ProposalStatus::Pending{return Some("This proposal has already closed.");}
        if p.expires_at<=Utc::now(){return Some("This review expired.");}
        if p.approval_binding_v3.is_none(){return Some("This draft needs a new review.");}
        if self.policy.as_ref().is_none_or(|s|s.policy_epoch!=p.policy_epoch||s.posture_hash!=p.posture_hash){
            return Some("Privacy or app settings changed.");
        }
        if p.project_id.and_then(|id|self.pack(id)).is_none_or(|pack|pack.pack_sha256!=p.state_snapshot_hash){
            return Some("The project pack changed.");
        }
        None
    }
    fn schedule_expiry(&mut self,cx:&mut Context<Desk>){
        let now=Utc::now();
        self.expiry=self.proposals.iter().filter(|p|p.status==ProposalStatus::Pending&&p.expires_at>now).map(|p|p.expires_at).min()
            .map(|end|cx.spawn(async move|weak,cx|{
                smol::Timer::after((end-now).to_std().unwrap_or_default()).await;
                let _=weak.update(cx,|d,cx|{d.home.schedule_expiry(cx);cx.notify();});
            }));
    }
}

impl Desk{
    pub fn observe_policy(&mut self,cx:&mut Context<Self>){
        let profile=self.prefs.effective();
        let tor=profile.enforces_tor_and_cover();
        let dimensions=PolicyDimensions{
            security_profile:profile,apps_paused:self.prefs.pause_apps||!self.apps.running(),
            offline_session_enforced:self.prefs.offline,tor_running:self.cloud.tor.ready(),
            require_tor_for_cloud:tor,require_tor_for_work:tor,cover_traffic_enabled:tor,
            ..Default::default()
        };
        if self.home.policy.as_ref().is_some_and(|p|p.dimensions==dimensions){return;}
        let store=&mut PolicyEpochStore::open(&self.host.root);
        match store.observe(dimensions,Utc::now()){
            Ok(policy)=>{self.home.policy=Some(policy);cx.notify();}
            Err(e)=>{self.home.policy=None;self.home.error=Some(describe(e));}
        }
    }

    pub fn reload_home(&mut self,cx:&mut Context<Self>){
        self.observe_policy(cx);
        self.home.revision+=1;
        self.home.loading=true;
        let revision=self.home.revision;
        let root=self.host.root.clone();
        let loaded=self.archive.run(move|_|{
            let store=Store::open(&root)?;
            Ok::<_,Error>((store.list_packs()?,store.list_proposals()?))
        });
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let state=loaded.recv().await.unwrap_or_else(|_|Err(Error::Storage("Library unavailable".into())));
            let _=weak.update(cx,|d,cx|{
                if revision!=d.home.revision{return;}
                d.home.loading=false;
                match state{
                    Ok((packs,pending))=>{
                        d.home.packs=packs;d.home.proposals=pending;
                        d.home.schedule_expiry(cx);
                    }
                    Err(err)=>{d.home.error=Some(describe(err));d.home.packs.clear();d.home.proposals.clear();}
                }
                cx.notify();
            });
        }).detach();
    }

    pub fn run_home(&mut self,op:Operation,cx:&mut Context<Self>)->Option<smol::channel::Receiver<(Uuid,&'static str)>>{
        if self.home.saving{return None;}
        self.observe_policy(cx);
        let policy=self.home.policy.clone()?;
        let root:PathBuf=self.host.root.clone();
        let saved=self.archive.run(move|_|op.write(&root,policy));
        self.home.saving=true;
        self.home.error=None;
        let (tx,rx)=smol::channel::bounded(1);
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let result=saved.recv().await.unwrap_or_else(|_|Err(Error::Storage("Library unavailable".into())));
            let _=weak.update(cx,|d,cx|{
                d.home.saving=false;
                match result{
                    Ok(next)=>{let _=tx.try_send(next);}
                    Err(err)=>{d.home.error=Some(describe(err));}
                }
                d.reload_home(cx);
            });
        }).detach();
        Some(rx)
    }
}
