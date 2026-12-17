use crate::{cloud::{self,Route,Options,provider,mark,who,CATALOG},Area,Workspace,ui::*};
use cloak_core::{PearlResidency,provider_registry::TorSupportPolicy,spend_guard::format_micro_usd};
use gpui_kit::component::switch::Switch;
use std::{cell::Cell,collections::BTreeSet,sync::Arc};
use zeroize::Zeroizing;

pub struct CloudView{
    pub find:Entity<InputState>,
    filter:usize,
    compare:Vec<Route>,
    pub range:&'static str,
    pub receipts:Browse,
    pub models:Browse,
    pub show_proof:bool,
}
impl CloudView{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let find=cx.new(|cx|InputState::new(w,cx).placeholder("Search providers, models and hosts"));
        cx.subscribe(&find,|_,_,ev,cx|if matches!(ev,InputEvent::Change){cx.notify();}).detach();
        Self{find,show_proof:false,filter:0,compare:vec![],range:"30d",receipts:Browse::new(w,cx),models:Browse::new(w,cx)}
    }
}
fn toggle_set(set:&mut BTreeSet<Route>,r:Route,on:bool){if on{set.insert(r);}else{set.remove(&r);}}

impl Workspace{
    pub fn cloud_page(&self,cx:&Context<Self>)->AnyElement{
        match self.route.key.as_str(){
            "usage"=>self.usage_page(cx),
            "wallets"=>self.wallets(cx),
            _=>if let Some(r)=Route::from_cli_slug(&self.route.key).filter(|r|r.is_cloud()){self.route_page(r,cx)}else{self.providers(cx)}
        }
    }

