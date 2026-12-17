use super::*;
use std::{collections::{BTreeMap,HashSet,HashMap}};

#[derive(Clone,Deserialize,Serialize,PartialEq)]
#[serde(rename_all="camelCase")]
struct Unit{min_usd:Option<f64>,max_usd:Option<f64>}

#[derive(Clone,Deserialize,Serialize)]
#[serde(rename_all="camelCase")]
struct Offer{
    id:String,peer_id:String,provider:String,service:String,seller_address:String,
    seller_name:Option<String>,service_display_name:Option<String>,region:Option<String>,
    categories:Vec<String>,protocols:Vec<String>,
    input_usd_per_million:Option<f64>,output_usd_per_million:Option<f64>,cached_input_usd_per_million:Option<f64>,
    has_priced_units:bool,unit_prices:Option<BTreeMap<String,Unit>>,
    max_concurrency:Option<u64>,current_load:Option<u64>,
    last_seen_at_ms:Option<i64>,seller_on_chain_reputation_score:Option<f64>,
    #[serde(skip)] words:String,
}

fn meaningful(t:&Option<String>)->Option<&str>{
    t.as_deref().map(str::trim).filter(|s|!s.is_empty()&&*s!="unknown")
}
impl Offer{
    fn same(&self,r:&Self)->bool{
        self.id==r.id&&self.peer_id==r.peer_id&&self.seller_address==r.seller_address&&self.provider==r.provider&&self.service==r.service
    }
    fn same_price(&self,r:&Self)->bool{
        self.input_usd_per_million==r.input_usd_per_million&&self.output_usd_per_million==r.output_usd_per_million&&
        self.cached_input_usd_per_million==r.cached_input_usd_per_million&&self.has_priced_units==r.has_priced_units&&self.unit_prices==r.unit_prices
    }
    fn units(&self)->bool{
        self.has_priced_units||self.unit_prices.iter().any(|p|p.values().any(|u|u.max_usd.is_some()||u.min_usd.is_some()))
    }
    fn name(&self)->&str{meaningful(&self.service_display_name).unwrap_or(&self.service)}
    fn seller(&self)->&str{meaningful(&self.seller_name).unwrap_or(&self.seller_address)}
    fn spare(&self)->Option<u64>{Some(self.max_concurrency?.saturating_sub(self.current_load?))}
    fn free(&self)->bool{
        !self.units()&&self.input_usd_per_million==Some(0.)&&self.output_usd_per_million==Some(0.)&&self.cached_input_usd_per_million.unwrap_or_default()==0.
    }
    fn estimate(&self,size:Option<(u32,u32)>)->Option<f64>{
        let (a,b)=size?;
        let (i,o)=self.input_usd_per_million.zip(self.output_usd_per_million)?;
        if self.units()||i<0.||o<0.{return None;}
        let cost=(i*a as f64+o*b as f64)/1e6;
        cost.is_finite().then_some(cost)
    }
    fn cost(&self,size:Option<(u32,u32)>)->String{
        if self.units(){"Per item".into()}else{self.estimate(size).map_or("No estimate".into(),dollars)}
    }
    fn caption(&self)->String{
        let mut text=format!("{} · {}",middle(&self.seller_address,10),self.seller());
        if let Some(region)=meaningful(&self.region){text.push_str(&format!(" · {region}"));}
        text
    }
}

