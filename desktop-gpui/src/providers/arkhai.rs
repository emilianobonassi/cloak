//! Estimate a machine rental and compare user-supplied observations.
//! A plan contains no account, approval, transaction or raw device log.
use super::*;
use cloak_core::{arkhai::{self as api,ArkhaiGpu as Gpu,LiveOrderbookSnapshot as Book},
    spend_guard::parse_usd_to_micro,privacy_shield::PrivacyShieldPolicy,jcs::sha256_prefixed_jcs};
use gpui_kit::component::input::{Textarea,TextareaState};

#[derive(Clone,Copy,PartialEq)]
enum Tab{Plan,Registry,Quotes,Review}

#[derive(Serialize,Deserialize,Clone)]
struct Quote{
    reference:String,gpu:Gpu,count:u32,hours:u32,rate:u64,fees:u64,
    source:String,review_by:Option<String>,notes:Vec<String>,
}
impl Quote{
    fn total(&self)->Option<u64>{api::checked_escrow_total_cents(self.rate,u64::from(self.hours),self.fees).ok().map(|v|v.0)}
    fn specs(&self)->String{format!("{} × {} · {} h",self.count,self.gpu.as_str(),number(self.hours as usize))}
    fn line(&self)->String{
        let price=self.total().map_or("Unknown total".into(),cash);
        format!("{} · {} · {}",price,self.specs(),self.reference)
    }
    fn detail(&self)->String{
        format!("{} per machine hour + {} fees",cash(self.rate),cash(self.fees))
    }
    fn from_row(row:api::ExtractedQuoteRow)->Option<Self>{
        let parts=row.canonical_line.split('|').map(str::trim).collect::<Vec<_>>();
        let [_,_,count,hours,_,rate,fees,expiry]=parts.as_slice()else{return None;};
        let notes=row.warnings.into_iter().map(|warning|{
            if warning.starts_with("Preemption"){"The seller hasn’t confirmed uninterrupted use.".into()}
            else if warning.starts_with("Fees unstated"){"No fees stated. The estimate uses zero.".into()}
            else if warning.starts_with("Auto-renewal"){"Check automatic renewal terms.".into()}
            else if warning.starts_with("Egress"){"Check storage and transfer costs.".into()}
            else{warning}
        }).collect();
        let quote=Quote{reference:row.reference,gpu:row.gpu,count:count.parse().ok()?,hours:hours.parse().ok()?,
            rate:cents(rate)?,fees:cents(fees)?,source:"Pasted quote".into(),review_by:Some(expiry.to_string()),notes};
        (quote.total()==Some(row.total_cents)).then_some(quote)
    }
}

#[derive(Serialize,Deserialize,Clone)]
struct Inspection{
    checked:DateTime<Utc>,rows:usize,matches:usize,notes:Vec<String>,hash:String,passed:bool,
}
#[derive(Serialize,Deserialize,Clone,Copy,Default)]
struct Workload{memory:Option<u32>,weights:bool,dedicated:bool}

impl Workload{
    fn explain(&self,q:&Quote)->String{
        let mut parts=Vec::new();
        if let Some(need)=self.memory{
            let gb=q.gpu.expected_min_vram_gb();
            let bytes=u64::from(need)<<30;
            let per_gpu=u64::from(gb)*1_000_000_000;
            let gib=per_gpu as f64/(1_u64<<30) as f64;
            let verdict=if bytes<=per_gpu{"fits on one GPU before overhead"}
                else if bytes.div_ceil(per_gpu)<=u64::from(q.count){"requires splitting across GPUs"}
                else if q.count==1{"exceeds this estimate"}
                else{"exceeds the combined estimate"};
            parts.push(format!("Assuming {gb} GB ({gib:.1} GiB) per GPU, {need} GiB {verdict}. Confirm VRAM and overhead."));
        }
        if self.dedicated{parts.push("Confirm exclusive access to the machine.".into());}
        if self.weights{parts.push("Verify who can access the weights.".into());}
        parts.join(" ")
    }
}

#[derive(Serialize,Deserialize,Clone)]
pub(super) struct Plan{
    #[serde(default)] workload:Workload,
    quote:Quote,checked:DateTime<Utc>,limit:Option<u64>,revenue:Option<u64>,inspection:Option<Inspection>,
}

