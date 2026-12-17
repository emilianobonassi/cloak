use super::*;
use cloak_core::imd::{
    CachedImdSnapshot as Page,
    client::{ImdClientError,ImdNetworkPolicy,ReqwestImdTransport,fetch_imd_route},
    models::{ImdRoute as Route,ImdTone,parse_imd_lookup,parse_valid_rfc3339}
};
use std::collections::VecDeque;

#[derive(Clone,Copy,PartialEq)]
enum Tab{Workers,Activity,Following,Request,Delivery}
impl Tab{
    fn feed(self)->Option<Route>{
        match self{Self::Workers=>Some(Route::Workers),Self::Activity=>Some(Route::Activity),_=>None}
    }
}
fn label(route:&Route)->String{
    match route{
        Route::Worker(n)=>format!("Seat #{n}"),
        Route::Workers=>"Workers".into(),
        Route::Activity=>"Activity".into(),
        Route::Wallet(key)=>format!("Address · {}",middle(key,16)),
        Route::Job(id)=>format!("Job · {}",middle(&id.to_string(),14)),
        Route::Goal(id)=>format!("Goal · {}",middle(&id.to_string(),14)),
    }
}
fn time(page:&Page)->String{
    parse_valid_rfc3339(&page.as_of).map_or("Unknown time".into(),stamp)
}

async fn fetch(route:Route,proxy:Option<String>)->Result<Page,String>{
    let policy=ImdNetworkPolicy{profile:SecurityProfile::PrivateCloud,offline:false,via_tor:proxy.is_some(),tor_ready:proxy.is_some()};
    let http=ReqwestImdTransport::new(policy.via_tor,proxy).map_err(|e|e.to_string())?;
    let result=fetch_imd_route(&http,&route,&policy,||policy.clone(),Utc::now()).await.map_err(|e|match e{
        ImdClientError::RateLimited{retry_after_secs,..}=>format!("IMD paused reads. Try again in {retry_after_secs} seconds."),
        _=>e.to_string(),
    })?;
    Ok(Page{route,page:result.page,previous_summary:None,received_at:result.received_at,as_of:result.as_of,version_commit:result.version_commit})
}

pub(super) struct Imd{
    tab:Tab,lookup:Entity<InputState>,filters:[Entity<InputState>;2],
    cache:VecDeque<Arc<Page>>,detail:Vec<Route>,origin:Option<(Tab,Vec<Route>)>,
    error:Option<String>,working_only:[bool;2],
    pub(super) draft:imd_draft::Draft,
    pub(super) delivery:imd_delivery::Delivery,
}
impl Imd{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let lookup=field("","#17, public address or IMD link",w,cx);
        cx.subscribe_in(&lookup,w,|s,_,e,w,cx|match e{
            InputEvent::PressEnter{..}=>s.imd_lookup(w,cx),
            InputEvent::Change=>{s.work.providers.imd.error=None;cx.notify();}
            _=>{}
        }).detach();
        Self{tab:Tab::Workers,lookup,filters:std::array::from_fn(|_|{
            let filter=filter_field("Filter this list",w,cx);
            cx.subscribe(&filter,|_,_,e,cx|if matches!(e,InputEvent::Change){cx.notify()}).detach();
            filter
        }),cache:VecDeque::new(),detail:vec![],origin:None,error:None,
            working_only:[false;2],draft:imd_draft::Draft::new(w,cx),delivery:imd_delivery::Delivery::new(w,cx)}
    }
    pub(super) fn stop(&mut self){self.draft.job=None;self.delivery.clear();}
    pub(super) fn sync(&mut self,version:u64){self.draft.sync(version);}
    fn filter_index(&self)->usize{usize::from(self.tab==Tab::Activity)}
    fn choose(&mut self,tab:Tab){
        self.stop();self.tab=tab;self.detail.clear();self.error=None;self.origin=None;
    }
    fn selected(&self)->Option<Route>{
        self.detail.last().cloned().or_else(||self.tab.feed())
    }
    fn get(&self,r:&Route)->Option<&Arc<Page>>{self.cache.iter().find(|p|&p.route==r)}
    fn set(&mut self,r:Route){
        if matches!(self.tab,Tab::Request|Tab::Delivery){self.choose(Tab::Following);}
        if self.selected().as_ref()!=Some(&r){
            match r{
                Route::Workers=>self.choose(Tab::Workers),
                Route::Activity=>self.choose(Tab::Activity),
                _=>{
                    if let Some(i)=self.detail.iter().position(|t|*t==r){self.detail.truncate(i+1);}
                    else{self.detail.push(r);}
                }
            }
        }
        self.error=None;
    }
    pub(super) fn open(&mut self,page:Arc<Page>){
        self.set(page.route.clone());self.cache.retain(|x|x.route!=page.route);
        self.cache.push_front(page);
        while self.cache.len()>24{
            if let Some(p)=self.cache.pop_back(){self.detail.retain(|r|*r!=p.route);}
        }
    }
    pub(super) fn open_brief(&mut self,brief:&imd_draft::Brief,w:&mut Window,cx:&mut Context<Workspace>){
        self.choose(Tab::Request);self.draft.open(brief,w,cx);
    }
}