struct Snapshot{
    offers:Arc<Vec<Offer>>,time:DateTime<Utc>,models:usize,sellers:usize,skipped:usize,live:bool,
}
impl Snapshot{
    fn parse(bytes:&[u8])->Result<Self,String>{
        #[derive(Deserialize)]
        #[serde(rename_all="camelCase")]
        struct Raw{updated_at:i64,offerings:Vec<serde_json::Value>,status:Option<String>}
        let data:Raw=serde_json::from_slice(bytes).map_err(|_|"Antscan didn’t return a marketplace snapshot.")?;
        let time=DateTime::from_timestamp_millis(data.updated_at).filter(|_|data.updated_at>0).ok_or("Missing market timestamp.")?;
        let total=data.offerings.len();
        let mut ids=HashSet::new();
        let mut models=HashSet::new();
        let mut sellers=HashSet::new();
        let mut rows=Vec::new();
        for item in data.offerings.into_iter().take(5000){
            let Ok(mut r)=serde_json::from_value::<Offer>(item)else{continue};
            if [&r.id,&r.service,&r.seller_address,&r.provider,&r.peer_id].into_iter().any(|v|v.trim().is_empty())||!ids.insert(r.id.clone()){continue;}
            models.insert(r.service.clone());sellers.insert(r.seller_address.clone());
            r.words=[r.name(),&r.service,r.seller(),&r.provider,&r.peer_id,&r.seller_address,
                meaningful(&r.region).unwrap_or(""),&r.protocols.join(" "),&r.categories.join(" ")].join(" ").to_lowercase();
            rows.push(r);
        }
        if total>0&&rows.is_empty(){return Err("The listings couldn’t be read. Try refreshing.".into());}
        Ok(Self{time,live:data.status.as_deref()==Some("live"),skipped:total-rows.len(),offers:Arc::new(rows),models:models.len(),sellers:sellers.len()})
    }
}

async fn fetch(proxy:Option<String>)->Result<Snapshot,String>{
    const LIMIT:usize=8<<20;
    let data=public_bytes("Antscan","https://antscan.co/api/marketplace?limit=5000",LIMIT,proxy).await?;
    Snapshot::parse(&data)
}

#[derive(Clone,Serialize,Deserialize)]
struct Pinned{offer:Offer,time:DateTime<Utc>}

#[derive(Clone,Serialize,Deserialize)]
pub(super) struct Comparison{pins:Vec<Pinned>,size:(u32,u32)}

#[derive(Clone,Copy,PartialEq)]
enum Group{Offers,Models,Sellers}
#[derive(Clone,Copy,PartialEq)]
enum Sort{Price,Capacity,Name}
#[derive(Clone,Copy,PartialEq)]
enum Tab{Market,Compare,Use,Colony,Serve}

