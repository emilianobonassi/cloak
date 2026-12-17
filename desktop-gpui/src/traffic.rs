//! Counts only operations started here. No addresses, content, host-wide sampling or history on disk.
use crate::{Area, Desk, Workspace, catalog::size, ui::*};
use std::{sync::{LazyLock,atomic::{AtomicU64,AtomicUsize,Ordering::Relaxed}},time::{Duration,Instant}};

static CHANGED:LazyLock<(smol::channel::Sender<()>,smol::channel::Receiver<()>)>=LazyLock::new(||smol::channel::bounded(1));
pub static MODELS:Meter=Meter::new("Model catalog and files","Reading models");
pub static PACKS:Meter=Meter::new("Offline packs","Downloading");
pub static DIRECT:Meter=Meter::new("Public reads · Direct","Direct");
static TOR:Meter=Meter::new("Public reads · Tor","Tor");
static CLOUD:Meter=Meter::new("Cloud replies · Direct","Cloud");
static CLOUD_TOR:Meter=Meter::new("Cloud replies · Tor","Tor");
pub static PEERS:Meter=Meter::new("OpenFace and peer transfers","OpenFace");
const METERS:[&Meter;7]=[&MODELS,&PACKS,&DIRECT,&TOR,&CLOUD,&CLOUD_TOR,&PEERS];

pub struct Meter{
    label:&'static str,short:&'static str,
    active:AtomicUsize,started:AtomicUsize,bytes:AtomicU64,
}
pub struct Request(&'static Meter);
impl Meter{
    const fn new(label:&'static str,short:&'static str)->Self{
        Self{label,short,active:AtomicUsize::new(0),started:AtomicUsize::new(0),bytes:AtomicU64::new(0)}
    }
    pub fn begin(&'static self)->Request{
        self.active.fetch_add(1,Relaxed);
        self.started.fetch_add(1,Relaxed);
        let _=CHANGED.0.try_send(());
        Request(self)
    }
    fn bytes(&self)->u64{
        if std::ptr::eq(self,&MODELS){cloak_core::models::received_model_bytes()}else{self.bytes.load(Relaxed)}
    }
}
impl Request{
    pub fn received(&self,n:usize){self.0.bytes.fetch_add(n as u64,Relaxed);}
}
impl Drop for Request{
    fn drop(&mut self){
        self.0.active.fetch_sub(1,Relaxed);
        let _=CHANGED.0.try_send(());
    }
}
pub fn read(tor:bool)->Request{if tor{TOR.begin()}else{DIRECT.begin()}}
pub fn cloud(via:cloak_door::NearRoute)->Request{
    match via{cloak_door::NearRoute::Direct=>CLOUD.begin(),cloak_door::NearRoute::Tor(_)=>CLOUD_TOR.begin()}
}

#[derive(Default)]
pub struct Activity{
    last:[u64;METERS.len()],
    rate:[u64;METERS.len()],
}
impl Activity{
    // All windows share one process. Wake on start and finish, sampling while busy.
    pub fn listen(cx:&mut Context<Desk>)->Self{
        cx.spawn(async move|desk,cx|{
            let mut interval=None;
            loop{
                if let Some((start,_))=interval{
                    smol::future::or(async{smol::Timer::at(start+Duration::from_secs(1)).await;},
                        async{let _=CHANGED.1.recv().await;}).await;
                }else if CHANGED.1.recv().await.is_err(){break;}
                while CHANGED.1.try_recv().is_ok(){}
                let now=Instant::now();
                if desk.update(cx,|d,cx|{
                    let state=&mut d.traffic;
                    let (start,base)=*interval.get_or_insert((now,state.last));
                    let seconds=now.duration_since(start).as_secs_f64();
                    state.last=METERS.map(Meter::bytes);
                    if seconds>=1.0{
                        state.rate=std::array::from_fn(|i|((state.last[i]-base[i]) as f64/seconds).round() as u64);
                        interval=Some((now,state.last));
                    }
                    if !METERS.iter().any(|m|m.active.load(Relaxed)>0){
                        state.rate.fill(0);
                        interval=None;
                    }
                    cx.notify();
                }).is_err(){break;}
            }
        }).detach();
        Self::default()
    }

    fn summary(&self)->Option<String>{
        let mut active=METERS.iter().filter(|m|m.active.load(Relaxed)>0);
        let first=active.next()?;
        let label=if active.next().is_some(){"Activity"}else{first.short};
        let rate=self.rate.iter().copied().fold(0u64,u64::saturating_add);
        Some(if rate>0{format!("{label} · ↓ {}/s",size(rate))}else{label.into()})
    }
}

impl Workspace{
    pub fn traffic_button(&self,wide:bool,cx:&Context<Self>)->Button{
        let desk=self.desk.clone();
        let label=desk.read(cx).traffic.summary();
        let tip=label.as_ref().map_or_else(||"Network activity".to_owned(),|s|format!("Network activity · {s}"));
        let trigger=match label{
            Some(text) if wide=>button("live-traffic",text).ghost().icon(Glyph::Globe).tooltip(tip),
            Some(_)=>tool("live-traffic",Glyph::ArrowDown,tip).text_color(cx.theme().link),
            None=>tool("live-traffic",Glyph::Globe,tip),
        };
        trigger.on_click(move|_,w,cx|{
            let desk=desk.clone();
            w.open_dialog(cx,move |dialog,w,cx|{
                let narrow=w.viewport_size().width<w.rem_size()*36.;
                dialog.title(dialog_heading("Network activity")).w((w.viewport_size().width-px(22.)).min(px(590.))).p(px(14.))
                    .child(sheet("transfer-detail",w).child(desk.read(cx).transfer_details(narrow,
                        button("close-traffic","Done").on_click(|_,w,cx|w.close_dialog(cx)),cx)))
            });
        })
    }

    pub fn network_activity(&self,cx:&Context<Self>)->Div{
        self.desk.read(cx).transfer_details(self.narrow,
            self.link("traffic-permissions","Connections",Area::Settings.home(),cx),cx)
    }
}
impl Desk{
    fn transfer_details(&self,narrow:bool,control:Button,cx:&App)->Div{
        let state=&self.traffic;
        let total=state.last.iter().copied().fold(0u64,u64::saturating_add);
        let amount=if total==0{"No measured data yet".into()}else{format!("{} received since launch",size(total))};
        let current=state.summary().unwrap_or_else(||"No tracked request in progress".into());
        let mut card=panel(cx)
            .child(row(current,format!("Now · {}\n{amount}",self.prefs.network()),control,narrow,cx));
        for (i,meter) in METERS.iter().enumerate(){
            let n=meter.started.load(Relaxed);
            if n==0{continue;}
            let active=meter.active.load(Relaxed);
            let status=if active>0{format!("{} active",number(active))}else{"Idle".into()};
            let mut volume=if state.last[i]>0{size(state.last[i])}else{"Size unavailable".into()};
            if state.rate[i]>0{volume.push_str(&format!(" · {}/s",size(state.rate[i])));}
            card=card.child(divider(cx)).child(row(meter.label,
                format!("{} · {status}",count(n,"operation","operations")),caption(volume,cx),narrow,cx));
        }
        if let Some((_,detail))=self.swarm.progress(){
            card=card.child(divider(cx)).child(caption(detail,cx).p_3());
        }
        card.child(divider(cx)).child(caption("Totals cover model and pack downloads, public pages, references and selected service lookups across all windows. They exclude cloud replies, peer transfers, uploads, headers and background services. Changing connection settings keeps earlier counts.",cx).p_3())
    }
}