    fn providers(&self,cx:&Context<Self>)->AnyElement{
        let page=page_scroll("providers",&self.scroll,self.narrow,cx);
        let d=self.desk.read(cx);
        let v=&self.cloud;
        let mut body=stack().child(title("Providers"));
        let selections=&v.compare;
        if let [a,b]=selections[..]{
            let mut view=panel(cx).p_4().gap_3();
            let mut left=cloud::facts(a).to_vec();
            let mut right=cloud::facts(b).to_vec();
            for (rows,r) in [(&mut left,a),(&mut right,b)]{
                rows.push(("Billing",r.spending(cloak_core::state::VenicePays::Key).1.into()));
                rows.push(("Model",d.prefs.model_for(r).map_or_else(||"Requires live discovery".into(),|m|format!("{} · {}",m.display_name,cloud::price(m)))));
                rows.push(("Setup",d.route_issue(r).unwrap_or("Configured").into()));
            }
            if !self.narrow{
                view=view.child(h_flex().w_full().gap_3().children([a,b].map(|r|h_flex().flex_1().min_w_0().gap_2().child(brand(mark(r),25.,cx)).child(section(cloud::title(r))))));
            }
            for (index,((label,x),(_,y))) in left.into_iter().zip(right).enumerate(){
                let pair=h_flex().w_full().gap_3().when(self.narrow,|r|r.flex_col().items_start().gap_2())
                    .children([(a,x),(b,y)].map(|(r,msg)|v_flex().min_w_0().when_else(self.narrow,|e|e.w_full(),|e|e.flex_1())
                        .when(self.narrow,|e|e.child(section(cloud::title(r)))).child(div().text_sm().child(msg))));
                view=view.when(!self.narrow||index>0,|v|v.child(divider(cx))).child(caption(label,cx)).child(pair);
            }
            body=body.child(h_flex().flex_wrap().gap_2()
                .child(button("finish-compare","Done").primary().on_click(cx.listener(|s,_,_,cx|s.clear_compare(cx))))
                .children([a,b].into_iter().enumerate().map(|(i,r)|self.link(("open-route",i),cloud::title(r),Area::Cloud.at(r.as_str()),cx))))
                .child(view).child(caption(format!("Privacy details use catalog {}. Prices use the most recent listing in this session where available. Comparing sends nothing.",CATALOG.catalog_revision),cx));
            return page.child(body).into_any_element();
        }
        let allowed=cloud::routes().filter(|&r|d.prefs.effective().allows_route(r)).count();
        let summary=if allowed==0{"Cloud conversations are paused. Browse the catalog offline.".into()}
            else{format!("Your settings allow {}. Each route has its own setup.",count(allowed,"route","routes"))};
        body=body.child(panel(cx).child(row(d.prefs.network(),summary,self.link("network","Settings",Area::Settings.home(),cx),self.narrow,cx)));
        if allowed>0 {body=body.child(self.tor_panel(cx));}
        if let Some(a)=selections.first(){
            body=body.child(panel(cx).child(row(format!("Compare {} with…",cloud::title(*a)),"Choose a second route.",
                button("clear-compare","Cancel").on_click(cx.listener(|s,_,_,cx|s.clear_compare(cx))),self.narrow,cx)));
        }
        body=body.child(search("providers-filter",&v.find,"Search providers, models and hosts"))
            .child(h_flex().flex_wrap().gap_1().children(["All","Configured","Enclave","Uses a deposit"].into_iter().enumerate().map(|(i,label)|{
                button(("provider-filter",i),label).ghost().selected(v.filter==i).on_click(cx.listener(move|s,_,_,cx|{s.cloud.filter=i;cx.notify();}))
            })));
        let query=v.find.read(cx).value().to_lowercase();
        let mut rows=panel(cx);
        let mut n=0;
        for r in cloud::routes(){
            let issue=d.route_issue(r);
            let included=match v.filter{1=>issue.is_none(),2=>cloud::in_enclave(r),3=>cloud::uses_balance(r),_=>true};
            if !included{continue;}
            let p=provider(r);
            if !query.split_whitespace().all(|s|[cloud::title(r),r.short_title(),r.as_str(),r.destination_host(),p.display_name.as_str(),who(r)].iter().any(|v|v.to_lowercase().contains(s))
                ||d.prefs.available_models(r).any(|m|m.display_name.to_lowercase().contains(s)||m.upstream_model_id.to_lowercase().contains(s))){continue;}
            let name=cloud::title(r);
            let chosen=selections.contains(&r);
            let mut actions=h_flex().flex_wrap().gap_1().child(button(format!("compare.{}",r.as_str()),if chosen{"Selected"}else{"Compare"}).ghost().selected(chosen)
                .accessibility_label(format!("Compare {name}"))
                .on_click(cx.listener(move|s,_,_,cx|{
                    if chosen{s.clear_compare(cx);}else{s.cloud.compare.push(r);s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();}
                })));
            actions=actions.child(self.link(format!("provider.{}",r.as_str()),"Open",Area::Cloud.at(r.as_str()),cx).accessibility_label(format!("Open {name}")));
            if n!=0{rows=rows.child(divider(cx));}
            let note=if !d.prefs.effective().allows_route(r){who(r).to_string()}else{format!("{} · {}",who(r),issue.unwrap_or("Configured"))};
            rows=rows.child(h_flex().w_full().min_w_0().px_4().py_3().gap_3().when(self.narrow,|e|e.flex_col().items_start().gap_2())
                .child(h_flex().gap_3().min_w_0().when_else(self.narrow,|e|e.w_full(),|e|e.flex_1())
                    .child(brand(mark(r),26.,cx)).child(v_flex().flex_1().min_w_0().child(section(name)).child(caption(note,cx))))
                .child(actions));
            n+=1;
        }
        if n==0{rows=rows.child(v_flex().p_4().gap_2().child(section(if v.filter==1&&query.is_empty(){"No routes configured"}else{"No matching providers"}))
            .child(h_flex().child(button("reset-providers","Show all").on_click(cx.listener(|s,_,w,cx|{
                s.cloud.filter=0;s.cloud.find.update(cx,|i,cx|i.set_value("",w,cx));cx.notify();
            })))));}
        body=body.child(rows).child(caption(format!("{} · Catalog {} · Price and privacy terms can change.",count(n,"route","routes"),CATALOG.catalog_revision),cx));
        page.child(body).into_any_element()
    }