fn cash(c:u64)->String{format!("${}.{:02}",number((c/100) as usize),c%100)}
fn cents(raw:&str)->Option<u64>{
    if raw.contains(',')||!raw.bytes().any(|c|c.is_ascii_digit()){return None;}
    let n=parse_usd_to_micro(raw)?;
    (n%10_000==0).then_some(n/10_000)
}
fn integer(f:&Entity<InputState>,max:u32,cx:&App)->Option<u32>{
    f.read(cx).value().trim().parse::<u32>().ok().filter(|x|(1..=max).contains(x))
}
fn optional_cash(field:&Entity<InputState>,cx:&App)->Option<Option<u64>>{
    let text=field.read(cx).value();
    if text.trim().is_empty(){Some(None)}else{cents(&text).filter(|n|*n>0).map(Some)}
}

pub(super) struct Arkhai{
    tab:Tab,gpu:Gpu,gpus:Entity<InputState>,hours:Entity<InputState>,vram:Entity<InputState>,weights:bool,dedicated:bool,
    rate:Entity<InputState>,fees:Entity<InputState>,limit:Entity<InputState>,revenue:Entity<InputState>,
    quotes:Entity<TextareaState>,private:Entity<InputState>,pasted:Option<Result<Vec<Quote>,String>>,
    book:Option<Book>,error:Option<String>,browse:Browse,
    plan:Option<Arc<Plan>>,report:Entity<TextareaState>,editing:bool,review:Option<String>,
}
impl Arkhai{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let quotes=cx.new(|cx|TextareaState::new(w,cx).auto_grow(4,12).placeholder("Quotes"));
        let report=cx.new(|cx|TextareaState::new(w,cx).auto_grow(3,10).placeholder("GPU report"));
        let private=field("","Private terms",w,cx);
        let gpus=field("1","GPUs",w,cx);
        let hours=field("4","Hours",w,cx);
        for f in [&private,&gpus,&hours]{
            cx.subscribe(f,|s,_,e,cx|if matches!(e,InputEvent::Change){s.work.providers.arkhai.pasted=None;cx.notify();}).detach();
        }
        cx.subscribe(&quotes,|s,_,e,cx|if matches!(e,InputEvent::Change){s.work.providers.arkhai.pasted=None;cx.notify();}).detach();
        cx.subscribe(&report,|s,_,e,cx|if matches!(e,InputEvent::Change){
            let state=&mut s.work.providers.arkhai;
            state.review=None;
            state.editing|=!state.report.read(cx).value().is_empty();
            if state.editing&&let Some(plan)=&mut state.plan{Arc::make_mut(plan).inspection=None;}
            cx.notify();
        }).detach();
        Self{tab:Tab::Plan,gpu:Gpu::H100,gpus,hours,weights:false,dedicated:false,vram:field("","Optional",w,cx),rate:field("","USD",w,cx),
            fees:field("0","USD",w,cx),limit:field("","Optional",w,cx),revenue:field("","Optional",w,cx),
            quotes,private,pasted:None,book:None,error:None,browse:Browse::new(w,cx),plan:None,report,editing:false,review:None}
    }
    pub(super) fn open(&mut self,plan:Arc<Plan>,w:&mut Window,cx:&mut Context<Workspace>){
        self.plan=Some(plan);self.tab=Tab::Review;self.review=None;self.editing=false;
        self.report.update(cx,|v,cx|v.set_value("",w,cx));
    }
    fn workload(&self,cx:&App)->Workload{
        Workload{memory:integer(&self.vram,9999,cx),weights:self.weights,dedicated:self.dedicated}
    }
    fn budgets(&self,cx:&App)->Option<(Option<u64>,Option<u64>)>{
        Some((optional_cash(&self.limit,cx)?,optional_cash(&self.revenue,cx)?))
    }
    fn parse(&self,cx:&App)->Result<Vec<Quote>,String>{
        let count=integer(&self.gpus,999,cx).ok_or("Choose 1 to 999 GPUs.")?;
        let hours=integer(&self.hours,9_999,cx).ok_or("Choose 1 to 9,999 hours.")?;
        let terms=PrivacyShieldPolicy::parse_private_terms(&self.private.read(cx).value());
        let reply=api::extract_and_scrub_quotes(&self.quotes.read(cx).value(),self.gpu,count,hours,Utc::now(),&terms,&[])
            .map_err(|_|"Paste up to 16 KiB of quotes.")?;
        if reply.injection_flagged{return Err("This paste includes instructions. Copy only the pricing lines.".into());}
        if reply.disclosure_blocked||!reply.disclosure_findings.is_empty(){return Err("Remove private terms, personal details or sensitive information first.".into());}
        let offers:Vec<_>=reply.rows.into_iter().filter_map(Quote::from_row).collect();
        if offers.is_empty(){return Err("No whole-machine rates found. Include a dollar amount followed by /hour.".into());}
        Ok(offers)
    }

    fn inspect(&mut self,cx:&App){
        let Some(plan)=self.plan.as_mut()else{return};
        let raw=self.report.read(cx).value();
        let q=&plan.quote;
        let now=Utc::now();
        let mut rows=0;
        let mut matches=0;
        let mut notes=Vec::new();
        let mut unknown_ecc=0;
        for line in raw.lines().map(str::trim).filter(|l|!l.is_empty()){
            rows+=1;
            let info=api::HardwareProbeInput{raw_text:Some(line.to_string()),..Default::default()};
            let report=api::evaluate_hardware_probe(q.gpu,1,&info,now);
            if report.ecc_enabled.is_none(){unknown_ecc+=1;}
            if report.passed{matches+=1;}
            else if notes.len()<8{
                let issue=if !report.delivered_gpu.to_uppercase().contains(q.gpu.as_str()){"different or missing model".into()}
                    else if report.delivered_vram_gb<report.promised_min_vram_gb{format!("{} GB supplied",report.delivered_vram_gb)}
                    else{"ECC reported off".into()};
                notes.push(format!("Line {rows} · {issue}"));
            }
        }
        let target=q.count as usize;
        if target!=rows{notes.push(format!("Expected {target} GPU rows, received {rows}."));}
        if unknown_ecc>0{notes.push(format!("Memory error correction wasn’t specified on {}.",count(unknown_ecc,"row","rows")));}
        let passed=target==rows&&matches==target;
        let digest=(q.gpu,q.count,q.hours,q.rate,q.fees,now,passed,rows,matches,cloak_core::taskmarket::sha256_hex_bytes(raw.as_bytes()));
        match sha256_prefixed_jcs(&digest){
            Ok(hash)=>Arc::make_mut(plan).inspection=Some(Inspection{checked:now,rows,matches,notes,hash,passed}),
            Err(_)=>self.review=Some("Couldn’t create a comparison fingerprint.".into()),
        }
    }
}


