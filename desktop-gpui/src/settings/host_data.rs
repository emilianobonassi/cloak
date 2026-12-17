//! A saved host authorizes no background traffic. A check is one user-requested
//! metadata read from that address. No tokens, prompts, discovery or failover.
use super::*;
use chrono::{DateTime,Utc};
use cloak_door::local_server::{self,ApprovedDeviceScope,PeerAuthority};
use std::{collections::BTreeMap,sync::Arc,time::Duration};
use uuid::Uuid;

pub(super) const MAX_BODY:u64=1<<20;

#[derive(Clone,Serialize,Deserialize)]
pub(super) struct Host {
    pub id:Uuid,
    pub label:String,
    pub url:String,
    pub tor:bool,
    pub saved:Option<Arc<Catalog>>,
}

#[derive(Clone,Copy,Serialize,Deserialize,PartialEq,Eq)]
pub(super) enum Source{Direct,Tor,Tunnel,File}

impl Source {
    pub fn name(self)->&'static str{
        match self{
            Self::Direct=>"Direct HTTPS",
            Self::Tor=>"HTTPS via Tor",
            Self::Tunnel=>"Local tunnel",
            Self::File=>"Imported file",
        }
    }
}

#[derive(Clone,PartialEq,Eq)]
pub(super) enum Read {Direct,Tor(String),Tunnel,File}

impl Read{
    pub fn source(&self)->Source{
        match self{Self::Direct=>Source::Direct,Self::Tor(_)=>Source::Tor,Self::Tunnel=>Source::Tunnel,Self::File=>Source::File}
    }
}

#[derive(Serialize,Deserialize)]
pub(super) struct Catalog {
    pub source:Source,
    pub when:DateTime<Utc>,
    pub models:BTreeMap<String,Model>,
    pub skipped:usize,
}

#[derive(Serialize,Deserialize,PartialEq,Eq)]
pub(super) struct Model {
    pub context:Option<u32>,
    pub vision:bool,
    pub tools:bool,
    pub audio:bool,
    pub schema:bool,
}

fn plain(s:&str)->bool{
    !s.chars().any(|c|c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

impl Host {
    pub fn from_input(label:&str,input:&str,tor:bool,old:Option<&Host>)->Result<Self,&'static str>{
        let raw=input.trim();
        let label=label.trim();
        if !plain(label)||label.chars().count()>120{return Err("Use a single-line name of up to 120 characters.");}
        if raw.len()>512||raw.chars().any(char::is_whitespace)||!plain(raw)||raw.contains(['@','?','#','\\','%']){
            return Err("Use only the server address. Leave out credentials, spaces and query parameters.");
        }
        let Some((_,rest))=raw.split_once("://")else{return Err("Include https:// or use http:// for a local tunnel.")};
        let (domain,path)=rest.split_once('/').unwrap_or((rest,""));
        if domain.is_empty()||domain.ends_with(':')||!matches!(path.trim_end_matches('/'),""|"v1"|"v1/models"){
            return Err("Use the server root or its /v1/models address.");
        }
        let mut url=url::Url::parse(raw).map_err(|_|"Check the server name and port.")?;
        if let Some(url::Host::Domain(name))=url.host()&&name.ends_with('.') {
            let exact=name.trim_end_matches('.').to_owned();
            url.set_host(Some(&exact)).map_err(|_|"Check the server name.")?;
        }
        if url.host_str().is_none()||url.port()==Some(0){return Err("Check the server name and port.");}
        let base=url.origin().ascii_serialization();
        let base=if let Some(local)=local_server::canonicalize_loopback_to_numeric(&base)
            && cloak_core::local_models_studio::is_strict_loopback_endpoint(&local){
            if tor{return Err("Turn off Tor for a loopback tunnel.");}
            local
        }else if url.scheme()=="https"{
            if tor&&!matches!(url.host(),Some(url::Host::Domain(name)) if name.contains('.')
                &&![".local",".internal",".lan",".home.arpa",".localhost"].iter().any(|suffix|name.trim_end_matches('.').ends_with(suffix))){
                return Err("Use a public HTTPS hostname with Tor. A local or numeric address needs a direct route.");
            }
            base
        }else{
            return Err("Use HTTPS for remote devices. HTTP is limited to 127.0.0.1, localhost or [::1].");
        };
        let saved=old.filter(|h|h.url==base&&h.tor==tor).and_then(|h|h.saved.clone());
        Ok(Self{id:old.map_or(Uuid::nil(),|h|h.id),label:label.into(),url:base,tor,saved})
    }

    pub fn source(&self)->Source{
        if self.tor{Source::Tor}else if self.url.starts_with("http:"){Source::Tunnel}else{Source::Direct}
    }

    pub fn title(&self)->&str{if self.label.is_empty(){&self.url}else{&self.label}}

    pub fn route(&self,d:&Desk)->Result<Read,&'static str>{
        if d.prefs.offline{return Err("Strict offline pauses checks. You can still import a saved list.");}
        let endpoint=self.id.to_string();
        ApprovedDeviceScope::for_owned_inference_devices([&endpoint])
            .authorize_destination(&endpoint,PeerAuthority::InferenceOnly,d.prefs.effective())
            .map_err(|_|"Checks require Allow cloud, including for tunnels that may reach another device.")?;
        Ok(if self.tor{Read::Tor(d.cloud.tor.proxy().ok_or("Start Tor in General to check this host. No direct fallback.")?)}
        else if self.source()==Source::Tunnel{Read::Tunnel}else{Read::Direct})
    }
}

