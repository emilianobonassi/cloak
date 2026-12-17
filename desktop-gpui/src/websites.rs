use crate::{Desk,chat::{fresh,Source},files::Origin,inference::runtime,ui::{brief,Context}};
use anyhow::{Context as _,Result,bail};
use chrono::{DateTime,Utc};
use cloak_core::security_profile::SecurityProfile;
use html5ever::{parse_document,tendril::TendrilSink};
use markup5ever_rcdom::{NodeData,RcDom};
use serde::{Serialize,Deserialize};
use std::{net::IpAddr,path::PathBuf,sync::Arc,time::Duration};
use url::{Host,Url};

const SIZE:usize=2<<20;
const PAGES:usize=8;

#[derive(Clone,Serialize,Deserialize)]
pub struct Page {
    pub id:String,
    pub url:String,
    pub title:String,
    pub text:Arc<str>,
    pub when:DateTime<Utc>,
    pub links:Vec<String>,
}

impl Page {
    pub fn source(&self)->Source{
        Source{name:self.title.clone(),text:format!("{}\n{}",self.url,self.text),from_project:None,origin:Some(Origin{id:self.id.clone(),location:None})}
    }
}

pub enum From { File(PathBuf), Web(String,bool), Text(String,String) }

#[derive(Default)]
pub enum Import {
    #[default] Idle,
    Reading{ticket:String,online:bool,task:tokio::task::AbortHandle},
    Review {pages:Vec<Page>,at:usize,keep:Vec<bool>,missed:usize},
    Failed(String)
}
impl Import {
    pub fn stop(&mut self){
        if let Self::Reading{task,..}=self{task.abort();}
        *self=Self::Idle;
    }
    pub fn offline(&mut self){
        if matches!(self,Self::Reading{online:true,..}){
            self.stop();
            *self=Self::Failed("Preview stopped because network access changed.".into());
        }
    }
}

fn address(value:&str)->Result<Url>{
    let value=value.trim();
    let mut url=if value.contains("://"){Url::parse(value)}else{Url::parse(&format!("https://{value}"))}
        .context("Enter a public HTTPS address.")?;
    url.set_fragment(None);
    let Some(Host::Domain(host))=url.host() else{bail!("Enter a public website name.");};
    let host=host.trim_end_matches('.');
    if !host.contains('.')||[".localhost",".local",".internal",".lan",".home.arpa",".onion"].iter().any(|t|host.ends_with(t))
        ||url.scheme()!="https"||url.port().is_some()||!url.username().is_empty()||url.password().is_some(){
        bail!("Use a public HTTPS website without a port or sign-in details.");
    }
    Ok(url)
}
fn public(ip:IpAddr)->bool {
    match ip.to_canonical(){
        IpAddr::V4(v)=>{
            let [a,b,c,_]=v.octets();
            !v.is_private()&&!v.is_link_local()&&!v.is_loopback()&&!v.is_documentation()
                && a!=0 && a<224 && !(a==100 && (64..128).contains(&b))
                && !(a==198 && (18..20).contains(&b)) && !(a==192&&b==0&&c==0)
        },
        IpAddr::V6(v)=>{
            let s=v.segments();
            (0x2000..0x4000).contains(&s[0]) && s[0]!=0x2002 && !(s[0]==0x2001 && (s[1]<0x200 || s[1]==0xdb8))
        },
    }
}

// Read the DOM without running code or loading any other resource.
pub fn extract(html:&str,label:&str,base:Option<&Url>)->Result<Page>{
    let dom=parse_document(RcDom::default(),Default::default()).one(html);
    let mut stack=vec![(dom.document.clone(),false)];
    let mut lines=Vec::new();
    let mut article=None;let mut begin=0;
    let mut line=String::new();
    let mut title=String::new();
    let mut links=Vec::new();
    let finish=|s:&mut String,out:&mut Vec<String>|{
        if !s.trim().is_empty(){out.push(s.split_whitespace().collect::<Vec<_>>().join(" "));}
        s.clear();
    };
    while let Some((node,end))=stack.pop(){
        match &node.data{
            NodeData::Text{contents}=>line.push_str(&contents.borrow()),
            NodeData::Element{name,attrs,..}=>{
                let tag=name.local.as_ref();
                if matches!(tag,"script"|"style"|"noscript"|"template"|"form"|"iframe"|"svg"|"canvas"|"object"|"dialog")
                    || attrs.borrow().iter().any(|a|a.name.local.as_ref()=="hidden"||(a.name.local.as_ref()=="aria-hidden"&&a.value.as_ref()=="true")){continue;}
                if tag=="title"{
                    if let Some(child)=node.children.borrow().first() && let NodeData::Text{contents}=&child.data && title.is_empty(){title=brief(&contents.borrow(),200);}
                    continue;
                }
                if tag=="a" && links.len()<64 && let Some(base)=base
                    && let Some(href)=attrs.borrow().iter().find(|v|v.name.local.as_ref()=="href")
                    && let Ok(url)=base.join(&href.value) && url.origin()==base.origin()
                    && url.query().is_none() && let Ok(url)=address(url.as_str()) && url!=*base && !links.iter().any(|v:&String|v==url.as_str()){
                    links.push(String::from(url));
                }
                if matches!(tag,"p"|"div"|"h1"|"h2"|"h3"|"h4"|"h5"|"h6"|"pre"|"article"|"section"|"br"|"li"|"tr"|"main"|"header"|"footer"|"blockquote"){
                    finish(&mut line,&mut lines);
                    if tag=="main"{if end {article=Some(begin..lines.len());}else{begin=lines.len();}}
                    if !end{stack.push((node.clone(),true));}
                }
                if tag=="td"||tag=="th"{line.push(' ');}
            },
            _=>{}
        }
        if !end{stack.extend(node.children.borrow().iter().rev().map(|n|(n.clone(),false)));}
    }
    finish(&mut line,&mut lines);
    let lines=article.filter(|r|!r.is_empty()).map_or(lines.as_slice(),|range|&lines[range]);
    if title.is_empty(){title=brief(lines.first().context("The page has no readable text.")?,120);}
    let text=lines.join("\n\n");
    if text.is_empty(){bail!("No readable text found. Try pasting the visible text of the page.");}
    Ok(Page{id:format!("page-{}",fresh()),url:label.into(),title,text:text.into(),when:Utc::now(),links})
}

