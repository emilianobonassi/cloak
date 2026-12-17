//! Current availability and the reporting window are independent. A model in
//! the stats feed alone is never counted as an active provider.
use super::*;
use hosts::{Role::Malibu,View};
use std::collections::BTreeMap;
use gpui_kit::component::progress::Progress;

#[derive(Serialize,Deserialize,Default)]
struct Counts{
    total_providers:Option<u64>,ready:Option<u64>,busy:Option<u64>,degraded:Option<u64>,
    draining:Option<u64>,unavailable:Option<u64>,
}
#[derive(Serialize,Deserialize,Default)]
struct Slots{
    available:Option<bool>,degraded:Option<bool>,provider_count:Option<u64>,ready_provider_count:Option<u64>,
    total_slots:Option<u64>,slots_free:Option<u64>,max_context_tokens:Option<u64>,
}
#[derive(Serialize,Deserialize,Default)]
struct Stats{
    ttft_p50_ms:Option<f64>,ttft_p95_ms:Option<f64>,decode_tok_per_s_p50:Option<f64>,
    uptime_24h_pct:Option<f64>,cache_hit_rate_pct:Option<f64>,sample_count_24h:Option<u64>,
}
#[derive(Serialize,Deserialize,Default)]
struct Model{now:Option<Slots>,recent:Option<Stats>}
#[derive(Serialize,Deserialize)]
pub(super) struct Snapshot{
    checked:DateTime<Utc>,tor:bool,status:Option<String>,degraded:bool,pool:Option<Counts>,
    stats_loaded:bool,updated:Option<DateTime<Utc>>,window_seconds:Option<u64>,models:BTreeMap<String,Model>,
}
#[derive(Deserialize)]
struct Status{
    status:Option<String>,degraded:Option<bool>,pool:Option<Counts>,models:Vec<Current>,
}
#[derive(Deserialize)]
struct Current{id:String,#[serde(flatten)] slots:Slots}
#[derive(Deserialize)]
struct WindowStats{
    updated_at:Option<DateTime<Utc>>,window_seconds:Option<u64>,#[serde(alias="data")] models:Measurements,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Measurements{Map(BTreeMap<String,Stats>),List(Vec<Item>)}
#[derive(Deserialize)]
struct Item{#[serde(alias="id")] model:String,#[serde(flatten)] stats:Stats}

impl Snapshot{
    async fn read(proxy:Option<String>)->Result<Self,String>{
        let tor=proxy.is_some();
        let (state,measured)=tokio::join!(
            public_bytes("Malibu","https://api.malibu.tech/v1/status",2<<20,proxy.clone()),
            public_bytes("Malibu","https://api.malibu.tech/v1/stats/models",2<<20,proxy),
        );
        let state=state.and_then(|body|serde_json::from_slice::<Status>(&body).map_err(|_|"Unreadable Malibu pool status.".into()));
        let measured=measured.and_then(|body|serde_json::from_slice::<WindowStats>(&body).map_err(|_|"Unreadable Malibu activity.".into()));
        let mut snapshot=Self{checked:Utc::now(),tor,status:None,degraded:false,pool:None,stats_loaded:measured.is_ok(),
            updated:None,window_seconds:None,models:Default::default()};
        if measured.is_err()&&let Err(error)=&state{return Err(error.clone());}
        if let Ok(current)=state{
            snapshot.status=Some(current.status.unwrap_or_else(||"Unknown".into()));
            snapshot.degraded=current.degraded.unwrap_or(false);
            snapshot.pool=current.pool;
            for m in current.models{
                if !m.id.trim().is_empty(){snapshot.models.entry(m.id).or_default().now=Some(m.slots);}
            }
        }
        if let Ok(metrics)=measured{
            snapshot.updated=metrics.updated_at;
            snapshot.window_seconds=metrics.window_seconds;
            let rows=match metrics.models{
                Measurements::Map(map)=>map,
                Measurements::List(list)=>list.into_iter().map(|i|(i.model,i.stats)).collect(),
            };
            for(k,v)in rows{
                if !k.trim().is_empty(){snapshot.models.entry(k).or_default().recent=Some(v);}
            }
        }
        Ok(snapshot)
    }
    fn source(&self,stored:bool)->String{
        format!("{} · {} · {}",if stored{"Saved copy"}else{"Public reading"},reading_time(self.checked),if self.tor{"Tor"}else{"Direct"})
    }
    fn free(&self)->Option<u128>{
        let mut total=0;
        for row in self.models.values(){
            if let Some(now)=&row.now&&now.available!=Some(false)&&now.ready_provider_count!=Some(0){
                total+=u128::from(row.free()?);
            }
        }
        Some(total)
    }
}
fn reading_time(at:DateTime<Utc>)->String{at.with_timezone(&Local).format("%b %-d, %Y · %H:%M:%S").to_string()}
fn latency(ms:Option<f64>)->String{
    match ms{Some(n) if n>=1000.=>metric(Some(n/1000.)," s"),_=>metric(ms," ms")}
}
fn grouped(n:u128)->String{
    if let Ok(value)=usize::try_from(n)&&n<1_000_000_000_000{return number(value);}
    // Wide counters may wrap only between groups.
    let mut text=n.to_string();
    let mut at=text.len();
    while at>3{at-=3;text.insert(at,' ');}
    text
}
fn named(n:Option<u64>,single:&str,plural:&str)->String{
    n.map_or_else(||format!("— {plural}"),|n|format!("{} {}",grouped(n as u128),if n==1{single}else{plural}))
}
fn units(n:Option<u64>)->String{n.map(|n|grouped(n as u128)).unwrap_or_else(||"—".into())}
fn metric(n:Option<f64>,suffix:&str)->String{
    match n.filter(|v|*v>=0.){
        Some(v)if v>1e8=>format!("{v:.3e}{suffix}"),
        Some(v)=>format!("{v:.1}{suffix}"),
        _=>"—".into(),
    }
}
impl Model{
    fn free(&self)->Option<u64>{
        let current=self.now.as_ref()?;
        current.slots_free.filter(|&n|
            current.available!=Some(false)&&current.ready_provider_count!=Some(0)&&current.total_slots.is_none_or(|m|m>=n))
    }
    fn availability(&self)->String{
        let Some(slot)=&self.now else{return "No listing in this reading".into()};
        if slot.available==Some(false)||slot.ready_provider_count==Some(0){return "Unavailable".into();}
        let state=if slot.degraded==Some(true){"Reduced capacity · "}else{""};
        let Some(free)=self.free()else{return format!("{state}Capacity unknown")};
        format!("{state}{} free · {}",grouped(free as u128),named(slot.ready_provider_count,"ready host","ready hosts"))
    }
    fn performance(&self)->String{
        let Some(m)=&self.recent else{return "No recent measurements".into()};
        format!("{} first token · {} tokens/s · {} uptime",latency(m.ttft_p50_ms),metric(m.decode_tok_per_s_p50,""),metric(m.uptime_24h_pct,"%"))
    }
}

#[derive(Clone,Copy,PartialEq)]
enum Group{List,Open,Recent}
#[derive(Clone,Copy,PartialEq)]
enum Order{Free,First,Uptime}
struct Record{data:Arc<Snapshot>,saved:bool}
pub(super) struct Pool{
    current:Option<Record>,prior:Option<Record>,error:Option<String>,
    browse:Browse,group:Group,sort:Order,detail:Option<(String,Point<Pixels>)>,
}
impl Pool{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{current:None,prior:None,error:None,browse:Browse::new(w,cx),group:Group::List,sort:Order::Free,detail:None}
    }
    pub(super) fn in_detail(&self)->bool{self.detail.is_some()}
    fn load(&mut self,data:Arc<Snapshot>,saved:bool){
        if !self.current.as_ref().is_some_and(|r|r.data.checked==data.checked){
            self.prior=self.current.take();
        }
        if data.status.is_none()||!data.models.values().any(|m|m.now.is_some()){self.group=Group::Recent;}
        else if !data.stats_loaded||saved{self.group=Group::List;}
        self.current=Some(Record{data,saved});
        self.reset(saved);
    }
    fn reset(&mut self,saved:bool){
        self.browse.reset();self.error=None;
        if saved{self.detail=None;}
        if let Some(record)=&self.current{
            if let Some((id,at))=&mut self.detail{
                if record.data.models.contains_key(id){*at=point(px(0.),px(0.));}
                else{self.detail=None;self.error=Some("That model is missing from this reading.".into());}
            }
            if self.group==Group::Recent&&!record.data.stats_loaded{self.group=Group::List;}
            if self.group!=Group::Recent&&record.data.status.is_none(){self.group=Group::Recent;}
        }
    }
}

impl Workspace{
    pub(super) fn open_pool(&mut self,data:Arc<Snapshot>,w:&mut Window,cx:&mut Context<Self>){
        let pool=&mut self.work.providers.pool;
        pool.browse.field.update(cx,|field,cx|field.set_value("",w,cx));
        pool.load(data,true);
        self.host_tab(Malibu,View::Pool,cx);
    }
    pub(super) fn malibu_pool(&self,mut body:Div,cx:&Context<Self>)->Div{
        let p=&self.work.providers.pool;
        let busy=self.work.busy();
        let refresh=button("pool-load",if p.current.is_none(){"Read pool"}else{"Refresh"}).primary()
            .disabled(busy||self.provider_connection(cx).is_err())
            .on_click(cx.listener(|s,_,w,cx|{
                s.work.providers.pool.error=None;
                s.read_provider(w,cx,Snapshot::read,|s,result,_,_|{
                    let p=&mut s.work.providers.pool;
                    match result{Ok(data)=>p.load(Arc::new(data),false),Err(e)=>p.error=Some(e)}
                });
            }));
        let mut network=line().child(refresh);
        if let Some(current)=&p.current{
            let data=current.data.clone();
            network=network.child(button("pool-save","Save copy").disabled(self.work.providers.shelf.busy||current.saved||busy)
                .on_click(cx.listener(move|s,_,_,cx|{
                    let listed=data.models.values().filter(|m|m.now.is_some()).count();
                    let recent=data.models.values().filter(|m|m.recent.is_some()).count();
                    let title=format!("Pool · {} listed · {} recent",number(listed),number(recent));
                    s.store_copy(title,shelf::Document::Pool(data.clone()),cx);
                })));
        }
        if p.prior.is_some(){
            network=network.child(button("pool-prior","Swap readings").disabled(busy)
                .on_click(cx.listener(|s,_,_,cx|{
                    let p=&mut s.work.providers.pool;
                    std::mem::swap(&mut p.current,&mut p.prior);
                    p.reset(false);cx.notify();
                })));
        }
        let mut actions=v_flex().gap_2().child(self.public_work("api.malibu.tech",cx)).child(network);
        if let Some(e)=&p.error{actions=actions.child(caption(e.clone(),cx).text_color(cx.theme().danger));}
        if self.narrow&&let Some(entry)=&p.current&&let Some((id,_))=&p.detail&&let Some(model)=entry.data.models.get(id){
            return self.pool_detail(body,id,model,cx).child(caption(entry.data.source(entry.saved),cx)).child(actions);
        }
        body=body.child(actions);
        let Some(entry)=&p.current else{
            return body.child(panel(cx).p_3().gap_2().child(section("Malibu pool"))
                .child(caption("Check open slots and response times from Malibu’s public status and model stats. No device details, keys or prompts are sent.",cx))
                .child(line().child(self.link("pool-cloud","Cloud",Area::Cloud.at("malibu"),cx))));
        };
        let data=&entry.data;
        if let Some((id,_))=&p.detail&&let Some(model)=data.models.get(id){
            return self.pool_detail(body.child(caption(data.source(entry.saved),cx)),id,model,cx);
        }
        let mut summary=panel(cx).p_3().gap_2().child(caption(data.source(entry.saved),cx));
        if let Some(pool)=&data.pool{
            let label=if data.degraded{"Reduced service"}else{
                match data.status.as_deref(){Some("up")=>"Service online",Some("down")=>"Service offline",Some(v)=>v,None=>"Unknown"}
            };
            summary=summary.child(section(format!("{} of {} ready · {label}",units(pool.ready),named(pool.total_providers,"host","hosts"))));
            if let Some((ready,total))=pool.ready.zip(pool.total_providers).filter(|(n,t)|*t>0&&n<=t){
                summary=summary.child(Progress::new("pool-capacity").accessibility_label("Hosts ready").value(ready as f32*100./total as f32));
            }
            summary=summary.child(caption(format!("Busy {} · Degraded {} · Draining {} · Unavailable {}",
                units(pool.busy),units(pool.degraded),units(pool.draining),units(pool.unavailable)),cx));
        }else{summary=summary.child(caption("The live host count is unavailable.",cx));}
        if !data.stats_loaded{summary=summary.child(caption("Recent measurements were unavailable.",cx));}
        else if let Some(at)=data.updated{
            let period=data.window_seconds.map_or("Recent".into(),|n|format!("{:.0} h",n as f64/3600.));
            summary=summary.child(caption(format!("{period} of measurements · {}",stamp(at)),cx));
        }
        if let Some(prev)=&p.prior&&data.status.is_some()&&prev.data.status.is_some()
            &&let Some((n,other))=data.free().zip(prev.data.free()){
            let delta=n as i128-other as i128;
            let slots=if delta.abs()==1{"slot"}else{"slots"};
            let sign=if delta>=0{"+"}else{"−"};
            summary=summary.child(caption(format!("{sign}{} free {slots} compared with {}",grouped(delta.unsigned_abs()),prev.data.source(prev.saved)),cx));
        }
        let filter=select("pool-filter",&[(Group::List,"Listed"),(Group::Open,"Open slots"),(Group::Recent,"Recent")],p.group,cx,|s,g,_,_|{
            let p=&mut s.work.providers.pool;p.group=g;p.browse.reset();
        });
        let sort=select("pool-sort",&[(Order::Free,"Capacity"),(Order::First,"First token"),(Order::Uptime,"Uptime")],p.sort,cx,|s,sort,_,_|{
            let p=&mut s.work.providers.pool;p.sort=sort;p.browse.reset();
        });
        let query=p.browse.query(cx);
        let mut rows=data.models.iter().filter(|(id,m)|id.to_lowercase().contains(&query)&&match p.group{
            Group::List=>m.now.is_some(),Group::Open=>m.free().is_some_and(|n|n>0),Group::Recent=>m.recent.is_some(),
        }).collect::<Vec<_>>();
        let latency=|m:&Model|m.recent.as_ref().and_then(|r|r.ttft_p50_ms).filter(|t|*t>=0.).unwrap_or(f64::INFINITY);
        let uptime=|m:&Model|m.recent.as_ref().and_then(|r|r.uptime_24h_pct).unwrap_or(-1.);
        rows.sort_by(|(_,a),(_,b)|match p.sort{
            Order::Free=>b.free().cmp(&a.free()),Order::First=>latency(a).total_cmp(&latency(b)),Order::Uptime=>uptime(b).total_cmp(&uptime(a)),
        });
        let (tools,page)=p.browse.page(&rows,self.narrow,cx);
        body=body.child(summary).child(line().justify_between().child(filter).child(sort));
        if rows.is_empty()&&query.is_empty(){
            let message=match p.group{Group::List=>"No models listed.",Group::Open=>"No open slots in this reading.",Group::Recent=>"No recent measurements."};
            return body.child(section(message));
        }
        body=body.child(tools);
        if !rows.is_empty()&&rows.len()<=12{body=body.child(caption(count(rows.len(),"model","models"),cx));}
        for (i,&(id,m)) in page.iter().enumerate(){
            let key=id.clone();
            let info=format!("{}\n{}",m.availability(),m.performance());
            let open=button(("pool-model",i),"Details").on_click(cx.listener(move|s,_,_,cx|{
                s.work.providers.pool.detail=Some((key.clone(),s.scroll.offset()));
                s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
            }));
            body=body.child(panel(cx).child(row(middle(id,if self.narrow{36}else{74}),info,open,self.narrow,cx)));
        }
        body
    }


