use crate::{Desk,cloud::{self,Route},inference::runtime,ui::*};
use anyhow::{Context as _,Result,ensure};
use chrono::{DateTime,Utc};
use cloak_core::provider_catalog::{CatalogModelEntry as Model,CatalogPricing as Pricing};
use cloak_door::{CloudRouteSettings,NearRoute,NearSidecarClient,CompatTransport,SenderSidecarClient,VeniceClient,SurplusClient};
use serde_json::Value;
use std::{collections::{BTreeMap,HashSet},path::PathBuf,sync::Arc,time::Duration};
use tokio::task::AbortHandle;

pub struct Listing{
    pub checked:DateTime<Utc>,
    pub entries:Vec<Model>,pub account:bool,
}
#[derive(Default)]
pub struct Discovery{
    jobs:BTreeMap<Route,AbortHandle>,
    pub errors:BTreeMap<Route,String>,
}
impl Discovery{
    pub fn cancel(&mut self,r:Route){
        if let Some(job)=self.jobs.remove(&r){job.abort();}
        self.errors.remove(&r);
    }
    pub fn busy(&self,r:Route)->bool{self.jobs.contains_key(&r)}
}
impl Drop for Discovery{
    fn drop(&mut self){for job in self.jobs.values(){job.abort();}}
}

pub fn has_listing(r:Route)->bool{
    cloud::account_key(r)||r==Route::Tempo
}

pub fn helper(relative:&str)->Result<PathBuf>{
    let root=crate::resources()?;
    let mut file=PathBuf::from(relative);
    if cfg!(windows){file.set_extension("exe");}
    [root.join(&file),root.join(file.file_name().unwrap())]
        .into_iter().find(|f|f.is_file()).context("This connection helper is missing from the app.")
}

pub fn near()->Result<NearSidecarClient>{
    Ok(NearSidecarClient::new(helper("near/cloak-near")?))
}

pub struct Sender{
    pub client:Arc<SenderSidecarClient>,
    _dir:tempfile::TempDir,
}
pub async fn sender(via:NearRoute)->Result<Sender>{
    let binary=helper("sender/cloak-sender")?;
    tokio::task::spawn_blocking(move||{
        #[cfg(unix)] let dir=tempfile::Builder::new().prefix("cl-").tempdir_in("/tmp")?;
        #[cfg(not(unix))] let dir=tempfile::tempdir()?;
        let port=match via{NearRoute::Direct=>None,NearRoute::Tor(addr)=>Some(addr.port())};
        let client=SenderSidecarClient::spawn_with_tor(&binary,dir.path(),port).map_err(|e|anyhow::anyhow!(e.message))?;
        Ok(Sender{client:Arc::new(client),_dir:dir})
    }).await?
}

pub fn venice(sender:Arc<SenderSidecarClient>,via:NearRoute)->VeniceClient{
    VeniceClient::new(sender,cloak_door::fresh_64_hex_identity(),via.via_tor())
}

async fn fetch(r:Route,s:&CloudRouteSettings,key:Option<&str>,via:NearRoute)->Result<Vec<u8>>{
    use Route::*;
    let response=match r{
        Near=>near()?.models(via,s.near_require_pq).await,
        Phala=>near()?.phala_models(via).await,
        Venice=>venice(sender(via).await?.client,via).fetch_text_models().await,
        Tempo=>sender(via).await?.client.list_boundless_models().await,
        Surplus=>SurplusClient::new(sender(via).await?.client,cloak_door::fresh_64_hex_identity(),via.via_tor()).fetch_catalog(key).await.map(|result|result.0),
        _=>{
            let transport=CompatTransport::for_connection(via).map_err(|e|anyhow::anyhow!(e.message))?;
            cloak_door::compat_list_models(r,s,key,transport).await
        }
    };
    response.map_err(|e|if matches!(e.status.as_u16(),401|403){anyhow::anyhow!("The provider requires an account to show its models.")}else{anyhow::anyhow!(e.message)})
}

fn price(x:&Value)->Option<f64>{
    x.as_f64().or_else(||x.as_str()?.parse().ok()).filter(|v|v.is_finite()&&*v>=0.)
}