    fn clear_compare(&mut self,cx:&mut Context<Self>){
        self.cloud.compare.clear();
        self.scroll.set_offset(point(px(0.),px(0.)));
        cx.notify();
    }
fn route_page(&self,r:Route,cx:&Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        let p=provider(r);
        let issue=d.route_issue(r);
        let allowed=d.prefs.effective().allows_route(r);
        let mut body=stack().child(h_flex().w_full().gap_3().child(brand(mark(r),34.,cx)).child(title(cloud::title(r))))
            .child(caption(format!("{} · {}",d.prefs.destination(r),r.spending(cloak_core::state::VenicePays::Key).0),cx));
        let mut status=panel(cx).p_4().gap_2()
            .child(section(issue.unwrap_or("Configured for this session")))
            .child(caption(if issue.is_none(){"A session key is present. The provider checks it when you make a request."}else{r.spending(cloak_core::state::VenicePays::Key).1},cx));
        let mut bar=h_flex().gap_2().flex_wrap();
        if !allowed{
            bar=bar.child(self.link("enable-cloud","Connection settings",Area::Settings.home(),cx));
        }
        if cloud::account_key(r){
            let has=d.cloud.keys.contains_key(&r);
            if has{
                bar=bar.child(button("forget-key","Disconnect").on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{d.key_changed(r,cx);d.cloud.keys.remove(&r);cx.notify();}))));
            }
            if allowed{
                bar=bar.child(button("session-key",if has{"Replace key…"}else{"Add session key…"}).primary()
                    .on_click(cx.listener(move|s,_,w,cx|s.cloud_input(r,Entry::Key,w,cx))));
            }
        }
        bar=bar.child(button("new-cloud-chat","New chat").icon(Glyph::MessageSquare).on_click(cx.listener(move|s,_,w,cx|s.cloud_chat(r,w,cx))));
        bar=bar.child(self.link("route-guide","Guide",self.route.guide(),cx)).child(self.link("route-wallet","Billing",Area::Cloud.at("wallets"),cx));
        status=status.child(bar);
        body=body.child(status);
        if allowed&&d.prefs.require_tor(r){body=body.child(self.tor_panel(cx));}
        if matches!(r,Route::Near|Route::Phala){body=body.child(self.provider_check(r,cx));}
        let default=d.prefs.model_for(r);
        let listing=d.prefs.listings.get(&r);
        let busy=d.cloud.discovery.busy(r);
        let query=self.cloud.models.query(cx);
        let mut entries=d.prefs.available_models(r).filter(|m|query.split_whitespace().all(|q|[&m.upstream_model_id,&m.display_name,&m.serving_provider]
            .iter().any(|s|s.to_lowercase().contains(q)))).collect::<Vec<_>>();
        let total=d.prefs.available_models(r).count();
        if let Some(i)=entries.iter().position(|m|Some(*m)==default){entries[..=i].rotate_right(1);}
        let mut toolbar=h_flex().justify_between().w_full().flex_wrap().gap_2().child(section("Models"));
        if crate::remote_models::has_listing(r){
            let paused=d.connection(r).is_none();
            let with_key=d.cloud.keys.contains_key(&r)&&!matches!(r,Route::Near|Route::Phala|Route::Venice);
            let buttons=h_flex().flex_wrap().gap_2().when(with_key&&!busy,|bar|bar.child(button("fetch-account-list","Refresh with key").disabled(!busy&&paused)
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.refresh_listing(r,true,cx))))))
                .when(listing.is_some(),|bar|bar.child(button("bundled-list","Use bundled list").ghost()
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.use_listing(r,None,cx))))))
                .child(button("fetch-list",if busy{"Stop refresh"}else{"Refresh publicly"}).disabled(!busy&&paused)
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.refresh_listing(r,false,cx)))));
            toolbar=toolbar.child(buttons);
        }
        body=body.child(toolbar);
        if crate::remote_models::has_listing(r){
            let label=if busy{"Requesting the model list…".into()}else if !allowed{"Model refresh is paused by your connection settings.".into()}else if d.connection(r).is_none(){"Refresh requires a Tor connection.".into()}
                else{format!("Public refresh contacts {} {} without a key, chat history or files.",d.prefs.destination(r),if d.prefs.require_tor(r){"via Tor"}else{"directly"})};
            body=body.child(caption(label,cx));
        }
        if let Some(error)=d.cloud.discovery.errors.get(&r){
            body=body.child(caption(format!("{error} The current list is unchanged."),cx));
        }
        if total==0{body=body.child(caption(if listing.is_some(){"No matching models in this listing. Check the current settings or restore the bundled list."}
            else if crate::remote_models::has_listing(r){"No bundled models. Refresh to check availability and pricing."}else{"Models are listed by the connected service."},cx));}
        else{
            let source=listing.map(|list|format!("{} · {}",if list.account{"Account"}else{"Public"},list.checked.with_timezone(&chrono::Local).format("%H:%M"))).unwrap_or_else(||"Bundled".into());
            let label=match default{Some(m)=>format!("Default · {}",m.display_name),None if !entries.iter().any(|m|m.pricing.is_some())&&query.is_empty()=>"No prices supplied".into(),
                None if d.prefs.cloud.defaults.contains_key(&r)=>"Saved default unavailable".into(),None=>"Choose a model".into()};
            body=body.child(caption(format!("{source} · {} · {label}",count(total,"model","models")),cx));
            let (tools,slice)=self.cloud.models.page(&entries,self.narrow,cx);
            if total>12||!query.is_empty(){body=body.child(tools);}
            let mut list=panel(cx);
            for (i,&m) in slice.iter().enumerate(){
                if i!=0{list=list.child(divider(cx));}
                let on=default==Some(m);
                let id=m.upstream_model_id.clone();
                let context=if m.context_window==0{"Context not listed".into()}else{format!("{} context",number(m.context_window as usize))};
                let owner=if m.serving_provider.is_empty(){cloud::title(r)}else{&m.serving_provider};
                let info=format!("{owner} · {context}{}\n{}",if m.tools{" · Tools"}else{""},cloud::price(m));
                list=list.child(row(m.display_name.clone(),info,button(("route-model",i),if on{"Default"}else{"Set default"}).selected(on).disabled(on||m.pricing.is_none())
                    .on_click(cx.listener(move|s,_,w,cx|s.change(w,cx,|p|{p.cloud.defaults.insert(r,id.clone());}))),self.narrow,cx));
            }
            if !slice.is_empty(){body=body.child(list);}
        }
        body=body.child(self.cloud_controls(r,cx));
        let policy=&p.privacy_matrix.retention_policy;
        let mut details=panel(cx).p_4().gap_3();
        for (label,fact) in cloud::facts(r){
            details=details.child(v_flex().gap_1().child(caption(label,cx)).child(div().text_sm().child(fact)));
        }
        let c=p.capabilities;
        let features=[(c.streaming,"Streaming"),(c.tools,"Tools"),(c.structured_outputs,"Structured output"),(c.vision,"Vision"),(c.prompt_caching,"Prompt caching"),(c.region_filter,"Regions"),(c.upstream_cancellation,"Remote stop")];
        let supports=features.into_iter().filter_map(|(on,v)|on.then_some(v)).collect::<Vec<_>>().join(" · ");
        if !supports.is_empty(){details=details.child(caption(format!("Catalog capabilities · {supports}"),cx));}
        let src=policy.policy_source.clone();
        details=details.child(divider(cx)).child(caption(format!("Checked {} · {}",&policy.checked_at.get(..10).unwrap_or(&policy.checked_at),middle(&src,88)),cx))
            .child(h_flex().flex_wrap().gap_2()
                .child(button("copy-policy","Copy reference").on_click(move|_,_,cx|copy(src.clone(),cx)))
                .child(button("compare-here","Compare").on_click(cx.listener(move|s,_,w,cx|{
                    s.cloud.compare=vec![r];s.cloud.filter=0;s.cloud.find.update(cx,|i,cx|i.set_value("",w,cx));s.go(Area::Cloud.home(),w,cx);
                }))));
        body=body.child(section("Privacy and proof")).child(caption("These are catalog statements. Check each reply for evidence about the actual request.",cx)).child(details);
        page_scroll("route-details",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }

    fn cloud_switch(&self,id:&'static str,label:&'static str,detail:&'static str,on:bool,apply:impl Fn(&mut Options,bool)+'static,cx:&Context<Self>)->Div{
        row(label,detail,Switch::new(id).small().checked(on).accessibility_label(label)
            .on_change(cx.listener(move|s,&checked,w,cx|s.change(w,cx,|p|apply(&mut p.cloud,checked)))),self.narrow,cx)
    }

    fn cloud_controls(&self,r:Route,cx:&Context<Self>)->Div{
        use Route::*;
        let d=self.desk.read(cx);
        let o=&d.prefs.cloud;
        let mut items=vec![];
        if !matches!(provider(r).tor_support,TorSupportPolicy::BlockedByProvider|TorSupportPolicy::Required|TorSupportPolicy::NotApplicable){
            items.push(self.cloud_switch("route-tor","Require Tor","Pause this route whenever Cloak’s Tor connection is unavailable.",o.tor.contains(&r),move|o,on|toggle_set(&mut o.tor,r,on),cx));
        }
        if matches!(r,OpenRouter|Surplus|Engy){
            items.push(self.cloud_switch("zero-retention","Require zero retention","Restrict requests to hosts reporting zero retention.",o.zdr.contains(&r),move|o,on|toggle_set(&mut o.zdr,r,on),cx));
        }
        if matches!(r,OpenRouter|Malibu){
            items.push(self.cloud_switch("attribution","Identify Cloak","Let the provider know which app sent the request.",o.attribution.contains(&r),move|o,on|toggle_set(&mut o.attribution,r,on),cx));
        }
        match r{
            Near=>{
                items.push(self.cloud_switch("signature","Require a response signature","Check the signature before showing a reply.",o.near_signature,|o,v|o.near_signature=v,cx));
                items.push(self.cloud_switch("pq","Require post-quantum encryption","Use a hybrid key exchange when the service supports it. Otherwise stop.",o.near_pq,|o,v|o.near_pq=v,cx));
            }
            PrimeInference=>items.push(self.cloud_switch("prime-host","Include gateway models","The gateway and serving provider may see the prompt.",o.prime_gateway,|o,v|{
                o.prime_gateway=v;
                if !v &&cloud::models(PrimeInference).any(|m|m.gateway.is_some()&&o.defaults.get(&PrimeInference)==Some(&m.upstream_model_id)){
                    o.defaults.remove(&PrimeInference);
                }
            },cx)),
            Chutes=>items.push(self.cloud_switch("chutes-enclave","Require an attested enclave","Leave off for standard HTTPS. The serving host can read the request over standard HTTPS.",o.chutes_enclave,|o,v|o.chutes_enclave=v,cx)),
            Venice=>items.push(self.cloud_switch("venice-tiers","Show all tiers","Include models outside the private tier in live model discovery.",o.venice_all,|o,v|o.venice_all=v,cx)),
            Engy|OpenRouter=>{
                if r==Engy{
                    items.push(self.cloud_switch("toploc","Request TOPLOC proof","A returned proof needs independent verification.",o.engy_proof,|o,v|o.engy_proof=v,cx));
                }
                let (label,list)=if r==Engy{("Allowed regions",&o.regions)}else{("Allowed hosts",&o.openrouter_hosts)};
                let value=if list.is_empty(){"Any eligible destination".into()}else{list.join(", ")};
                items.push(row(label,value,button("edit-destinations","Edit…").on_click(cx.listener(move|s,_,w,cx|s.cloud_input(r,Entry::Destinations,w,cx))),self.narrow,cx));
            }
            Pearl=>{
                let choices=h_flex().flex_wrap().gap_1().children([PearlResidency::Global,PearlResidency::EnterpriseEu].into_iter().enumerate().map(|(i,region)|{
                    button(("residency",i),if i==0{"Global"}else{"EU"}).selected(o.pearl==region)
                        .on_click(cx.listener(move|s,_,w,cx|s.change(w,cx,|p|p.cloud.pearl=region)))
                }));
                items.push(row("Processing region",o.pearl.label(),choices,self.narrow,cx));
            }
            _=>{}
        }
        let mut out=v_flex().gap_2();
        if !items.is_empty(){
            let mut box_=panel(cx);
            for (i,item) in items.into_iter().enumerate(){if i>0{box_=box_.child(divider(cx));}box_=box_.child(item);}
            out=out.child(section("Routing")).child(box_);
        }
        out
    }