pub(super) struct Market{
    book:Option<Snapshot>,error:Option<String>,
    tab:Tab,group:Group,sort:Sort,free:bool,focus:Option<(Group,String)>,
    pins:Vec<Pinned>,selected:Option<Pinned>,
    input:Entity<InputState>,output:Entity<InputState>,filter:Entity<InputState>,
    rows:Arc<Vec<(usize,usize)>>,list:UniformListScrollHandle,
}
impl Market{
    pub(super) fn host(&mut self,colony:bool){self.tab=if colony{Tab::Colony}else{Tab::Serve};}
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let input=field("2000","Input",w,cx);
        let output=field("500","Output",w,cx);
        let filter=filter_field("Model, seller, address or capability",w,cx);
        for control in [&input,&output,&filter]{
            cx.subscribe(control,|s,_,e,cx|if matches!(e,InputEvent::Change){s.work.providers.market.filter_rows(cx);cx.notify();}).detach();
        }
        Self{book:None,error:None,tab:Tab::Market,group:Group::Offers,sort:Sort::Price,free:false,focus:None,pins:vec![],selected:None,input,output,filter,rows:Arc::default(),list:Default::default()}
    }
    pub(super) fn open(&mut self,saved:&Comparison,w:&mut Window,cx:&mut Context<Workspace>){
        self.input.update(cx,|f,cx|f.set_value(saved.size.0.to_string(),w,cx));
        self.output.update(cx,|f,cx|f.set_value(saved.size.1.to_string(),w,cx));
        self.pins=saved.pins.clone();self.selected=None;self.tab=Tab::Compare;
        self.filter_rows(cx);
    }
    fn size(&self,cx:&App)->Option<(u32,u32)>{
        let get=|f:&Entity<InputState>|f.read(cx).value().trim().parse::<u32>().ok();
        let pair=(get(&self.input)?,get(&self.output)?);
        (pair!=(0,0)).then_some(pair)
    }
    fn filter_rows(&mut self,cx:&App){
        let Some(snapshot)=&self.book else{return};
        let query=self.filter.read(cx).value().to_lowercase();
        let terms=query.split_whitespace().collect::<Vec<_>>();
        let size=self.size(cx);
        let offers=&snapshot.offers;
        let mut rows:Vec<_>=offers.iter().enumerate().filter(|(_,o)|
            self.focus.as_ref().is_none_or(|(g,key)|if *g==Group::Models{o.service==*key}else{o.seller_address==*key})
            &&(!self.free||o.free())&&terms.iter().all(|k|o.words.contains(k))).map(|(i,_)|(i,1usize)).collect();
        let cost=|r:&Offer|r.estimate(size).unwrap_or(f64::INFINITY);
        rows.sort_by(|(a,_),(b,_)|{
            let (l,r)=(&offers[*a],&offers[*b]);
            match self.sort{
                Sort::Price=>cost(l).total_cmp(&cost(r)),
                Sort::Capacity=>r.spare().cmp(&l.spare()),
                Sort::Name if self.group==Group::Sellers=>l.seller().cmp(r.seller()),
                Sort::Name=>l.name().cmp(r.name()),
            }.then_with(||l.id.cmp(&r.id))
        });
        if self.group!=Group::Offers{
            let mut groups=HashMap::<&str,usize>::new();
            for (i,_) in &rows{
                let o=&offers[*i];
                *groups.entry(if self.group==Group::Models{&o.service}else{&o.seller_address}).or_default()+=1;
            }
            rows.retain_mut(|(i,n)|{
                let o=&offers[*i];
                let key=if self.group==Group::Models{&o.service}else{&o.seller_address};
                if let Some(count)=groups.remove(key.as_str()){*n=count;true}else{false}
            });
        }
        self.rows=Arc::new(rows);
        self.list=Default::default();
    }
    fn pin(&mut self,value:Pinned){
        if let Some(i)=self.pins.iter().position(|p|p.offer.same(&value.offer)){self.pins.remove(i);}
        else if self.pins.len()<3{self.pins.push(value);}
    }
    fn latest(&self,pin:&Pinned)->Option<&Offer>{
        self.book.as_ref()?.offers.iter().find(|o|o.same(&pin.offer))
    }
}