    fn pool_detail(&self,body:Div,id:&str,model:&Model,cx:&Context<Self>)->Div{
        let p=&self.work.providers.pool;
        let back=button("pool-back","Pool").icon(Glyph::ArrowLeft).on_click(cx.listener(|s,_,_,cx|{
            if let Some((_,point))=s.work.providers.pool.detail.take(){s.scroll.set_offset(point);}
            cx.notify();
        }));
        let key=id.to_owned();
        let plan=button("pool-plan","Plan for this ID").on_click(cx.listener(move|s,_,_,cx|s.plan_service(Malibu,key.clone(),cx)));
        let (title,full)=hosts::label_link("pool-full-id",id,self.narrow);
        let mut card=panel(cx).p_3().gap_2().child(section(title))
            .child(line().child(back).child(clipboard("pool-copy","Copy ID",id.to_owned(),cx)).children(full).child(plan))
            .child(caption(model.availability(),cx));
        if let Some(row)=&model.now{
            let counts=format!("{} · {} ready · {} · {} reported free",
                named(row.provider_count,"provider","providers"),units(row.ready_provider_count),named(row.total_slots,"slot","slots"),units(row.slots_free));
            card=card.child(caption(counts,cx));
            if let Some(tokens)=row.max_context_tokens{card=card.child(caption(format!("{} token context",grouped(tokens as u128)),cx));}
        }
        if let Some(row)=&model.recent{
            card=card.child(divider(cx)).child(section("Recent activity"))
                .child(caption(format!("{} in 24 h · {} uptime · {} cache hits",
                    named(row.sample_count_24h,"sample","samples"),metric(row.uptime_24h_pct,"%"),metric(row.cache_hit_rate_pct,"%")),cx))
                .child(caption(format!("First token · {} median · {} at the 95th percentile",
                    latency(row.ttft_p50_ms),latency(row.ttft_p95_ms)),cx))
                .child(caption(format!("Median throughput · {} tokens/s",metric(row.decode_tok_per_s_p50,"")),cx));
        }
        if let Some(prev)=&p.prior{
            card=card.child(divider(cx)).child(section("Compare readings")).child(caption(prev.data.source(prev.saved),cx));
            if let Some(other)=prev.data.models.get(id){
                card=card.child(caption(other.availability(),cx)).child(caption(other.performance(),cx));
            }else{card=card.child(caption("Missing from this reading.",cx));}
        }
        body.child(card.child(caption("A dash means no measurement. Recent activity does not guarantee an open slot.",cx)))
    }
}