fn limits(total:u64,budget:Option<u64>,revenue:Option<u64>,cx:&App)->Div{
    let mut box_=v_flex().gap_1();
    if let Some(cap)=budget{
        let text=if cap>=total{format!("{} left in the {} budget",cash(cap-total),cash(cap))}
            else{format!("{} over the {} budget",cash(total-cap),cash(cap))};
        box_=box_.child(caption(text,cx).when(total>cap,|v|v.text_color(cx.theme().danger)));
    }
    if let Some(pay)=revenue{
        let share=u128::from(total)*100;
        let text=if pay>=total{format!("{} after compute",cash(pay-total))}
            else{format!("{} beyond payout",cash(total-pay))};
        let hundredths=(share*100+u128::from(pay)/2)/u128::from(pay);
        let pct=format!("{}.{:02}",number((hundredths/100) as usize),hundredths%100);
        let high=share>u128::from(pay)*60;
        box_=box_.child(caption(format!("{text} · {pct}% of the {} payout",cash(pay)),cx)
            .when(high,|v|v.text_color(cx.theme().danger)));
        if high{box_=box_.child(caption("More than 60% goes to compute.",cx));}
    }
    box_
}

impl Workspace{
    pub(super) fn arkhai(&self,body:Div,cx:&Context<Self>)->Div{
        use Tab::*;
        let state=&self.work.providers.arkhai;
        let mut screens=vec![(Plan,"Plan"),(Registry,"Market"),(Quotes,"Compare")];
        if state.plan.is_some(){screens.push((Review,"Review"));}
        let tabs=select("arkhai-tab",&screens,state.tab,cx,|s,t,_,_|{
            s.work.stop();s.work.providers.arkhai.tab=t;
            s.scroll.set_offset(point(px(0.),px(0.)));
        });
        let body=body.child(tabs);
        if state.tab==Review{return self.review_arkhai(body,cx);}
        let mut filters=panel(cx).p_3().gap_2();
        if state.tab!=Registry{
            let devices=[(Gpu::A100,"A100"),(Gpu::H100,"H100"),(Gpu::H200,"H200"),(Gpu::B200,"B200")];
            filters=filters.child(select("arkhai-gpu",&devices,state.gpu,cx,|s,g,_,_|{
                let state=&mut s.work.providers.arkhai;state.gpu=g;state.pasted=None;
            }));
        }
        let hours=integer(&state.hours,9999,cx);
        let mut inputs=line().w_full().child(number_field("arkhai-hours","Hours",&state.hours,cx));
        if state.tab!=Registry{inputs=inputs.child(number_field("arkhai-count","GPU count",&state.gpus,cx));}
        filters=filters.child(inputs.child(number_field("arkhai-cap","Budget · USD",&state.limit,cx))
            .child(number_field("arkhai-value","Payout · USD",&state.revenue,cx)));
        let gpus=integer(&state.gpus,999,cx);
        if hours.is_none()||state.tab!=Registry&&gpus.is_none(){
            filters=filters.child(caption("Use 1 to 9,999 hours and 1 to 999 GPUs.",cx).text_color(cx.theme().danger));
        }else if state.budgets(cx).is_none(){
            filters=filters.child(caption("Use positive dollar amounts to the cent, or leave budget and payout blank.",cx).text_color(cx.theme().danger));
        }else if state.tab==Quotes{
            filters=filters.child(caption("Missing GPU counts, types and hours use the values above.",cx));
        }
        let mut body=body.child(filters);
        if state.tab==Registry{return self.arkhai_market(body,hours,cx);}
        if state.tab==Quotes{
            let size=state.quotes.read(cx).value().len();
            body=body.child(panel(cx).p_3().gap_2().child(section("Compare up to three quotes"))
                .child(caption("Paste JSON or one machine rate per line. For example, East · 2 × H100 at $4/hour for 6 hours plus $3 fees.",cx))
                .child(Textarea::new(&state.quotes).accessibility_id("arkhai-quotes").aria_label("Rental quotes"))
                .child(caption("To exclude private terms, list them below with commas.",cx))
                .child(Input::new(&state.private).text_align(TextAlign::Left).id("arkhai-terms").aria_label("Private terms").small().w_full())
                .child(line().child(button("arkhai-scan","Read quotes").primary()
                    .disabled(size==0||size>api::MAX_RAW_QUOTE_INPUT_BYTES||gpus.is_none()||hours.is_none())
                    .on_click(cx.listener(|s,_,_,cx|{
                        let state=&mut s.work.providers.arkhai;state.pasted=Some(state.parse(cx));cx.notify();
                    }))).child(caption(format!("{} / 16,384 bytes",number(size)),cx))));
            return match &state.pasted{
                Some(Ok(rows))=>{
                    body=body.child(section(count(rows.len(),"quote read","quotes read"))).child(caption("Sorted by total machine cost. Check the parsed hours, GPU count and fees before using any estimate.",cx));
                    for (i,quote) in rows.iter().enumerate(){body=body.child(self.quote_card(quote,i,cx));}
                    body
                }
                Some(Err(e))=>body.child(caption(e.clone(),cx).text_color(cx.theme().danger)),
                None=>body,
            };
        }
        let local=self.desk.read(cx);
        let workload=state.workload(cx);
        let room=hosts::headroom(local);
        let mut options=line().child(self.link("arkhai-models","Models",Area::Local.at("models"),cx));
        for(i,(label,on))in [("Private weights",state.weights),("Dedicated VM",state.dedicated)].into_iter().enumerate(){
            options=options.child(button(("arkhai-need",i),label).selected(on).when(on,|b|b.icon(Glyph::Check))
                .on_click(cx.listener(move|s,_,_,cx|{
                    let a=&mut s.work.providers.arkhai;
                    if i==0{a.weights=!on;}else{a.dedicated=!on;}
                    cx.notify();
                })));
        }
        let mut capacity=panel(cx).p_3().gap_2().child(section("Where could this run?"))
            .child(line().w_full().child(number_field("arkhai-ram","Workload memory · GiB",&state.vram,cx)).child(options));
        let budget=room.map_or("Memory unknown".into(),|g|format!("{g} GiB left in Cloak’s memory budget"));
        let summary=format!("{budget} · {}",count(local.models.ready().count(),"local model","local models"));
        capacity=capacity.child(caption(summary,cx));
        if !state.vram.read(cx).value().trim().is_empty()&&workload.memory.is_none(){
            capacity=capacity.child(caption("Enter 1 to 9,999 whole GiB or leave blank. The price still uses your selected GPU.",cx).text_color(cx.theme().danger));
        }else if workload.memory.is_some()||state.weights||state.dedicated{
            let fits=workload.memory.zip(room).map(|(need,left)|u64::from(need)<=left);
            let note=if state.dedicated{
                "Only a dedicated machine meets this requirement. Confirm exclusive access before relying on a quote."
            }else if fits==Some(true){
                "Check local models first. This size fits the current memory budget. GPU support still matters."
            }else if fits==Some(false){
                "This exceeds the local budget. Try a smaller model or compare a rental."
            }else{"Compare the model’s requirements with available memory."};
            capacity=capacity.child(caption(note,cx));
            if state.weights{capacity=capacity.child(caption("A remote host could access private weights. Keep them local unless you trust the host.",cx));}
            if local.prefs.effective()!=SecurityProfile::PrivateCloud{
                capacity=capacity.child(caption("Online routes are off. You can still compare pasted offers.",cx));
            }else if !state.dedicated&&!state.weights{
                capacity=capacity.child(line().child(caption("For inference only",cx))
                    .child(self.link("arkhai-cloud","Cloud",Area::Cloud.home(),cx))
                    .child(self.link("arkhai-antseed","Antseed",Area::Work.at("antseed"),cx)));
            }
        }
        let card=panel(cx).p_3().gap_2().child(section("Price a rental"))
            .child(caption("Enter the hourly price for the whole machine, including every GPU. This calculator does not reserve it.",cx))
            .child(line().w_full().child(number_field("arkhai-rate","USD per hour",&state.rate,cx))
                .child(number_field("arkhai-fees","Total fees · USD",&state.fees,cx)));
        body=body.child(capacity).child(card);
        let rate=state.rate.read(cx).value();
        if let (Some(hours),Some(count_),Some(rate),Some(fees))=(hours,gpus,cents(&rate).filter(|n|*n>0),cents(&state.fees.read(cx).value())){
            let quote=Quote{reference:"My estimate".into(),gpu:state.gpu,count:count_,hours,rate,fees,source:"Manual estimate".into(),review_by:None,notes:vec![]};
            body=body.child(self.quote_card(&quote,0,cx));
        }else if !rate.is_empty(){
            body=body.child(caption("Check the rate, fees, hours and GPU count. Use whole cents and a positive rate.",cx).text_color(cx.theme().danger));
        }
        body
    }

