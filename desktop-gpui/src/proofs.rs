use crate::{Desk,Workspace,cloud::Route,ui::*,inference::runtime,remote_models::near};
use cloak_door::{NearAttestationProof,PhalaProof,NearResponseSignature,NearSigner};
use std::collections::BTreeMap;
use tokio::task::AbortHandle;
use chrono::{DateTime,Utc,Local};


pub fn near_detail(proof:&NearAttestationProof)->String{
    format!("{}\nModel key · {}\nGateway key · {}\n{}",proof.summary(),proof.model_key,
        proof.gateway_tls_key_sha256,proof.tls_key_exchange.as_deref().unwrap_or_default())
}
pub fn phala_detail(proof:&PhalaProof)->String{
    format!("{}\nApplication · {}\nCode · {}\nKeys · {}\nGateway key · {}",proof.summary(),
        proof.app_id,proof.repo_commit,proof.keyset_digest,proof.tls_key_sha256)
}
pub fn signature(signature:&NearResponseSignature)->String{
    match signature{
        NearResponseSignature::Verified{kind,signing_algo,request_hash,response_hash,..}=>format!(
            "{} signature verified · {signing_algo}\nRequest · {request_hash}\nResponse · {response_hash}",
            if *kind==NearSigner::ModelServer{"Model server"}else{"Gateway"}),
        NearResponseSignature::Unavailable{..}=>"No response signature available.".into(),
    }
}

pub enum Check{
    Checking(AbortHandle),
    Finished{at:DateTime<Utc>,model:String,result:Result<String,String>},
}
#[derive(Default)]
pub struct Checks(BTreeMap<Route,Check>);
impl Checks{
    pub fn clear(&mut self,r:Route){
        if let Some(Check::Checking(job))=self.0.remove(&r){job.abort();}
    }
}
impl Drop for Checks{
    fn drop(&mut self){for status in self.0.values(){if let Check::Checking(job)=status{job.abort();}}}
}

impl Desk{
    fn verify_provider(&mut self,r:Route,cx:&mut Context<Self>){
        let prior=self.cloud.proofs.0.remove(&r);
        if let Some(Check::Checking(job))=prior{job.abort();cx.notify();return;}
        let Some(via)=self.connection(r)else{return;};
        let model=if r==Route::Near{
            let Some(m)=self.prefs.model_for(r)else{return;};
            m.upstream_model_id.clone()
        }else{String::new()};
        let target=model.clone();
        let settings=self.prefs.transport(r);
        let job=runtime().spawn(async move{
            let client=near()?;
            let status=if r==Route::Near{
                client.check(&target,via,0,settings.near_require_pq).await.map(|p|near_detail(&p))
            }else{
                client.phala_check(via,0).await.map(|p|phala_detail(&p))
            };
            status.map_err(|e|anyhow::anyhow!(e.message))
        });
        let id=job.id();
        self.cloud.proofs.0.insert(r,Check::Checking(job.abort_handle()));
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let result=job.await.map_err(|_|"The connection check ended unexpectedly.".to_owned()).and_then(|res|res.map_err(|e|e.to_string()));
            let _=weak.update(cx,|d,cx|{
                if !matches!(d.cloud.proofs.0.get(&r),Some(Check::Checking(j)) if j.id()==id){return;}
                d.cloud.proofs.0.insert(r,Check::Finished{at:Utc::now(),model,result});
                cx.notify();
            });
        }).detach();
    }
}

impl Workspace{
    pub fn provider_check(&self,r:Route,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let check=d.cloud.proofs.0.get(&r);
        let busy=matches!(check,Some(Check::Checking(_)));
        let ready=d.connection(r).is_some();
        let need_model=r==Route::Near&&d.prefs.model_for(r).is_none();
        let info=if busy{"Verifying the service…"}else if !ready{"Connection checks are paused."}
            else if need_model{"Choose a model to check its servers."}else{"Contacts the service without sending your key or conversation. Each reply has its own verification in Details."};
        let mut v=v_flex().w_full().gap_3().child(panel(cx).child(row("Connection verification",info,
            button("verify-provider",if busy{"Stop"}else{"Check now"}).disabled(!busy&&(need_model||!ready))
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.verify_provider(r,cx)))),self.narrow,cx)));
        if let Some(Check::Finished{at,model,result})=check{
            let time=at.with_timezone(&Local).format("%b %-d, %H:%M:%S");
            let label=if model.is_empty(){format!("{time} · Phala gateway")}else{format!("{time} · {model}")};
            let report=match result{Ok(text)=>text.clone(),Err(msg)=>format!("Couldn’t verify the service. {msg}")};
            let copy_text=format!("{label}\n{report}");
            let (headline,details)=report.split_once('\n').unwrap_or((&report,""));
            let expanded=self.cloud.show_proof;
            v=v.child(panel(cx).p_4().gap_2()
                .child(section(if result.is_ok(){middle(headline,72)}else{headline.to_string()}))
                .child(caption(if model.is_empty(){label}else{format!("{time} · {}",middle(model,if self.narrow{25}else{60}))},cx))
                .child(h_flex().gap_2().flex_wrap()
                    .when(!details.is_empty(),|v|v.child(button("proof-more",if expanded{"Hide details"}else{"Details"})
                        .on_click(cx.listener(|s,_,_,cx|{s.cloud.show_proof=!s.cloud.show_proof;cx.notify();}))))
                    .child(button("proof-copy",if self.narrow{"Copy"}else{"Copy details"}).ghost().on_click(
                        cx.listener(move|s,_,_,cx|{copy(copy_text.clone(),cx);s.notice("Verification details copied",cx);})))))
                .when(expanded&&!details.is_empty(),|v|v.child(div().w_full().text_sm().child(details.to_string())));
        }
        v
    }
}