impl Workspace{
    fn imd_lookup(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let value=self.work.providers.imd.lookup.read(cx).value();
        if let Some(r)=parse_imd_lookup(&value){
            self.imd_read(r,w,cx);
        }else{
            self.work.stop();
            self.work.providers.imd.error=Some("Enter a seat number, public address, job ID or explorer.imd.fun job or goal link.".into());
            cx.notify();
        }
    }
    fn imd_read(&mut self,r:Route,w:&mut Window,cx:&mut Context<Self>){
        self.scroll.set_offset(point(px(0.),px(0.)));
        let offline=self.provider_connection(cx).is_err();
        let state=&mut self.work.providers.imd;
        state.error=None;
        if offline{
            if state.get(&r).is_some(){state.set(r);}
            else{state.error=Some("No copy in this window. Open Saved or enable a public lookup.".into());}
            cx.notify();return;
        }
        let subject=label(&r);
        self.read_provider(w,cx,move|proxy|fetch(r,proxy),move|s,result,_,cx|{
            let state=&mut s.work.providers.imd;
            match result{
                Err(error)=>state.error=Some(format!("{subject} · {error}")),
                Ok(mut page)=>{
                    page.previous_summary=state.get(&page.route).map(|p|p.page.summary.clone());
                    state.open(Arc::new(page));
                }
            }
            s.scroll.set_offset(point(px(0.),px(0.)));
            cx.notify();
        });
    }
    pub(super) fn back_to_job(&self,job:uuid::Uuid,cx:&Context<Self>)->Option<Button>{
        let route=Route::Job(job);
        self.work.providers.imd.get(&route)?;
        Some(button("imd-back-job","Back to job").on_click(cx.listener(move|s,_,_,cx|{
            s.work.stop();
            let imd=&mut s.work.providers.imd;
            if let Some((tab,detail))=imd.origin.take(){imd.choose(tab);imd.detail=detail;}
            imd.set(route.clone());
            s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
        })))
    }
    pub(super) fn start_delivery(&mut self,job:Option<uuid::Uuid>,reference:Option<imd_delivery::Checksum>,w:&mut Window,cx:&mut Context<Self>){
        self.work.stop();self.work.providers.proxy=None;
        let imd=&mut self.work.providers.imd;
        let origin=job.map(|_|(imd.tab,std::mem::take(&mut imd.detail)));
        imd.choose(Tab::Delivery);
        imd.origin=origin;
        imd.delivery.start(job,reference,w,cx);
        self.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
    }
    pub(super) fn imd(&self,body:Div,cx:&Context<Self>)->Div{
        use Tab::*;
        let m=&self.work.providers.imd;
        let tabs=select("imd-tab",&[(Workers,"Workers"),(Activity,"Activity"),(Following,"Recent"),(Request,"Request"),(Delivery,"Delivery")],m.tab,cx,|s,t,w,cx|{
            if t==Delivery{return s.start_delivery(None,None,w,cx);}
            s.work.stop();s.work.providers.proxy=None;s.work.providers.imd.choose(t);
            s.scroll.set_offset(point(px(0.),px(0.)));
        });
        let mut body=body.child(tabs);
        if m.tab==Request{return self.imd_brief(body,cx);}
        if m.tab==Delivery{return self.delivery_view(body,cx);}
        let online=self.provider_connection(cx).is_ok();
        let input=m.lookup.read(cx).value();
        let can_lookup=online||parse_imd_lookup(&input).is_some_and(|r|m.get(&r).is_some());
        let lookup=if self.narrow{v_flex()}else{h_flex()};
        let form=lookup.gap_2().items_start().w_full()
            .child(div().min_w_0().when_else(self.narrow,|v|v.w_full(),|v|v.flex_1()).child(self.page_search("imd-id",&m.lookup,"Seat, address or explorer link")))
            .child(button("imd-lookup","Inspect").disabled(input.trim().is_empty()||!can_lookup)
                .on_click(cx.listener(|s,_,w,cx|s.imd_lookup(w,cx))));
        body=body.child(self.public_work("api.imd.fun",cx)).child(form);
        if let Some(error)=&m.error{body=body.child(caption(error.clone(),cx).text_color(cx.theme().danger));}
        let Some(route)=m.selected()else{
            body=body.child(caption("Snapshots from this window. Save a copy to keep a record and check for changes later.",cx));
            if m.cache.is_empty(){body=body.child(section("No recent records"));}
            for (i,item) in m.cache.iter().enumerate(){
                let r=item.route.clone();
                body=body.child(panel(cx).child(row(label(&r),format!("{}\n{}",item.page.summary,time(item)),
                    button(("imd-show",i),"Open").on_click(cx.listener(move|s,_,_,cx|{
                        s.work.stop();s.work.providers.imd.set(r.clone());s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
                    })),self.narrow,cx)));
            }
            return body;
        };
        let current=m.get(&route);
        let busy=self.work.busy();
        let read=button("imd-load",if current.is_some(){"Refresh"}else if route==Route::Workers{"Get workers"}else{"Get activity"})
            .primary().disabled(busy||!online).on_click(cx.listener(move|s,_,w,cx|s.imd_read(route.clone(),w,cx)));
        let Some(entry)=current else{
            return body.child(panel(cx).child(row(if m.tab==Workers{"Inspect public workers"}else{"Inspect recent jobs"},
                "IMD receives the requested ID when you inspect a record. Filters run locally.",read,self.narrow,cx)));
        };
        let page=entry.clone();
        let chat=entry.clone();
        let title=label(&page.route);
        let mut actions=line();
        if !m.detail.is_empty(){
            actions=actions.child(button("imd-back","Back").icon(chevron(false,cx)).on_click(cx.listener(|s,_,_,cx|{
                s.work.stop();
                let m=&mut s.work.providers.imd;
                m.detail.pop();m.error=None;s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
            })));
        }
        actions=actions.child(read);
        if busy{
            actions=actions.child(caption("Showing the previous page while IMD responds.",cx));
        }else{
            actions=actions.child(button("imd-watch","Save snapshot").disabled(self.work.providers.shelf.busy).on_click(cx.listener(move|s,_,_,cx|{
                s.store_copy(format!("{} · {}",label(&page.route),brief(&page.page.summary,68)),shelf::Document::Imd(page.clone()),cx);
            })))
            .child(button("imd-explain","Ask locally").on_click(cx.listener(move|s,_,w,cx|{
                let stale=parse_valid_rfc3339(&chat.as_of).is_none_or(|value|!(0..300).contains(&(Utc::now()-value).num_seconds()));
                let draft=chat.page.safe_chat_draft(&chat.route,&chat.as_of,stale,chat.previous_summary.as_deref());
                s.isolated_chat("IMD · Snapshot".into(),draft,w,cx);
            })));
            if let Route::Job(job)=entry.route{
                actions=actions.child(button("imd-for-job","Check local file").on_click(cx.listener(move|s,_,w,cx|s.start_delivery(Some(job),None,w,cx))));
            }
        }
        let mut head=panel(cx).p_3().gap_2().child(line().justify_between().child(section(title)).child(caption(time(entry),cx)))
            .child(caption(entry.page.summary.clone(),cx));
        if let Some(before)=&entry.previous_summary{
            head=head.child(caption(if before==&entry.page.summary{"No change in this summary.".into()}else{format!("Previously · {before}")},cx));
        }
        if entry.page.phase_mismatch{head=head.child(caption("Reported stages differ. Refresh before relying on this snapshot.",cx).text_color(cx.theme().danger));}
        body=body.child(head.child(actions));
        let feed=matches!(entry.route,Route::Workers|Route::Activity);
        if feed{
            let line=if self.narrow{v_flex().items_start()}else{h_flex().items_center()};
            let switch=button("imd-working","Working only").when(m.working_only[m.filter_index()],|b|b.icon(Glyph::Check))
                .on_click(cx.listener(|s,_,_,cx|{let m=&mut s.work.providers.imd;let i=m.filter_index();m.working_only[i]=!m.working_only[i];cx.notify();}));
            body=body.child(line.w_full().gap_2()
                .child(div().min_w_0().when_else(self.narrow,|v|v.w_full(),|v|v.flex_1()).child(self.page_search("imd-query",&m.filters[m.filter_index()],"Filter list"))).child(switch));
        }
        for (i,section_) in entry.page.sections.iter().enumerate(){
            let mut card=panel(cx).gap_2().p_3();
            if section_.title!=entry.page.summary{card=card.child(section(section_.title.clone()));}
            if let Some(t)=&section_.headline{card=card.child(caption(t.clone(),cx));}
            if let Some(p)=&section_.progress{card=card.child(caption(format!("{} of {} {} accepted",number(p.accepted as usize),number(p.total as usize),p.unit),cx));}
            for (n,f) in section_.facts.iter().enumerate(){
                let text=caption(format!("{} · {}",f.label,f.value),cx).when(matches!(f.tone,Some(ImdTone::Blocked)),|v|v.text_color(cx.theme().danger));
                card=if f.copyable{card.child(v_flex().w_full().min_w_0().gap_1().items_start().child(text.w_full()).child(clipboard(format!("imd-copy-{i}-{n}"),"Copy",f.value.clone(),cx)))}
                    else{card.child(text)};
            }
            if !section_.rows.is_empty(){card=card.child(self.imd_list(entry.clone(),i,feed,cx));}
            else if let Some(t)=&section_.empty_text{card=card.child(caption(t.clone(),cx));}
            if let Some(t)=&section_.footer{card=card.child(caption(t.clone(),cx));}
            body=body.child(card);
        }
        body
    }