    fn price_heading(&self,q:&Quote,total:u64,cx:&App)->Div{
        if self.narrow{
            v_flex().gap_1().child(caption(cash(total),cx).text_color(cx.theme().foreground))
                .child(section(q.reference.clone())).child(caption(q.specs(),cx))
        }else{section(q.line())}
    }
    fn quote_card(&self,q:&Quote,i:usize,cx:&Context<Self>)->Div{
        let state=&self.work.providers.arkhai;
        let Some(total)=q.total()else{return caption("This total is out of range.",cx)};
        let quote=q.clone();
        let budgets=state.budgets(cx);
        let review=button(("review-quote",i),"Review").disabled(budgets.is_none()).on_click(cx.listener(move|s,_,w,cx|{
            let Some((limit,revenue))=budgets else{return};
            let plan=Plan{quote:quote.clone(),workload:s.work.providers.arkhai.workload(cx),checked:Utc::now(),limit,revenue,inspection:None};
            s.work.stop();
            s.work.providers.arkhai.open(Arc::new(plan),w,cx);
            s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
        }));
        let mut card=panel(cx).p_3().gap_2().child(self.price_heading(q,total,cx)).child(caption(q.detail(),cx));
        if let Some((budget,amount))=budgets{card=card.child(limits(total,budget,amount,cx));}
        if !q.notes.is_empty(){card=card.child(caption(q.notes.join(" "),cx));}
        let message=state.workload(cx).explain(q);
        if !message.is_empty(){card=card.child(caption(message,cx));}
        card.child(line().child(review))
    }