impl Model{
    pub fn description(&self)->String{
        let mut text=vec![];
        if let Some(size)=self.context{text.push(format!("{} tokens",number(size as usize)));}
        for (shown,name) in [(self.vision,"Images"),(self.audio,"Audio"),(self.tools,"Tools"),(self.schema,"Structured output")]{
            if shown{text.push(name.to_owned());}
        }
        if text.is_empty(){return "No extra details".to_owned();}
        text.join(" · ")
    }
}

impl Catalog{
    pub fn parse(bytes:&[u8],source:Source)->Result<Self,&'static str>{
        let root=serde_json::from_slice::<serde_json::Value>(bytes).map_err(|_|"The model list isn’t readable JSON.")?;
        let items=root.get("data").and_then(|v|v.as_array()).ok_or("Expected a /v1/models response with a data array.")?;
        let when=Utc::now();
        let targets=local_server::parse_target_evidence_from_models_list("host","selected",&root,when.timestamp() as u64,0);
        let mut rows=BTreeMap::<String,Option<Model>>::new();
        let records=items.iter().filter(|v|v.get("id").and_then(|x|x.as_str()).is_some_and(|s|!s.trim().is_empty()));
        for (item,target) in records.zip(targets){
            let name=target.exact_model_id;
            if name.len()>1024||!plain(&name){continue;}
            // Keep explicit flags only. A model name is not evidence of a feature.
            let flag=|names:&[&str],token:&str|{
                let spec=item.get("model_spec").unwrap_or(item);
                if let Some(value)=names.iter().find_map(|k|item.get(*k).or_else(||spec.get(*k)).and_then(|v|v.as_bool())){
                    return value;
                }
                let caps=spec.get("capabilities").or_else(||item.get("capabilities"));
                caps.is_some_and(|c|c.get(token).and_then(|b|b.as_bool())==Some(true)
                    ||c.as_array().is_some_and(|a|a.iter().any(|v|v==token)))
            };
            let model=Model{context:target.serving_context_limit,vision:flag(&["supports_vision","supportsVision","vision"],"vision"),
                audio:flag(&["supports_audio","supportsAudio"],"audio"),
                tools:flag(&["supports_tools","supports_function_calling","supportsFunctionCalling"],"tools"),
                schema:flag(&["supports_structured_output","supportsResponseSchema","supports_response_schema"],"structured_output")};
            rows.entry(name).and_modify(|old|if old.as_ref()!=Some(&model){*old=None;}).or_insert(Some(model));
        }
        let models:BTreeMap<_,_>=rows.into_iter().filter_map(|(k,v)|Some((k,v?))).collect();
        if models.is_empty()&&!items.is_empty(){return Err("No unambiguous model IDs. Check the file or server response.");}
        Ok(Self{source,when,skipped:items.len()-models.len(),models})
    }

    pub fn summary(&self)->String{
        format!("{} · {} · {}",count(self.models.len(),"model","models"),self.source.name(),self.when.with_timezone(&chrono::Local).format("%b %-d, %Y %H:%M"))
    }

    pub fn changes(&self,old:&Catalog)->String{
        let added=self.models.keys().filter(|k|!old.models.contains_key(*k)).count();
        let removed=old.models.keys().filter(|k|!self.models.contains_key(*k)).count();
        let changed=self.models.iter().filter(|(k,v)|old.models.get(*k).is_some_and(|m|m!=*v)).count();
        format!("{} added · {} absent · {} changed",number(added),number(removed),number(changed))
    }
}

pub(super) async fn fetch(base:String,route:Read)->Result<Catalog,&'static str>{
    let source=route.source();
    let timeout=Duration::from_secs(18);
    let connect=Duration::from_secs(5);
    let client=if source==Source::Tunnel{
        cloak_core::build_strict_loopback_client(Some(connect),timeout)
    }else{
        let mut builder=reqwest::Client::builder().https_only(true).no_proxy()
            .redirect(reqwest::redirect::Policy::none()).connect_timeout(connect).timeout(timeout);
        if let Read::Tor(proxy)=route{
            builder=builder.proxy(reqwest::Proxy::all(proxy).map_err(|_|"Tor is unavailable.")?);
        }
        builder.build()
    }.map_err(|_|"Couldn’t prepare the selected connection.")?;
    let transfer=(source!=Source::Tunnel).then(||crate::traffic::read(source==Source::Tor));
    let mut response=client.get(format!("{base}/v1/models")).header(reqwest::header::ACCEPT,"application/json")
        .send().await.map_err(|_|"Couldn’t reach this host. Check its address and the selected connection.")?;
    match response.status().as_u16(){
        200=>{},
        300..=399=>return Err("The host redirected the request. Enter the final server address directly."),
        401|403=>return Err("This server requires approval. Import a saved list instead."),
        404=>return Err("The host doesn’t expose /v1/models. Check the address."),
        _=>return Err("The host didn’t return a model list. Try again later."),
    }
    let mut bytes=vec![];
    while let Some(chunk)=response.chunk().await.map_err(|_|"The connection closed early. Try again.")?{
        if let Some(t)=&transfer{t.received(chunk.len());}
        if bytes.len()+chunk.len()>MAX_BODY as usize{return Err("The model list exceeds 1 MiB.");}
        bytes.extend_from_slice(&chunk);
    }
    Catalog::parse(&bytes,source)
}
