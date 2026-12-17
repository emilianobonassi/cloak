use crate::{Area,Desk,Workspace,ui::*,catalog::{self,Action,downloads,free_bytes,size}};
use cloak_core::models::InstalledModelStatus;
use gpui_kit::component::progress::Progress;
use std::collections::BTreeMap;
use catalog::{Inspection,Package,Proposal};
mod review;
mod details;
mod readiness;
mod sharing;
mod compare;
mod pins;
mod hub;
use compare::{Trial,Variant};

#[derive(Clone,Copy,Default,PartialEq)]
enum Filter{#[default]All,Installed,Ready,Suggested,Vision,Adapters}

pub struct ModelView {
    search:Entity<InputState>,
    observed:Browse,
    pins:Browse,
    hub:hub::Hub,
    pub server:crate::server_view::LocalServer,
    filter:Filter,
    picker:Option<Task<()>>,
    inspection:Option<Result<Inspection,String>>,
    inspection_page:usize,
    selection_issue:Option<String>,
    expanded_source:Option<usize>,
    share:Option<sharing::Share>,
    checking:Option<(u64,u64)>,
    expanded:BTreeMap<String,Option<(std::path::PathBuf,String)>>,
    compare:Vec<Variant>,
    trial:Trial,
    page:usize,
}

impl ModelView {
    pub fn leave(&mut self){
        self.server.stop();
        self.hub.stop();
        self.trial.stop();
        self.picker=None;
        self.checking=None;
        self.inspection=None;
        self.selection_issue=None;
        self.expanded_source=None;
        self.share=None;
        self.expanded.clear();
    }

    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self {
        let search=cx.new(|cx|InputState::new(w,cx).placeholder("Find a model"));
        cx.subscribe_in(&search,w,|s,_,e,_,cx|if matches!(e,InputEvent::Change){s.model_view.page=0;cx.notify();}).detach();
        Self{hub:hub::Hub::new(w,cx),server:crate::server_view::LocalServer::new(w,cx),observed:Browse::new(w,cx),pins:Browse::new(w,cx),search,filter:Filter::All,picker:None,inspection:None,inspection_page:0,selection_issue:None,expanded_source:None,share:None,checking:None,expanded:BTreeMap::new(),compare:vec![],trial:Trial::new(w,cx),page:0}
    }
}

fn actions(cx:&App)->Div{
    h_flex().w_full().min_w_0().flex_row_dir(cx).justify_flex_start().flex_wrap().gap_2()
}

fn gib(bytes:u64)->f64 {bytes as f64/1073741824.}

fn display(model:&InstalledModelStatus)->String{
    if model.spec.display_name.trim().is_empty(){model.spec.manifest_name.clone()}else{model.spec.display_name.clone()}
}

fn runtime_details(model:&crate::inference::LocalModel,d:&Desk)->String{
    let origin=|path:&std::path::Path|if path.starts_with(&d.models.root){"This desk"}else{"Shared library"};
    let mut text=format!("{} · {}",origin(model.dir()),model.worker_name());
    if let (Some(id),Some(path))=(model.adapter_id(),model.adapter()){text+=&format!("\nAdapter · {id} · {}",origin(path));}
    text
}

fn ready_label(d:&Desk,m:&InstalledModelStatus)->&'static str {
    if let Some(job)=&d.catalog.active && job.id==m.spec.id{
        if job.stopping(){"Stopping"}else{job.status}
    }else if m.installed {
        if d.models.failed.contains(&m.spec.id) {"Verification failed"}
        else if !d.models.has_engine(&m.spec.id) {"Runtime needed"}
        else if d.models.folder_issue(&m.spec.id).is_some(){"Custom folder"}
        else if d.catalog.verified.contains_key(&m.spec.id){if d.models.location(&m.spec.id)!=d.models.root{"Shared · Verified"}else{"Verified"}}
        else if d.models.location(&m.spec.id)!=d.models.root{"Shared"}
        else{"Installed"}
    }else if m.has_partials{"Paused"}
    else if !d.models.has_engine(&m.spec.id){"Runtime needed"}
    else if d.models.suggested.contains(&m.spec.id){"Suggested"}
    else{"Available"}
}