    fn arkhai_market(&self,mut body:Div,hours:Option<u32>,cx:&Context<Self>)->Div{
        let state=&self.work.providers.arkhai;
        let d=self.desk.read(cx);
        let busy=self.work.busy();
        let online=d.prefs.effective()==SecurityProfile::PrivateCloud;
        let mut actions=line();
        if busy{
            actions=actions.child(caption("Reading listings…",cx)).child(button("arkhai-stop","Cancel").on_click(cx.listener(|s,_,_,cx|{s.work.stop();cx.notify();})));
        }else if online{
            actions=actions.child(button("arkhai-fetch",if state.book.is_none(){"Check availability"}else{"Refresh"}).primary().disabled(hours.is_none())
                .on_click(cx.listener(move|s,_,w,cx|{
                    let Some(hours)=hours else{return};
                    if s.desk.read(cx).prefs.effective()!=SecurityProfile::PrivateCloud{return;}
                    s.work.providers.arkhai.error=None;
                    let read=async move{
                        api::registry::fetch_live_listings(api::DEFAULT_ARKHAI_REGISTRY_URL,None,hours,true,SecurityProfile::PrivateCloud,false,Utc::now(),false)
                            .await.map_err(|e|if e.to_string().contains("HTTP 308"){
                                "The registry redirected its listing request. Cloak didn’t follow the redirect.".into()
                            }else{"The registry didn’t return a public price list.".to_owned()})
                    };
                    s.read_work(w,cx,read,|s,result,_,_|{
                        let state=&mut s.work.providers.arkhai;
                        match result{Ok(book)=>{state.book=Some(book);state.browse.reset();},Err(e)=>state.error=Some(e)}
                    });
                })));
        }else{actions=actions.child(caption("Choose Allow cloud to see public listings.",cx).min_w_0().max_w_full()).child(self.link("arkhai-settings","General",Area::Settings.home(),cx));}
        body=body.child(panel(cx).p_3().gap_2().child(section("GPU listings"))
            .child(caption("Direct connection to registry.arkhai.io. Your budget, hours and pasted quotes stay here.",cx)).child(actions));
        if let Some(error)=&state.error{
            body=body.child(line().child(caption(error.clone(),cx).text_color(cx.theme().danger).min_w_0().max_w_full())
                .child(button("arkhai-paste","Paste quotes").on_click(cx.listener(|s,_,_,cx|{s.work.providers.arkhai.tab=Tab::Quotes;cx.notify();}))));
        }
        let Some(book)=&state.book else{return body};
        let fetched=book.fetched_at_utc.parse::<DateTime<Utc>>().ok().map(stamp).unwrap_or_else(||"Unknown date".into());
        let mut summary=format!("{} · {fetched}",count(book.listings.len(),"listing","listings"));
        let skipped=book.dropped_injection_count+book.scrubbed_secret_count;
        if skipped>0{summary.push_str(&format!(" · {skipped} omitted"));}
        body=body.child(caption(summary,cx));
        if book.listings.is_empty(){return body.child(section("No open GPU listings were returned."));}
        let Some(hours)=hours else{return body};
        let query=state.browse.query(cx);
        let mut rows=book.listings.iter().filter(|r|format!("{} {} {}",r.reference,r.gpu.as_str(),r.listing_id).to_lowercase().contains(&query)).collect::<Vec<_>>();
        rows.sort_by_key(|item|(item.max_hours<hours,item.hourly_vm_cents.saturating_mul(u64::from(hours)).saturating_add(item.fees_cents)));
        let (tools,page)=state.browse.page(&rows,self.narrow,cx);
        body=body.child(tools);
        for (i,r) in page.iter().enumerate(){
            if hours>r.max_hours{
                body=body.child(panel(cx).p_3().child(section(r.reference.clone())).child(caption(format!("Maximum rental · {} hours",r.max_hours),cx)));continue;
            }
            let quote=Quote{reference:r.reference.clone(),gpu:r.gpu,count:r.gpu_count,hours,rate:r.hourly_vm_cents,fees:r.fees_cents,
                source:format!("Registry · {} · {fetched}",r.listing_id),review_by:None,notes:r.warnings.clone()};
            body=body.child(self.quote_card(&quote,i,cx));
        }
        body
    }