    fn imd_list(&self,page:Arc<Page>,index:usize,feed:bool,cx:&Context<Self>)->Div{
        let m=&self.work.providers.imd;
        let rows=&page.page.sections[index].rows;
        let query=if feed{m.filters[m.filter_index()].read(cx).value().trim().to_lowercase()}else{String::new()};
        let active=feed&&m.working_only[m.filter_index()];
        let results=rows.iter().enumerate().filter_map(|(i,r)|{
            if active&&r.tone!=ImdTone::Working{return None;}
            if !query.is_empty(){
                let data=format!("{} {} {} {}",r.title,r.detail,r.status,r.target.as_ref().map(Route::cache_key).unwrap_or_default()).to_lowercase();
                if !query.split_whitespace().all(|t|data.contains(t)){return None;}
            }
            Some(i)
        }).collect::<Vec<_>>();
        let n=results.len();
        if n==0{return caption("No matches. Try a different filter.",cx);}
        let body=v_flex().gap_2().child(caption(count(n,"record","records"),cx));
        let narrow=self.narrow;
        let online=self.provider_connection(cx).is_ok();
        let cached=m.cache.iter().map(|p|p.route.clone()).collect::<Vec<_>>();
        let weak=cx.weak_entity();
        let height=if narrow{8.2}else{5.55};
        let id=format!("imd-{}-{index}-{n}",page.route.cache_key());
        body.child(uniform_list(id,n,move|range,_,cx|{
            let rows=&page.page.sections[index].rows;
            range.map(|i|{
                let j=results[i];
                let r=&rows[j];
                let title=if r.title.trim().is_empty(){r.target.as_ref().map(label).unwrap_or_else(||"Untitled record".into())}
                    else if r.middle_truncate{middle(&r.title,if narrow{24}else{52})}else{r.title.clone()};
                let picked=r.clone();
                let mut actions=line().child(button(format!("imd-show-{index}-{i}"),"Details").ghost()
                    .on_click(move|_,w,cx|show_details(&picked,w,cx)));
                if let Some(next)=&r.target{
                    let next=next.clone();
                    let target=weak.clone();
                    actions=actions.child(button(format!("imd-open-{index}-{i}"),if online{"Inspect"}else{"Open"})
                        .disabled(!online&&!cached.contains(&next)).on_click(move|_,w,cx|{
                            let _=target.update(cx,|s,cx|s.imd_read(next.clone(),w,cx));
                        }));
                }
                let frame=if narrow{v_flex().items_start()}else{h_flex().items_center()};
                frame.w_full().h(rems(height)).justify_center().overflow_hidden().gap_1().border_b_1().border_color(cx.theme().border)
                    .child(v_flex().min_w_0().when_else(narrow,|v|v.w_full(),|v|v.flex_1()).gap_1()
                        .child(section(title).truncate())
                        .child(caption(r.status.clone(),cx).truncate().when(r.tone==ImdTone::Blocked,|v|v.text_color(cx.theme().danger)))
                        .child(caption(r.detail.clone(),cx).truncate())).child(actions)
            }).collect()
        }).h(rems(height*n.min(7) as f32)).w_full().flex_shrink_0())
    }
}


fn show_details(row:&cloak_core::imd::models::ImdListRow,w:&mut Window,cx:&mut App){
    let mut text=format!("{}\n{}\n{}",row.title.trim(),row.detail,row.status);
    if let Some(target)=&row.target{text.push_str(&format!("\n{}",target.cache_key()));}
    let value=row.copy_value.clone().unwrap_or_else(||text.clone());
    work_record("Record",text,value,w,cx);
}