fn rates(r:Route,m:&Value)->Option<Pricing>{
    use Route::*;
    let p=&m["pricing"];
    let (input,output,cached,scale)=match r{
        PrimeInference|Near=>(&p["input"],&p["output"],&p["cached_input"],1.),
        Phala|OpenRouter=>(&p["prompt"],&p["completion"],&p["input_cache_read"],1_000_000.),
        Venice=>{
            let prices=&m["model_spec"]["pricing"];
            (&prices["input"]["usd"],&prices["output"]["usd"],&prices["cache_input"]["usd"],1.)
        }
        _=>(&p["input_usd_per_mtok"],&p["output_usd_per_mtok"],&p["cached_input_usd_per_mtok"],1.),
    };
    let rate=|x|price(x).map(|v|v*scale).filter(|v|v.is_finite());
    Some(Pricing{input_usd_per_mtok:Some(rate(input)?),output_usd_per_mtok:Some(rate(output)?),cached_input_usd_per_mtok:rate(cached)})
}

fn listed(r:Route,v:&Value,s:&CloudRouteSettings)->bool{
    let has_text=|v:&Value|v.as_array().is_none_or(|a|a.iter().any(|i|i=="text"));
    if !has_text(&v["input_modalities"])||!has_text(&v["output_modalities"])||!has_text(&v["architecture"]["input_modalities"])||!has_text(&v["architecture"]["output_modalities"]){return false;}
    match r{
        Route::Venice=>{
            let spec=&v["model_spec"];
            v["type"]=="text"&&spec["offline"]==false&&spec["deprecation"]["autoRemap"]!=true&&(s.venice_all_tiers||spec["privacy"]=="private")
        }
        Route::Near=>!["privacy-filter","whisper","embedding","reranker","flux","tts","audio"].iter().any(|kind|v["id"].as_str().unwrap_or_default().to_lowercase().contains(kind))&&v["owned_by"].as_str().is_some_and(|x|x.eq_ignore_ascii_case("nearai"))&&v["is_ready"]!=false,
        _=>true
    }
}

