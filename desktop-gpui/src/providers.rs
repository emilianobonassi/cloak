//! Public workspaces. Network reads are explicit and cancellable.
//! The encrypted shelf stores independent copies, never a shared editable draft.
use crate::{Area,Workspace,ui::*};
use chrono::{DateTime,Local,Utc};
use cloak_core::SecurityProfile;
use serde::{Deserialize,Serialize};
use std::sync::Arc;

mod antseed;
mod arkhai;
mod imd;
mod imd_draft;
mod imd_delivery;
mod pearl;
mod hosts;
mod malibu;
mod shelf;
pub(crate) use shelf::valid_key;

pub struct Providers {
    market:antseed::Market,
    hosts:hosts::Hosts,
    pool:malibu::Pool,
    pearl:pearl::Pearl,
    arkhai:arkhai::Arkhai,
    imd:imd::Imd,
    shelf:shelf::Shelf,
    tor:std::collections::BTreeSet<String>,
    proxy:Option<String>,
}

impl Providers {
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self {
        Self{pool:malibu::Pool::new(w,cx),hosts:hosts::Hosts::new(w,cx),pearl:pearl::Pearl::new(w,cx),market:antseed::Market::new(w,cx),arkhai:arkhai::Arkhai::new(w,cx),imd:imd::Imd::new(w,cx),shelf:Default::default(),tor:Default::default(),proxy:None}
    }
    pub fn stop(&mut self) {
        self.shelf.close();
        self.imd.stop();
        self.proxy=None;
    }
}

fn dollars(n:f64)->String{
    if n==0.{return "$0".into();}
    if n<0.000001{return "<$0.000001".into();}
    if n>=1e8{return format!("USD {n:.5e}");}
    if n>=1000.{
        let cents=(n*100.).round() as usize;
        return format!("{}{}.{:02}","$",number(cents/100),cents%100);
    }
    let value=format!("{n:.6}");
    let n=value.trim_end_matches('0').len().max(value.len()-4);
    format!("{}{}","$",&value[..n])
}
fn rate(n:Option<f64>)->String{n.filter(|x|x.is_finite()&&*x>=0.).map_or("unknown".into(),dollars)}
fn work_file(prompt:&'static str,cx:&mut App)->impl Future<Output=Result<Option<std::path::PathBuf>,String>>+Send+'static{
    let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some(prompt.into())});
    async move{
        match picker.await{
            Ok(Ok(paths))=>Ok(paths.and_then(|mut v|v.pop())),
            _=>Err("Couldn’t open the file picker. Try again.".into()),
        }
    }
}
fn line()->Div { h_flex().flex_wrap().gap_2().items_center().min_w_0() }
fn stamp(time:DateTime<Utc>)->String {time.with_timezone(&Local).format("%b %-d, %Y · %H:%M").to_string()}
fn field(value:&'static str,hint:&'static str,w:&mut Window,cx:&mut Context<Workspace>)->Entity<InputState>{
    let input=cx.new(|cx|InputState::new(w,cx).placeholder(hint).default_value(value));
    cx.subscribe(&input,|_,_,e,cx|if matches!(e,InputEvent::Change){cx.notify()}).detach();
    input
}
fn number_field(id:&'static str,label:&'static str,f:&Entity<InputState>,cx:&App)->Div{
    v_flex().flex_1().min_w(rems(7.2)).gap_1().child(caption(label,cx))
        .child(Input::new(f).text_align(TextAlign::Left).id(id).aria_label(label).small().w_full())
}
fn select<T:Copy+PartialEq+'static>(id:&'static str,items:&[(T,&'static str)],current:T,cx:&Context<Workspace>,
    action:impl Fn(&mut Workspace,T,&mut Window,&mut Context<Workspace>)+Copy+'static)->Div{
    line().children(items.iter().copied().enumerate().map(move |(i,(key,label))|
        button((id,i),label).when_else(current==key,|b|b.primary(),|b|b.ghost())
            .on_click(cx.listener(move|s,_,w,cx|{if current!=key{action(s,key,w,cx);cx.notify();}}))))
}
fn clipboard(id:impl Into<ElementId>,label:&'static str,value:String,cx:&Context<Workspace>)->Button{
    button(id,label).icon(Glyph::Copy).on_click(cx.listener(move|s,_,_,cx|{
        copy(value.clone(),cx);s.notice("Copied",cx);
    }))
}
impl Workspace{
    pub fn sync_providers(&mut self,cx:&App){
        self.work.providers.imd.sync(self.desk.read(cx).files.version);
        self.work.providers.pearl.sync(self.desk.read(cx),cx);
        let p=&self.work.providers;
        if p.proxy.is_some()&&p.proxy!=self.desk.read(cx).cloud.tor.proxy(){
            self.work.providers.proxy=None;
            self.work.stop();
        }
    }
    fn provider_connection(&self,cx:&App)->Result<Option<String>,&'static str>{
        let d=self.desk.read(cx);
        if d.prefs.effective()!=SecurityProfile::PrivateCloud{
            Err("Choose Allow cloud in General for public lookups. Local copies stay available.")
        }else if self.work.providers.tor.contains(&self.route.key){
            d.cloud.tor.proxy().map(Some).ok_or("Start Tor in Cloud to use this connection.")
        }else{Ok(None)}
    }
    fn read_provider<T:Send+'static,F:Future<Output=Result<T,String>>+Send+'static>(&mut self,w:&mut Window,cx:&mut Context<Self>,
        read:impl FnOnce(Option<String>)->F,
        done:impl FnOnce(&mut Self,Result<T,String>,&mut Window,&mut Context<Self>)+'static){
        let Ok(proxy)=self.provider_connection(cx)else{return};
        self.work.providers.proxy=proxy.clone();
        self.read_work(w,cx,read(proxy),move|s,result,w,cx|{
            let proxy=s.work.providers.proxy.take();
            if Ok(proxy)==s.provider_connection(cx){done(s,result,w,cx);}
        });
    }
    fn public_work(&self,host:&'static str,cx:&Context<Self>)->Div{
        let route=self.provider_connection(cx);
        let tor=self.work.providers.tor.contains(&self.route.key);
        let mut controls=select("work-network",&[(false,"Direct"),(true,"Tor")],tor,cx,|s,t,_,_|{
            s.work.stop();s.work.providers.proxy=None;
            if t{s.work.providers.tor.insert(s.route.key.clone());}else{s.work.providers.tor.remove(&s.route.key);}
        });
        if self.work.busy(){
            controls=controls.child(caption(format!("Reading {host}…"),cx).min_w_0().max_w_full())
                .child(button("stop-work","Cancel").on_click(cx.listener(|s,_,_,cx|{
                    s.work.stop();s.work.providers.proxy=None;cx.notify();
                })));
        }else if let Err(message)=route{
            let allowed=self.desk.read(cx).prefs.effective()==SecurityProfile::PrivateCloud;
            let open=if allowed{Area::Cloud.home()}else{Area::Settings.home()};
            controls=controls.child(caption(message,cx).min_w_0().max_w_full()).child(self.link("work-settings",if allowed{"Cloud"}else{"General"},open,cx));
        }else{controls=controls.child(caption(format!("Public data · {host}"),cx).min_w_0().max_w_full());}
        controls
    }
    fn provider_header(&self,cx:&Context<Self>)->Div{
        let heading=line().child(brand(&self.route.key,26.,cx)).child(title(self.heading(cx)));
        let buttons=line().child(self.saved_button(cx))
            .child(self.link("work-help","Guide",self.route.guide(),cx).ghost().icon(Glyph::BookOpen));
        line().justify_between().w_full().child(heading).child(buttons)
    }
    pub fn work_provider(&self,cx:&Context<Self>)->Div{
        let body=stack().child(self.provider_header(cx));
        if let Some(shelf)=self.provider_shelf(cx){return body.child(shelf);}
        match self.route.key.as_str(){
            "antseed"=>self.antseed(body,cx),
            "arkhai"=>self.arkhai(body,cx),
            "imd"=>self.imd(body,cx),
            "pearl"=>self.pearl(body,cx),
            "darkbloom"=>self.host_workspace(hosts::Role::Darkbloom,body,cx),
            "malibu"=>self.host_workspace(hosts::Role::Malibu,body,cx),
            _=>body,
        }
    }
}