fn cloud_input(&self,r:Route,entry:Entry,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        let key=matches!(entry,Entry::Key);
        let regions=r==Route::Engy;
        let current=if key{String::new()}else if regions{d.prefs.cloud.regions.join(", ")}else{d.prefs.cloud.openrouter_hosts.join(", ")};
        let label=if key{"Session key"}else if regions{"Regions"}else{"Hosts"};
        let help=if key{format!("Use a {} API key for this workspace. It stays in memory until disconnected or you quit. Adding it sends nothing.",cloud::title(r))}
            else if regions{"Enter region codes separated by commas. Leave blank for all eligible regions.".into()}
            else{"Enter provider names separated by commas. Leave blank for all eligible hosts.".into()};
        let desk=self.desk.clone();
        let prior=d.cloud.keys.get(&r).map(Arc::downgrade);
        let input=cx.new(|cx|InputState::new(w,cx).masked(key).placeholder(label).default_value(current.clone()));
        let first=Cell::new(true);
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){input.update(cx,|i,cx|i.focus(w,cx));}
            let text=Zeroizing::new(input.read(cx).text().to_string());
            let d=desk.read(cx);
            let stale=if key{
                !d.prefs.effective().allows_route(r)||match (prior.as_ref(),d.cloud.keys.get(&r)){
                    (Some(a),Some(b))=>!a.ptr_eq(&Arc::downgrade(b)),
                    (None,None)=>false,
                    _=>true,
                }
            }else if regions{d.prefs.cloud.regions.join(", ")!=current}else{d.prefs.cloud.openrouter_hosts.join(", ")!=current};
            let ok=if key{!text.trim().is_empty()&&text.trim().bytes().all(|b|b.is_ascii_graphic())}
                else{text.trim().is_empty()||text.split(',').all(|s|!s.trim().is_empty()&&s.trim().bytes().all(|b|b.is_ascii_alphanumeric()||b"_-./: ".contains(&b)))};
            let (weak,field)=(weak.clone(),input.clone());
            let mut contents=v_flex().gap_3().child(div().text_sm().child(help.clone()))
                .child(Input::new(&input).aria_label(label).id("cloud-value").when(key,|i|i.mask_toggle()));
            if stale{contents=contents.child(caption("This connection changed in another window. Reopen setup.",cx).text_color(cx.theme().danger));}
            else if !text.is_empty()&&!ok{contents=contents.child(caption(if key{"Check the key for spaces."}else{"Check the list for blank entries or special characters."},cx));}
            contents=contents.child(h_flex().flex_wrap().gap_2()
                .child(button("route-cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                .child(button("route-commit",if key{"Use key"}else{"Save"}).primary().disabled(!ok||stale)
                    .on_click(move|_,w,cx|{
                        let text=Zeroizing::new(field.read(cx).text().to_string());
                        field.update(cx,|i,cx|i.set_value("",w,cx));
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|if key{
                            let value=Arc::new(Zeroizing::new(text.trim().to_owned()));
                            s.desk.update(cx,|d,cx|{d.key_changed(r,cx);d.cloud.keys.insert(r,value);cx.notify();});
                        }else{
                            let names=text.split(',').map(str::trim).filter(|s|!s.is_empty()).map(String::from).collect();
                            s.change(w,cx,|p|if regions{p.cloud.regions=names;}else{p.cloud.openrouter_hosts=names;});
                        });
                    })));
            dialog.title(dialog_heading(label)).w((w.viewport_size().width-px(24.)).min(px(450.))).p(px(14.)).child(sheet("set-route-value",w).child(contents))
        });
    }
    fn wallets(&self,cx:&Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        let policy=&d.prefs.cloud.spend;
        let mut body=stack().child(title("Wallets & Credits"))
            .child(panel(cx).child(row("Local spending limits",format!("{} per request · {} per day",format_micro_usd(policy.per_call_limit_micro_usd),format_micro_usd(policy.daily_limit_micro_usd)),
                self.link("show-usage","Usage",Area::Cloud.at("usage"),cx),self.narrow,cx)))
            .child(caption("Provider balances stay with each service. No balances have been fetched. Local estimates can differ from a provider’s bill.",cx));
        for deposit in [true,false]{
            let mut group=panel(cx);
            for (i,r) in cloud::routes().filter(|&r|cloud::uses_balance(r)==deposit).enumerate(){
                let info=r.spending(cloak_core::state::VenicePays::Key);
                if i!=0{group=group.child(divider(cx));}
                group=group.child(row(cloud::title(r),format!("{} · {}",info.0,if d.cloud.keys.contains_key(&r){"Session key added"}else{"Not connected"}),
                    self.link(format!("balance.{}",r.as_str()),"Details",Area::Cloud.at(r.as_str()),cx).accessibility_label(format!("{} billing details",cloud::title(r))),self.narrow,cx));
            }
            body=body.child(section(if deposit{"Requires a deposit or wallet"}else{"Provider accounts and credits"})).child(group);
        }
        page_scroll("balances",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }
}
enum Entry{Key,Destinations}