fn catalog(r:Route,data:&[u8],s:&CloudRouteSettings)->Result<Listing>{
    let value:Value=serde_json::from_slice(data).context("The provider returned an unreadable model list.")?;
    let items=value["data"].as_array().or_else(||value.as_array()).context("The reply did not include a model list.")?;
    let pearl=if r==Route::Pearl{
        Some(cloak_core::pearl::parse_models_response(data,s.pearl_residency,String::new(),String::new(),Utc::now())
            .map_err(|_|anyhow::anyhow!("Pearl returned an unreadable model list."))?.models.into_iter().map(|m|(m.id.clone(),m)).collect::<BTreeMap<_,_>>())
    }else{None};
    let mut ids=HashSet::new();
    let mut entries=Vec::new();
    for x in items{
        let Some(id)=x["id"].as_str().filter(|id|!id.trim().is_empty()) else{continue;};
        if !listed(r,x,s)||!ids.insert(id){continue;}
        if let Some(map)=&pearl{
            if let Some(m)=map.get(id){
                use cloak_core::pearl::PearlCapability as Cap;
                let pricing=m.input_usd_per_mtok.zip(m.output_usd_per_mtok).map(|(i,o)|Pricing{input_usd_per_mtok:Some(i),output_usd_per_mtok:Some(o),cached_input_usd_per_mtok:m.cached_input_usd_per_mtok});
                entries.push(Model{stable_id:format!("pearl/{id}"),upstream_model_id:id.into(),provider_id:cloud::provider(r).id.clone(),
                    serving_provider:m.owned_by.clone().unwrap_or_else(||"Pearl".into()),gateway:None,host_class:None,display_name:id.into(),
                    context_window:m.context_window.unwrap_or(0),max_output:m.max_output_tokens.unwrap_or(2048),modalities:vec!["text".into()],
                    tools:m.capabilities.contains(&Cap::Tools),reasoning:m.capabilities.contains(&Cap::Reasoning),pricing});
            }
            continue;
        }
        let bundled=cloud::models(r).find(|m|m.upstream_model_id==id);
        let spec=&x["model_spec"];
        let parameters=|k:&str|["supported_features","supported_parameters","capabilities"].iter()
            .any(|field|x[*field].as_array().is_some_and(|a|a.iter().any(|item|item==k)));
        let display_name=x["name"].as_str().or_else(||spec["name"].as_str()).filter(|n|!n.trim().is_empty()).unwrap_or(id).to_owned();
        let serving_provider=x["owned_by"].as_str().or_else(||x["hostBadge"].as_str()).or_else(||spec["privacy"].as_str())
            .filter(|n|!n.trim().is_empty()).unwrap_or_else(||cloud::title(r)).into();
        let context_window=x["context_length"].as_u64().or_else(||x["contextWindow"].as_u64()).or_else(||x["context_window"].as_u64())
            .or_else(||spec["availableContextTokens"].as_u64()).or_else(||bundled.map(|m|m.context_window)).unwrap_or(0);
        let max_output=x["maxOutputTokens"].as_u64().or_else(||x["top_provider"]["max_completion_tokens"].as_u64())
            .or_else(||x["max_output_tokens"].as_u64()).or_else(||bundled.map(|m|m.max_output)).filter(|v|*v>0).unwrap_or(2048);
        let host_class=x["hostClass"].as_str().map(str::to_owned);
        let gateway=if r==Route::PrimeInference&&x["hostBadge"]=="Prime Gateway"{Some(cloud::title(r).into())}else{None};
        let provider_id=cloud::provider(r).id.clone();
        let tools=x["supportsTools"]==true||parameters("tools")||spec["capabilities"]["supportsFunctionCalling"]==true;
        entries.push(Model{
            stable_id:format!("{provider_id}/{id}"),upstream_model_id:id.to_string(),provider_id,serving_provider,gateway,host_class,
            display_name,context_window,max_output,modalities:vec!["text".into()],tools,
            reasoning:x["supportsReasoning"]==true||parameters("reasoning"),
            pricing:rates(r,x),
        });
    }
    ensure!(!entries.is_empty(),"No compatible text models were listed with the current settings.");
    entries.sort_by_key(|m|(m.pricing.is_none(),m.display_name.to_lowercase()));
    Ok(Listing{checked:Utc::now(),entries,account:false})
}
impl Desk{
    pub fn key_changed(&mut self,r:Route,cx:&mut Context<Self>){
        self.stop_cloud(r,cx);
        self.cloud.discovery.cancel(r);
        if self.prefs.listings.get(&r).is_some_and(|l|l.account){self.prefs.listings.remove(&r);}
    }
    pub fn use_listing(&mut self,r:Route,listing:Option<Listing>,cx:&mut Context<Self>){
        self.cloud.discovery.cancel(r);
        self.cloud.proofs.clear(r);
        let old=self.prefs.listings.remove(&r);
        if let Some(listing)=listing{self.prefs.listings.insert(r,Arc::new(listing));}
        let changed=self.chats.items.values().filter(|chat|chat.route==Some(r)&&chat.running()).filter(|chat|{
            let id=&chat.model;
            let previous=match &old{
                Some(list)=>list.entries.iter().find(|m|m.upstream_model_id==*id),
                None=>cloud::models(r).find(|m|m.upstream_model_id==*id),
            };
            previous!=self.prefs.available_models(r).find(|m|m.upstream_model_id==*id)
        }).map(|chat|chat.id.clone()).collect::<Vec<_>>();
        for id in changed{self.stop_chat(&id,cx);}
        cx.notify();
    }

    pub fn refresh_listing(&mut self,r:Route,account:bool,cx:&mut Context<Self>){
        if self.cloud.discovery.busy(r){
            self.cloud.discovery.cancel(r);cx.notify();return;
        }
        let Some(via)=self.connection(r)else{return;};
        self.cloud.discovery.cancel(r);
        let s=self.prefs.transport(r);
        let key=if account{self.cloud.keys.get(&r).cloned()}else{None};
        let job=runtime().spawn(async move{
            let data=tokio::time::timeout(Duration::from_secs(45),fetch(r,&s,key.as_ref().map(|k|k.as_str()),via)).await.context("Timed out fetching the public model list.")??;
            let mut listing=catalog(r,&data,&s)?;listing.account=key.is_some();Ok::<_,anyhow::Error>(listing)
        });
        let id=job.id();
        self.cloud.discovery.jobs.insert(r,job.abort_handle());
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let result=job.await.context("The catalog request ended unexpectedly.").and_then(|v|v);
            let _=weak.update(cx,|d,cx|{
                if d.cloud.discovery.jobs.get(&r).is_none_or(|j|j.id()!=id){return;}
                d.cloud.discovery.jobs.remove(&r);
                match result{
                    Ok(listing)=>d.use_listing(r,Some(listing),cx),
                    Err(e)=>{d.cloud.discovery.errors.insert(r,e.to_string());cx.notify();}
                }
            });
        }).detach();
    }
}