impl Workspace {
    fn memory_panel(&self,cx:&Context<Self>)->Div {
        let d=self.desk.read(cx);
        let snapshot=d.engine.memory.snapshot();
        let resident=d.engine.resident();
        let slot=snapshot.resident_heavy_slots.first();
        let ram=d.models.ram.map_or_else(||"Unknown RAM".into(),|g|format!("{g} GiB RAM"));
        let disk=free_bytes(&d.host.root).map_or_else(String::new,|b|format!(" · {} free on disk",size(b)));
        let cap=snapshot.memory_budget_bytes.filter(|n|*n>0);
        let used=snapshot.total_estimated_bytes;
        let mut card=panel(cx).p_4().gap_2().child(h_flex().flex_row_dir(cx).w_full().min_w_0().gap_2()
            .child(icon(Glyph::Cpu).flex_shrink_0().text_color(cx.theme().link))
            .child(section(format!("{} · {ram}",d.models.backend.label())).flex_1().min_w_0()))
            .child(caption(format!("{} ready{disk}",count(d.models.ready().count(),"model","models")),cx));
        if let Some(current)=resident {
            let model=&current.model;
            let busy=slot.is_some_and(|s|s.in_flight>0);
            let status=if current.loaded_at.is_none(){"Loading"}else if busy{"In use"}else{"Loaded"};
            let mut details=runtime_details(model,d);
            if let Some(time)=current.loaded_at{details+=&format!(" · since {}",time.format("%H:%M:%S"));}
            card=card.child(divider(cx).mx_0()).child(h_flex().flex_row_dir(cx).w_full().flex_wrap().gap_2().justify_between()
                .child(section(format!("{status} · {}",d.models.label(model.id()))).min_w_0().max_w_full())
                .child(button("unload","Unload").disabled(busy||current.loaded_at.is_none())
                    .on_click(cx.listener(|s,_,_,cx|s.desk.read(cx).engine.unload()))))
                .child(caption(details,cx));
            let tuning=model.profile.as_ref().map(|profile|profile.summary())
                .unwrap_or_else(||format!("{} context tokens · Model defaults",number(model.context() as usize)));
            card=card.child(caption(tuning,cx));
            if let Some(reported)=current.reported{
                card=card.child(caption(format!("Last reply reported {}",middle(&reported,86)),cx));
            }
        }
        if let Some(budget)=cap{
            if used>0{card=card.child(Progress::new("model-memory").accessibility_label("Estimated memory use")
                .value((used as f32*100./budget as f32).min(100.)));}
            let text=if used>0{format!("{:.1} of {:.1} GiB model budget · Estimated",gib(used),gib(budget))}
                else{format!("{:.1} GiB model budget · No local model loaded",gib(budget))};
            card=card.child(caption(text,cx));
        }else if used==0{
            card=card.child(caption("No local model loaded. Memory budget unknown.",cx));
        }
        let label=match d.prefs.model_retention{
            crate::inference::Retention::AfterReply=>"Unload after each reply".into(),
            choice=>format!("Unload after {} idle",choice.label()),
        };
        card.child(h_flex().flex_row_dir(cx).w_full().child(Button::new("model-retention").ghost()
            .h_auto().p_1().min_w_0().max_w_full().accessibility_label(label.clone())
            .child(icon(Glyph::Clock).flex_shrink_0()).child(div().min_w_0().text_sm().whitespace_normal().child(label))
            .tooltip("Change when local models leave memory")
            .on_click(cx.listener(|s,_,w,cx|s.open_setting("general","chat",w,cx)))))
    }