impl Workspace{
    fn ant_tab(&mut self,tab:Tab,cx:&mut Context<Self>){
        self.work.stop();
        self.work.providers.proxy=None;
        self.work.providers.market.tab=tab;
        self.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
    }
    pub(super) fn antseed(&self,body:Div,cx:&Context<Self>)->Div{
        use Tab::*;
        let m=&self.work.providers.market;
        let tabs=select("ant-tab",&[(Market,"Network"),(Compare,"Compare"),(Use,"Use"),(Colony,"Colony"),(Serve,"Serve")],
            m.tab,cx,|s,t,_,cx|s.ant_tab(t,cx));
        let mut body=body.child(line().justify_between().child(tabs)
            .when(!m.pins.is_empty(),|v|v.child(caption(format!("{} of 3 pinned",m.pins.len()),cx))));
        if matches!(m.tab,Colony|Serve){return self.host_workspace(if m.tab==Colony{hosts::Role::Colony}else{hosts::Role::Serve},body,cx);}
        if m.tab==Market{
            let refresh=button("ant-fetch",if m.book.is_none(){"Get offers"}else{"Refresh"}).primary()
                .disabled(self.work.busy()||self.provider_connection(cx).is_err())
                .on_click(cx.listener(|s,_,w,cx|{
                    s.work.providers.market.error=None;
                    s.read_provider(w,cx,fetch,|s,result,_,cx|{
                        let market=&mut s.work.providers.market;
                        match result{
                            Ok(snapshot)=>{market.book=Some(snapshot);market.filter_rows(cx);}
                            Err(error)=>market.error=Some(error),
                        }
                    });
                }));
            body=body.child(line().justify_between().child(self.public_work("antscan.co",cx)).child(refresh));
            if let Some(error)=&m.error{body=body.child(caption(error.clone(),cx).text_color(cx.theme().danger));}
            if let Some(snap)=&m.book{
                let mut detail=format!("{} · {} · {} · {}",count(snap.offers.len(),"offer","offers"),count(snap.models,"model","models"),count(snap.sellers,"seller","sellers"),stamp(snap.time));
                if snap.offers.is_empty(){
                    return body.child(panel(cx).p_4().gap_2().child(section("No offers on the network"))
                        .child(caption(format!("Antscan returned an empty list at {}. Try again later.",stamp(snap.time)),cx)));
                }
                if !snap.live{detail.push_str(" · Earlier snapshot");}
                if snap.skipped>0{detail.push_str(&format!(" · {} skipped",number(snap.skipped)));}
                body=body.child(caption(detail,cx));
            }else{
                return body.child(panel(cx).p_4().gap_2().child(section("Compare the same job across sellers"))
                    .child(caption("Get the public list, filter it here and pin up to three offers. Your search and token counts stay on this device.",cx))
                    .child(caption(if m.free{"Free only is selected. Get offers to see listings with no advertised charges."}else{"No account or prompt is needed to compare offers."},cx)));
            }
        }
        let batch=if m.tab==Use{m.selected.as_slice()}else{m.pins.as_slice()};
        if m.tab!=Market&&batch.is_empty(){
            return body.child(panel(cx).child(row(if m.tab==Use{"Review a route"}else{"No pinned offers"},
                if m.tab==Use{"Open an offer to review the seller and rate."}else{"Pin up to three offers to compare the same job."},
                line().child(self.ant_return(cx)).when(m.tab==Use,|v|v.child(button("ant-browse-free","Free offers")
                    .on_click(cx.listener(|s,_,_,cx|{
                        let m=&mut s.work.providers.market;
                        m.free=true;m.focus=None;m.group=Group::Offers;m.filter_rows(cx);
                        s.ant_tab(Tab::Market,cx);
                    })))),self.narrow,cx)));
        }
        let size=m.size(cx);
        let fields=line().w_full().child(number_field("ant-input","Input tokens",&m.input,cx)).child(number_field("ant-output","Output tokens",&m.output,cx));
        let mut box_=panel(cx).p_3().gap_2();
        if m.tab==Market{
            let search=div().min_w_0().when_else(self.narrow,|v|v.w_full(),|v|v.flex_1()).child(self.page_search("ant-query",&m.filter,"Search offers"));
            let top=if self.narrow{v_flex()}else{h_flex()};
            box_=box_.child(top.gap_3().items_end().child(search).child(div().when_else(self.narrow,|v|v.w_full(),|v|v.w(px(246.))).child(fields)));
            let groups=select("ant-group",&[(Group::Offers,"Offers"),(Group::Models,"Models"),(Group::Sellers,"Sellers")],
                m.group,cx,|s,g,_,cx|{let m=&mut s.work.providers.market;m.group=g;m.focus=None;m.filter_rows(cx);});
            let sorts=select("ant-sort",&[(Sort::Price,"Job cost"),(Sort::Capacity,"Capacity"),(Sort::Name,"Name")],
                m.sort,cx,|s,t,_,cx|{let m=&mut s.work.providers.market;m.sort=t;m.filter_rows(cx);});
            let free=button("ant-free","Free only").when(m.free,|b|b.icon(Glyph::Check)).on_click(cx.listener(|s,_,_,cx|{
                let m=&mut s.work.providers.market;m.free=!m.free;m.filter_rows(cx);cx.notify();
            }));
            box_=box_.child(line().justify_between().child(groups).child(sorts).child(free));
            if let Some((_,key))=&m.focus{
                box_=box_.child(line().child(caption(middle(key,26),cx).min_w_0().max_w_full()).child(button("ant-show-all","Show all")
                    .on_click(cx.listener(|s,_,_,cx|{
                        let m=&mut s.work.providers.market;m.focus=None;m.filter_rows(cx);cx.notify();
                    }))));
            }
        }else{box_=box_.child(fields);}
        let note=if size.is_none(){"Enter whole token counts. At least one must be positive."}
            else{"Estimates use advertised, uncached rates. Per-item charges are shown separately."};
        body=body.child(box_.child(caption(note,cx).when(size.is_none(),|v|v.text_color(cx.theme().danger))));
        if m.tab==Market{
            if m.rows.is_empty(){
                return body.child(line().child(caption("No matches. Try fewer terms or include paid offers.",cx))
                    .child(button("ant-clear","Clear filters").on_click(cx.listener(|s,_,w,cx|{
                        let m=&mut s.work.providers.market;m.free=false;m.focus=None;
                        m.filter.update(cx,|v,cx|v.set_value("",w,cx));m.filter_rows(cx);cx.notify();
                    }))));
            }
            return body.child(self.ant_rows(cx));
        }
        if m.tab==Compare{
            let save=button("save-offers","Save copy").primary().disabled(size.is_none()||self.work.providers.shelf.busy)
                .on_click(cx.listener(|s,_,_,cx|{
                    let market=&s.work.providers.market;
                    if let Some(size)=market.size(cx){
                        let label=format!("{} · {}",count(market.pins.len(),"offer","offers"),market.pins.iter().map(|p|format!("{} ({})",brief(p.offer.name(),20),brief(p.offer.seller(),14))).collect::<Vec<_>>().join(" / "));
                        let copy=Comparison{pins:market.pins.clone(),size};
                        s.store_copy(label,shelf::Document::Offers(copy),cx);
                    }
                }));
            let review=button("ant-chat","Ask locally").disabled(size.is_none()).on_click(cx.listener(|s,_,w,cx|{
                let m=&s.work.providers.market;
                if let Some((a,b))=m.size(cx){
                    let mut prompt=format!("Compare these seller quotes for {a} input and {b} output tokens. Explain cost and capacity trade-offs. Treat missing rates and per-item charges as unknown. No reservation or purchase.\n");
                    for (i,p) in m.pins.iter().enumerate(){
                        let o=&p.offer;
                        let spare=o.spare().map_or("unknown".into(),|v|v.to_string());
                        prompt.push_str(&format!("\nOffer {}. {} in, {} out per million. Job estimate {}. Open slots {spare}.",i+1,rate(o.input_usd_per_million),rate(o.output_usd_per_million),o.cost(Some((a,b)))));
                    }
                    s.isolated_chat("Antseed · Compare".into(),prompt,w,cx);
                }
            }));
            body=body.child(line().child(save).child(review).child(self.ant_return(cx)));
        }
        for (i,pin) in batch.iter().enumerate(){
            body=body.child(self.ant_offer(i,pin,cx));
        }
        if m.tab==Use{
            if let Some(pin)=&m.selected{
                let id=pin.offer.service.clone();
                let compare=button("ant-plan-service","Plan to serve").on_click(cx.listener(move|s,_,_,cx|{
                    s.ant_tab(Serve,cx);
                    s.plan_service(hosts::Role::Serve,id.clone(),cx);
                }));
                body=body.child(line().child(compare));
            }
            let r=crate::cloud::Route::Antseed;
            let d=self.desk.read(cx);
            body=body.child(panel(cx).child(row("Buyer connection",d.connection_issue(r).unwrap_or("Check the buyer configuration in Cloud."),
                self.link("ant-cloud","Cloud",Area::Cloud.at(r.as_str()),cx),self.narrow,cx))
                .child(divider(cx)).child(row("Direct peer connection","No prompt sent. A seller may read prompts. Peer traffic does not use Tor.",self.ant_return(cx),self.narrow,cx)));
        }
        body
    }
    fn ant_return(&self,cx:&Context<Self>)->Button{
        button("ant-return","Network").icon(chevron(false,cx)).on_click(cx.listener(|s,_,_,cx|s.ant_tab(Tab::Market,cx)))
    }
    fn ant_rows(&self,cx:&Context<Self>)->Div{
        let m=&self.work.providers.market;
        let Some(snap)=&m.book else{return div()};
        let group=m.group;
        let rows=m.rows.clone();
        let offers=snap.offers.clone();
        let pins=m.pins.clone();
        let narrow=self.narrow;
        let sort=m.sort;
        let size=m.size(cx);
        let time=snap.time;
        let h=if narrow{8.0}else{4.4};
        let n=rows.len();
        let weak=cx.weak_entity();
        let list=uniform_list("ant-market",n,move|range,_,cx|{
            range.map(|i|{
                let (ix,n)=rows[i];
                let row=&offers[ix];
                let target=weak.clone();
                let value=Pinned{offer:row.clone(),time};
                let mut actions=line();
                if group==Group::Offers{
                    let link=target.clone();
                    let pin=value.clone();
                    let pinned=pins.iter().any(|p|p.offer.same(row));
                    actions=actions.child(button(("ant-pin",i),if pinned{"Unpin"}else{"Pin"})
                        .disabled(!pinned&&pins.len()==3).on_click(move|_,_,cx|{
                            let _=link.update(cx,|s,cx|{s.work.providers.market.pin(pin.clone());cx.notify();});
                        }));
                }
                actions=actions.child(button(("ant-open",i),if group==Group::Offers{"Review"}else{"Offers"})
                    .on_click(move|_,_,cx|{
                        let _=target.update(cx,|s,cx|{
                            let m=&mut s.work.providers.market;
                            if group==Group::Offers{m.selected=Some(value.clone());s.ant_tab(Tab::Use,cx);}
                            else{
                                m.focus=Some((group,if group==Group::Models{value.offer.service.clone()}else{value.offer.seller_address.clone()}));
                                m.group=Group::Offers;m.filter_rows(cx);cx.notify();
                            }
                        });
                    }));
                let name=if group==Group::Sellers{row.seller()}else{row.name()};
                let detail=match group{
                    Group::Offers=>row.caption(),
                    Group::Models=>format!("{} · {}",count(n,"offer","offers"),row.service),
                    Group::Sellers=>format!("{} · {}",count(n,"offer","offers"),middle(&row.seller_address,16)),
                };
                let value=if sort==Sort::Capacity{
                    row.spare().map_or("No data".into(),|v|format!("{} open",number(v as usize)))
                }else{row.cost(size)};
                let box_=if narrow{v_flex().items_start()}else{h_flex().items_center()};
                box_.w_full().min_w_0().gap_1().h(rems(h)).overflow_hidden().justify_center().px_3()
                    .border_b_1().border_color(cx.theme().border)
                    .child(v_flex().min_w_0().when_else(narrow,|v|v.w_full(),|v|v.flex_1()).gap_1()
                        .child(section(name.to_owned()).truncate())
                        .when_else(narrow,|v|v.child(caption(value.clone(),cx).truncate()).child(caption(detail.clone(),cx).truncate()),
                            |v|v.child(caption(format!("{value} · {detail}"),cx).truncate())))
                    .child(actions)
            }).collect()
        }).track_scroll(&m.list).w_full().h(rems(h*n.min(7) as f32)).flex_shrink_0();
        let mut text=count(n,"match","matches");
        if group!=Group::Offers{text.push_str(" · Showing the first match in each group");}
        panel(cx).overflow_hidden().child(caption(text,cx).px_3().pt_2()).child(list)
    }