    fn review_arkhai(&self,body:Div,cx:&Context<Self>)->Div{
        let state=&self.work.providers.arkhai;
        let Some(plan)=&state.plan else{return body};
        let q=&plan.quote;
        let Some(total)=q.total()else{return body.child(caption("This copy contains an unreadable total.",cx))};
        let copy=plan.clone();
        let save=button("arkhai-save","Save copy").primary().disabled(self.work.providers.shelf.busy)
            .on_click(cx.listener(move|s,_,_,cx|s.store_copy(copy.quote.line(),shelf::Document::Quote(copy.clone()),cx)));
        let prompt=format!("Compare the costs and unanswered questions for this proposed GPU rental. Figures are unverified. No reservation or action. {}. {}. Estimated total {}. {}",q.specs(),q.detail(),cash(total),plan.workload.explain(q));
        let ask=button("arkhai-local","Ask locally").on_click(cx.listener(move|s,_,w,cx|s.isolated_chat("Arkhai · Rental review".into(),prompt.clone(),w,cx)));
        let mut summary=panel(cx).p_3().gap_2()
            .child(caption(format!("{} · Reviewed {}",q.source,stamp(plan.checked)),cx))
            .child(self.price_heading(q,total,cx)).child(caption(q.detail(),cx))
            .child(limits(total,plan.limit,plan.revenue,cx));
        if let Some(end)=&q.review_by{
            let when=chrono::NaiveDateTime::parse_from_str(end,"%Y-%m-%dT%H:%MZ").ok().map(|t|t.and_utc());
            let note=match when{
                Some(t)if t<=Utc::now()=>"The review time has passed. Recheck the current rate.".to_owned(),
                Some(t)=>format!("Review by {}. If no expiry was supplied this uses a two-hour estimate.",stamp(t)),
                None=>"Expiry unclear. Confirm with the seller.".into(),
            };
            summary=summary.child(caption(note,cx));
        }
        if !q.notes.is_empty(){summary=summary.child(caption(q.notes.join(" "),cx));}
        let message=plan.workload.explain(q);
        if !message.is_empty(){summary=summary.child(caption(message,cx));}
        let summary=summary.child(line().child(save).child(ask))
            .child(caption("This local copy includes the quote and comparison. No machine is reserved and no funds move.",cx));
        let text=state.report.read(cx).value();
        let review=button("arkhai-check","Compare report").disabled(text.trim().is_empty()||text.len()>16384)
            .on_click(cx.listener(|s,_,_,cx|{s.work.providers.arkhai.inspect(cx);cx.notify();}));
        let mut probe=panel(cx).p_3().gap_2().child(section("Compare a hardware report"))
            .child(caption(format!("Expected {} × {} with at least {} GB each. Paste one line per GPU, for example “NVIDIA H100, 80 GB, ECC enabled”.",q.count,q.gpu.as_str(),q.gpu.expected_min_vram_gb()),cx))
            .child(Textarea::new(&state.report).text_align(TextAlign::Left).accessibility_id("arkhai-report").aria_label("Hardware report"))
            .child(line().child(review).child(caption(format!("{} / 16,384 bytes",number(text.len())),cx)));
        if let Some(error)=&state.review{probe=probe.child(caption(error.clone(),cx).text_color(cx.theme().danger));}
        if let Some(info)=&plan.inspection{
            let result=if info.passed{"Reported models and memory match"}else{"Review the differences"};
            let receipt=format!("Arkhai · Local report comparison\n{}\n{result} · {} of {} rows matched\n{}\n{}",q.specs(),info.matches,info.rows,stamp(info.checked),info.hash);
            probe=probe.child(divider(cx)).child(section(result)).child(caption(format!("{} of {} rows matched · {}",info.matches,info.rows,stamp(info.checked)),cx))
                .child(caption(info.notes.join("\n"),cx))
                .child(self.text_sections("arkhai-hash",&info.hash,cx))
                .child(line().child(clipboard("arkhai-receipt","Copy summary",receipt,cx)).child(clipboard("arkhai-hash-copy","Copy hash",info.hash.clone(),cx)));
        }
        body.child(summary).child(probe.child(caption("This compares pasted data only. Cloak has not checked a remote machine. Saved copies omit the raw report.",cx)))
    }
}