    fn model_job_for(&self,key:&str,cx:&Context<Self>)->Option<Div>{
        if self.desk.read(cx).catalog.report.as_ref().is_some_and(|(owner,_)|owner!=key){return None;}
        self.model_job(cx)
    }

    pub(crate) fn model_job(&self,cx:&Context<Self>)->Option<Div>{
        let d=self.desk.read(cx);
        if let Some(job)=&d.catalog.active{
            let network=job.network;
            let stopping=job.stopping();
            Some(panel(cx).gap_2().p_4().child(section(format!("{} · {}",job.status,job.name))).child(caption(job.progress_note().to_string(),cx))
                .child(Progress::new("download-progress").accessibility_label("Model file progress")
                    .loading(job.percent==0. || job.percent>=100.).value(job.percent))
                .child(h_flex().child(button("pause-model",if network{"Pause"}else{"Cancel"}).disabled(stopping).on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{
                    if let Some(job)=&d.catalog.active{job.stop();}cx.notify();
                }))))))
        }else {d.catalog.report.as_ref().map(|(_,text)|panel(cx).child(row(text.clone(),"",
            h_flex().flex_row_dir(cx).gap_2().flex_wrap()
                .when_some(d.catalog.issue.clone(),|v,(key,subject)|v.child(self.model_draft("model-issue-help",key,subject,cx)))
                .when_some(d.catalog.exported.clone(),|v,path|{
                    let folder=path.clone();
                    v.child(button("show-export","Show folder").on_click(move|_,_,cx|cx.reveal_path(&folder)))
                        .child(button("review-export","Review copy").on_click(cx.listener(move|s,_,w,cx|{
                            s.go(Area::Local.at("models"),w,cx);
                            s.inspect_path(path.clone(),cx);
                        })))
                })
                .child(tool("dismiss-result",Glyph::X,"Dismiss result").on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{
                    d.catalog.report=None;d.catalog.exported=None;d.catalog.issue=None;cx.notify();
                })))),self.narrow,cx)))}
    }

    pub fn local_overview(&self,cx:&mut Context<Self>)->AnyElement {
        let d=self.desk.read(cx);
        let device=if cfg!(target_os="macos"){"On this Mac"}else{"On this computer"};
        let first=if d.prefs.default_model.is_empty(){d.models.ready().next()}else{d.models.get(&d.prefs.default_model)};
        let available=first.is_some_and(|m|d.models.runnable(m));
        let label=first.map_or_else(||if d.prefs.default_model.is_empty(){"Choose a local model".to_string()}else{"Your default model is missing".into()},|m|display(m));
        let (local,shared)=d.models.packages().iter().filter(|p|p.dir.is_some()).fold((0u64,0u64),|(local,shared),p|{
            if p.shared(&d.models){(local,shared.saturating_add(p.bytes()))}else{(local.saturating_add(p.bytes()),shared)}
        });
        let disk=if shared>0{format!("{} in this desk · {} shared",size(local),size(shared))}else{format!("{} in this desk",size(local))};
        let mut body=stack().child(title(device)).child(self.memory_panel(cx))
            .when_some(self.model_job(cx),|v,j|v.child(j))
            .child(panel(cx).child(row(label,if available{"Ready for a conversation on this device."}else{"Install a model or open one you already have."},
                self.link("local-chat",if available{"New chat"}else{"Models"},if available{Area::Chat.home()}else{Area::Local.at("models")},cx).primary(),self.narrow,cx))
                .child(divider(cx))
                .child(row("Model library",disk,self.link("models","Manage",Area::Local.at("models"),cx),self.narrow,cx)));
        let folders=d.chats.items.values().filter_map(|c|c.project.as_ref()).filter(|p|p.attached()).map(|p|&p.identity).collect::<std::collections::BTreeSet<_>>();
        body=body.child(section("Your context")).child(panel(cx)
            .child(row("AI Profile",format!("{} enabled",count(d.profile.items.iter().filter(|i|d.profile.active(i)).count(),"item","items")),self.link("edit-profile","Edit",Area::Local.at("profile"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Project access",format!("{} connected",count(folders.len(),"folder","folders")),self.link("local-projects","Review",Area::Local.at("access"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Search local files","Find a passage and ask a question with the source attached.",self.link("local-files","Search",Area::Local.at("files"),cx),self.narrow,cx)))
            .child(caption(format!("{} · Settings apply across all windows",d.prefs.network()),cx));
        page_scroll("local-summary",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }

    pub fn models_page(&self,cx:&mut Context<Self>)->AnyElement{
        if let Some(key)=self.route.detail.as_deref().and_then(|v|v.strip_prefix("readiness.")){return self.offline_readiness(key,cx);}
        if self.route.detail.as_deref()==Some("servers"){return self.server_page(cx);}
        if self.route.detail.as_deref()==Some("apple"){return self.apple_page(cx);}
        if self.route.detail.as_deref()==Some("hub"){return self.hub_page(cx);}
        if self.route.detail.as_deref()==Some("pins"){return self.model_pins(cx);}
        if self.route.detail.as_deref()==Some("compare"){return self.model_trial_page(cx);}
        if let Some(id)=&self.route.detail{return self.model_info(id,cx);}
        let d=self.desk.read(cx);
        let state=&self.model_view;
        let query=state.search.read(cx).value().to_lowercase();
        let filtered=d.models.items.iter().filter(|m|match state.filter{
            Filter::All=>true,Filter::Installed=>m.installed,Filter::Ready=>d.models.runnable(m),
            Filter::Suggested=>d.models.suggested.contains(&m.spec.id)&&d.models.has_engine(&m.spec.id),
            Filter::Vision=>m.spec.has_mmproj,Filter::Adapters=>m.spec.unfiltered_lora.is_some(),
        }).filter(|m|query.split_whitespace().all(|s|[&m.spec.display_name,&m.spec.id,&m.spec.repo,&m.spec.engine,&m.spec.license,&m.spec.role_title]
            .iter().any(|v|v.to_lowercase().contains(s)))).collect::<Vec<_>>();
        let mut body=stack().gap_3().child(title("Models")).child(self.memory_panel(cx)).when_some(self.model_job(cx),|v,j|v.child(j))
            .child(h_flex().flex_row_dir(cx).justify_flex_start().flex_wrap().gap_2()
                .child(self.link("model-hub","Hugging Face",Area::Local.at("models").detail("hub"),cx))
                .child(self.ready_link(&d.local_default(),cx))
                .child(self.link("model-pins","Pinned models",Area::Local.at("models").detail("pins"),cx))
                .child(button("inspect-model","Inspect files…").disabled(state.picker.is_some())
                    .on_click(cx.listener(|s,_,_,cx|s.inspect_model(None,None,cx))))
                .child(button("rescan","Refresh").disabled(d.catalog.active.is_some()).on_click(cx.listener(|s,_,_,cx|{
                    s.desk.update(cx,|d,cx|{d.catalog.verified.clear();d.catalog.report=None;d.rescan(cx);});
                })))
                .child(self.link("view-perf","Usage",Area::Local.at("benchmarks"),cx))
                .when(cfg!(target_os="macos"),|v|v.child(button("apple-model","Apple Intelligence").on_click(cx.listener(|s,_,w,cx|s.open_apple(w,cx)))))
                .child(self.link("server-list","Local servers",Area::Local.at("models").detail("servers"),cx))
                .child(self.link("model-swarm","OpenFace",Area::Local.at("swarm"),cx)))
            .when_some(self.inspection_panel(cx),|v,p|v.child(p));
        if !state.compare.is_empty(){body=body.child(self.comparison_strip(cx));}
        body=body.child(search("find-model",&state.search,"Search models, engines or licenses"))
            .child(h_flex().flex_row_dir(cx).justify_flex_start().gap_1().flex_wrap().children([(Filter::All,"All"),(Filter::Installed,"On disk"),(Filter::Ready,"Ready"),(Filter::Suggested,"Suggested"),(Filter::Vision,"Vision"),(Filter::Adapters,"Adapters")].into_iter()
                .enumerate().map(|(ix,(filter,label))|button(("model-filter",ix),label).ghost().selected(state.filter==filter)
                    .on_click(cx.listener(move|s,_,_,cx|{s.model_view.filter=filter;s.model_view.page=0;cx.notify();}))))
                .child(caption(count(filtered.len(),"model","models"),cx)));
        let pages=filtered.len().div_ceil(18);
        let page=state.page.min(pages.saturating_sub(1));
        let mut list=panel(cx);
        for (ix,m) in filtered.iter().skip(page*18).take(18).enumerate(){
            if ix>0{list=list.child(divider(cx));}
            let spec=&m.spec;
            let id=spec.id.clone();
            let selected=state.compare.iter().any(|choice|choice.id==id);
            let default=d.prefs.default_model==id;
            let title=if default{format!("{} · Default",display(m))}else{display(m)};
            let status=format!("{} · {} · {} GiB memory{}",ready_label(d,m),size(spec.total_bytes),spec.memory_gib,if spec.has_mmproj{" · Vision"}else{""});
            let control=h_flex().flex_row_dir(cx).justify_flex_start().gap_2().flex_wrap()
                .child(button(format!("model.{id}"),"Details").on_click(cx.listener({
                    let id=id.clone();
                    move|s,_,w,cx|s.go(Area::Local.at("models").detail(id.clone()),w,cx)
                })))
                .child(button(format!("compare.{id}"),if selected{"Remove"}else{"Compare"}).ghost().selected(selected)
                    .disabled(!selected&&state.compare.len()==2).on_click(cx.listener(move|s,_,w,cx|{
                        let mut choices=s.model_view.compare.clone();
                        if selected{choices.retain(|other|other.id!=id);}else{choices.push(Variant::new(&id,false));}
                        s.select_models(choices,!selected&&s.model_view.compare.len()==1,w,cx);
                    })));
            list=list.child(row(title,status,control,self.narrow,cx));
        }
        if d.models.items.is_empty(){list=list.child(row("The model catalog is empty","Refresh to check the bundled list and model files.",
            button("reload-catalog","Refresh").on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.rescan(cx)))),self.narrow,cx));}
        else if filtered.is_empty(){list=list.child(row("No matching models","Change your search or filter.",
            button("clear-model-search","Show all").on_click(cx.listener(|s,_,w,cx|{
                s.model_view.filter=Filter::All;s.model_view.page=0;s.model_view.search.update(cx,|input,cx|input.set_value("",w,cx));cx.notify();
            })),self.narrow,cx));}
        body=body.child(list);
        if pages>1{body=body.child(self.model_paging(page,pages,false,cx));}
        page_scroll("model-library",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }

    fn model_paging(&self,page:usize,pages:usize,review:bool,cx:&Context<Self>)->Div{
        let change=|next|cx.listener(move|s:&mut Workspace,_,_,cx|{
            if review{s.model_view.expanded_source=None;s.model_view.inspection_page=next;}else{s.model_view.page=next;}
            s.scroll.set_offset(point(px(0.),px(0.)));
            cx.notify();
        });
        let prefix=if review{"review"}else{"models"};
        actions(cx)
            .child(tool(format!("{prefix}-previous"),chevron(false,cx),"Previous page").disabled(page==0)
                .on_click(change(page.saturating_sub(1))))
            .child(caption(format!("{} of {pages}",page+1),cx))
            .child(tool(format!("{prefix}-next"),chevron(true,cx),"Next page").disabled(page+1>=pages)
                .on_click(change(page+1)))
    }

    pub fn performance_page(&self,cx:&mut Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        #[derive(Default)]
        struct Replies { count:usize,ms:u64,input:u64,output:u64 }
        let mut recorded=BTreeMap::<(String,String,Option<bool>,Option<String>),Replies>::new();
        for turn in d.chats.items.values().flat_map(|c|&c.turns){
            let Some(stats)=turn.performance.as_ref().filter(|p|!p.copied) else{continue;};
            let entry=recorded.entry((stats.requested.clone(),stats.reported.clone(),stats.adapter,stats.model_profile.as_ref().map(|p|p.summary()))).or_default();
            entry.count+=1;
            entry.ms+=stats.elapsed_ms;
            entry.input+=turn.usage.prompt_tokens;
            entry.output+=turn.usage.completion_tokens;
        }
        let mut body=stack().child(title("Benchmarks")).child(self.memory_panel(cx))
            .child(section("Observed performance"))
            .child(caption("Completed local chat replies include wait time, model loading and project work. Temporary chats count until quit. Copied turns and model comparisons are excluded.",cx));
        let mut list=panel(cx);
        let browse=&self.model_view.observed;
        let query=browse.query(cx);
        if recorded.is_empty() {
            list=list.child(row("No replies measured yet","Send a local message to see how long a reply takes.",self.link("perf-chat","New chat",Area::Chat.home(),cx),self.narrow,cx));
        }
        let rows=recorded.iter().filter_map(|((requested,reported,adapter,profile),replies)|{
            let selected=if !requested.trim().is_empty(){d.models.label(requested.trim())}
                else if !reported.trim().is_empty(){d.models.answer_label(reported.trim())}
                else{"Unidentified model".into()};
            let variant=match adapter{Some(true)=>" · Adapter",Some(false)=>"",None=>" · Earlier record"};
            let mut name=format!("{selected}{variant}");
            if let Some(profile)=profile{name.push_str(&format!(" · {profile}"));}
            query.split_whitespace().all(|word|[&name,reported,requested].iter().any(|v|v.to_lowercase().contains(word))).then_some((name,reported,replies))
        }).collect::<Vec<_>>();
        let (tools,visible)=browse.page(&rows,self.narrow,cx);
        if !recorded.is_empty() && (recorded.len()>1||!query.is_empty()){body=body.child(tools);}
        for (index,(name,reported,replies)) in visible.iter().enumerate(){
            let n=replies.count;
            let detail=if replies.input+replies.output==0{count(n,"reply","replies")}else{
                format!("{} · {} in · {} out",count(n,"reply","replies"),count(replies.input as usize,"token","tokens"),count(replies.output as usize,"token","tokens"))
            };
            let average=replies.ms as f64/1000. / n as f64;
            if index>0{list=list.child(divider(cx));}
            let identity=if reported.trim().is_empty(){"No reported model".to_string()}else{format!("Reported · {reported}")};
            list=list.child(row(name.clone(),format!("{identity}\n{detail}"),section(format!("{average:.1} s average")).min_w_0().max_w_full(),self.narrow,cx));
        }
        body=body.when(!visible.is_empty()||recorded.is_empty(),|v|v.child(list)).child(h_flex().gap_2().flex_wrap()
            .child(self.link("perf-library","Compare models",Area::Local.at("models"),cx))
            .when(!recorded.is_empty(),|v|v.child(button("copy-observed","Copy all totals").on_click(cx.listener(move|s,_,_,cx|{
                let summary=recorded.iter().map(|((requested,reported,adapter,profile),replies)|serde_json::json!({
                    "selected":requested,"reported":reported,"adapter":adapter,"settings":profile,"replies":replies.count,
                    "elapsedMs":replies.ms,"inputTokens":replies.input,"outputTokens":replies.output,
                })).collect::<Vec<_>>();
                if let Ok(text)=serde_json::to_string_pretty(&summary){copy(text,cx);s.notice("Copied model names, settings and totals without message text.",cx);}
            })))));
        page_scroll("performance",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }
}