    fn ant_offer(&self,i:usize,pin:&Pinned,cx:&Context<Self>)->Div{
        let m=&self.work.providers.market;
        let o=&pin.offer;
        let cost=o.cost(m.size(cx));
        let time=stamp(pin.time);
        let mut card=panel(cx).p_4().gap_2().when_else(self.narrow,|c|c.child(section(o.name().to_owned())).child(section(cost.clone())),
            |c|c.child(section(format!("{cost} · {}",o.name()))))
            .child(caption(format!("{}\n{} · {time}",o.service,o.caption()),cx));
        let next=m.latest(pin);
        match (&m.book,next){
            (None,_)=>card=card.child(caption("Saved price. Refresh the network to compare it with current prices.",cx)),
            (_,None)=>card=card.child(caption("Missing in the latest list. This is the earlier offer.",cx).text_color(cx.theme().danger)),
            (Some(book),_) if book.time<pin.time=>card=card.child(caption("This saved offer is newer than the loaded market.",cx)),
            (Some(book),Some(current)) if book.time!=pin.time||!current.same_price(o)=>{
                let new=Pinned{offer:current.clone(),time:book.time};
                let text=if current.same_price(o){"Same advertised rate".into()}
                    else{format!("Price changed · {}",current.cost(m.size(cx)))};
                card=card.child(line().child(caption(text,cx).min_w_0().max_w_full())
                    .child(button(("ant-update",i),"Use latest").on_click(cx.listener(move|s,_,_,cx|{
                        let m=&mut s.work.providers.market;
                        if m.tab==Tab::Use{m.selected=Some(new.clone());}
                        if let Some(pin)=m.pins.iter_mut().find(|p|p.offer.same(&new.offer)){*pin=new.clone();}
                        cx.notify();
                    }))));
            }
            _=>{}
        }
        let prices=format!("{} in · {} out · {} cached per million tokens",rate(o.input_usd_per_million),rate(o.output_usd_per_million),rate(o.cached_input_usd_per_million));
        card=card.child(caption(prices,cx));
        if o.units(){
            let mut shown=0;
            for (unit,rate_) in o.unit_prices.iter().flatten().filter(|(_,p)|p.min_usd.is_some()||p.max_usd.is_some()).take(16){
                shown+=1;
                let range=if rate_.min_usd==rate_.max_usd{rate(rate_.min_usd)}
                    else{format!("{} – {}",rate(rate_.min_usd),rate(rate_.max_usd))};
                card=card.child(caption(format!("{} · {range}",unit.replace('_'," ")),cx));
            }
            if shown==0{card=card.child(caption("Item price unavailable.",cx));}
        }
        let pinned=m.pins.iter().any(|p|p.offer.same(o));
        let p=pin.clone();
        let mut actions=line().child(button(("ant-compare-pin",i),if pinned{"Unpin"}else{"Pin"}).disabled(!pinned&&m.pins.len()==3)
            .on_click(cx.listener(move|s,_,_,cx|{s.work.providers.market.pin(p.clone());cx.notify();})));
        if m.tab==Tab::Compare{
            let details=pin.clone();
            actions=actions.child(button(("ant-review",i),"Review").on_click(cx.listener(move|s,_,_,cx|{
                s.work.providers.market.selected=Some(details.clone());s.ant_tab(Tab::Use,cx);
            })));
        }else{
            let mut facts=vec![format!("Seller · {}",o.seller_address),format!("Provider · {}",o.provider)];
            if let Some((used,max))=o.current_load.zip(o.max_concurrency){facts.push(format!("In use · {} of {} slots",number(used as usize),number(max as usize)));}
            if let Some(v)=o.seller_on_chain_reputation_score{facts.push(format!("Reported reputation · {v}"));}
            if let Some(t)=o.last_seen_at_ms.filter(|v|*v>0).and_then(DateTime::from_timestamp_millis){facts.push(format!("Last seen · {}",stamp(t)));}
            if !o.categories.is_empty(){facts.push(format!("Offers · {}",o.categories.join(", ")));}
            if !o.protocols.is_empty(){facts.push(format!("Protocols · {}",o.protocols.join(", ")));}
            let route=format!("{}@{}",o.peer_id,o.service);
            facts.push(format!("Route · {route}"));
            card=card.child(divider(cx)).child(self.text_sections("ant-facts",&facts.join("\n"),cx));
            actions=actions.child(clipboard("ant-route","Copy route",route,cx));
        }
        card.child(actions)
    }
}