fn work_record(title:&'static str,text:String,value:String,w:&mut Window,cx:&mut App){
    use gpui_kit::base::SelectableText;
    w.open_dialog(cx,move|dialog,w,_|{
        let content=div().min_w_0().w_full().text_sm().line_height(rems(1.45))
            .child(SelectableText::new("provider-details",text.clone()));
        let copy_value=value.clone();
        dialog.title(dialog_heading(title)).w((w.viewport_size().width-px(22.)).min(px(590.))).p(px(14.))
            .child(sheet("provider-record",w).child(content))
            .child(line().justify_end()
                .child(button("provider-copy-row","Copy").on_click(move|_,_,cx|copy(copy_value.clone(),cx)))
                .child(button("provider-close","Close").primary().on_click(|_,w,cx|w.close_dialog(cx))))
    });
}


async fn public_bytes(service:&str,url:&str,limit:usize,proxy:Option<String>)->Result<Vec<u8>,String>{
    let transfer=crate::traffic::read(proxy.is_some());
    let mut client=reqwest::Client::builder().https_only(true).no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(std::time::Duration::from_secs(25));
    if let Some(address)=proxy{client=client.proxy(reqwest::Proxy::all(address).map_err(|_|"Tor is unavailable.")?);}
    let mut response=client.build().map_err(|_|"Couldn’t open a connection.")?
        .get(url).header(reqwest::header::ACCEPT,"application/json").send().await.map_err(|_|format!("Couldn’t reach {service}. Check the connection and try again."))?;
    if !response.status().is_success(){return Err(format!("{service} returned {}. Try again later.",response.status()));}
    let mut data=Vec::new();
    while let Some(part)=response.chunk().await.map_err(|_|"Download interrupted. Refresh to try again.")?{
        transfer.received(part.len());
        if data.len()+part.len()>limit{return Err(format!("The response exceeds {} MiB.",limit>>20));}
        data.extend_from_slice(&part);
    }
    Ok(data)
}