async fn fetch(client:&reqwest::Client,start:Url)->Result<Page>{
    let transfer=crate::traffic::DIRECT.begin();
    let mut url=start;
    for _ in 0..4{
        let mut response=client.get(url.clone()).send().await.context("Couldn’t reach this website. Check the address and try again.")?;
        if response.status().is_redirection(){
            let next=response.headers().get("location").and_then(|v|v.to_str().ok()).and_then(|p|url.join(p).ok()).context("This page moved. Check the address.")?;
            if next.origin()!=url.origin(){bail!("The website redirected to another host. Enter the destination directly.");}
            url=address(next.as_str())?;
            continue;
        }
        if !response.status().is_success(){bail!("The site returned {}.",response.status());}
        let mime=response.headers().get("content-type").and_then(|v|v.to_str().ok()).unwrap_or_default();
        if !matches!(mime.split(';').next().unwrap_or("").trim().to_lowercase().as_str(),"text/html"|"application/xhtml+xml"){bail!("Choose a readable HTML page.");}
        let mut bytes=Vec::new();
        while let Some(chunk)=response.chunk().await.context("The connection was interrupted.")? {
            transfer.received(chunk.len());
            if bytes.len()+chunk.len()>SIZE{bail!("Choose an HTML page smaller than 2 MB.");}
            bytes.extend_from_slice(&chunk);
        }
        return tokio::task::spawn_blocking(move||extract(&String::from_utf8_lossy(&bytes),url.as_str(),Some(&url)))
            .await.context("Couldn’t read this page.")?;
    }
    bail!("Too many redirects. Enter the final page address.")
}
async fn read(input:From)->Result<(Vec<Page>,usize)>{
    let (value,related)=match input{
        From::Text(name,text)=>{
            let title=if name.trim().is_empty(){brief(&text,80)}else{brief(&name,200)};
            let page=Page{id:format!("page-{}",fresh()),url:"Pasted text".into(),title,text:text.trim().into(),when:Utc::now(),links:Vec::new()};
            return Ok((vec![page],0))
        }
        From::File(path)=>{
            let page=tokio::task::spawn_blocking(move||{
                let bytes=crate::library::source_file(&path,SIZE as u64,&["html","htm"]).context("Choose an HTML file under 2 MB.")?;
                extract(&String::from_utf8_lossy(&bytes),path.file_name().and_then(|s|s.to_str()).unwrap_or("Local file"),None)
            }).await.context("Couldn’t open this file.")??;
            return Ok((vec![page],0))
        }
        From::Web(value,related)=>(value,related)
    };
    let start=address(&value)?;
    let host=start.host_str().context("Check the address.")?;
    let ips=tokio::net::lookup_host((host,443)).await.context("Couldn’t find this website.")?.collect::<Vec<_>>();
    if ips.is_empty() || !ips.iter().all(|s|public(s.ip())){bail!("Only public websites can be previewed.");}
    let client=reqwest::Client::builder().no_proxy().https_only(true).redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15)).resolve_to_addrs(host,&ips).build().context("Unable to start a secure connection.")?;
    let first=fetch(&client,start).await?;
    let mut pages=vec![first];
    let mut missed=0;
    if related{
        for link in pages[0].links.iter().take(PAGES-1).cloned().collect::<Vec<_>>(){
            match fetch(&client,address(&link)?).await{
                Ok(page) if !pages.iter().any(|p|p.url==page.url)=>pages.push(page),
                _=>missed+=1
            }
        }
    }
    Ok((pages,missed))
}

impl Desk {
    pub fn preview_web(&mut self,input:From,cx:&mut Context<Self>){
        if matches!(self.web,Import::Reading{..}|Import::Review{..}){return;}
        let online=matches!(input,From::Web(..));
        if online && self.prefs.effective()!=SecurityProfile::PrivateCloud{return;}
        let ticket=fresh();
        let operation=runtime().spawn(async move{
            tokio::time::timeout(Duration::from_secs(50),read(input)).await.context("Preview timed out. Try one page at a time.")?
        });
        self.web=Import::Reading{ticket:ticket.clone(),online,task:operation.abort_handle()};
        cx.notify();
        cx.spawn(async move |weak,cx|{
            let result=operation.await;
            let _=weak.update(cx,|d,cx|{
                if !matches!(&d.web,Import::Reading{ticket:id,..} if *id==ticket){return;}
                d.web=match result {
                    Ok(Ok((pages,missed)))=>Import::Review{at:0,keep:vec![true;pages.len()],pages,missed},
                    Ok(Err(e))=>Import::Failed(e.to_string()),
                    Err(_)=>Import::Failed("Preview interrupted. Try again.".into())
                };
                cx.notify();
            });
        }).detach();
    }
}
