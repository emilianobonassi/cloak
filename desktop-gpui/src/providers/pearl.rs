//! Cloud and pasted model lists never share a default. Region or catalog changes
//! reset the matching rows and the selection. Schema drafts omit sample outputs.
use super::*;
use crate::{cloud::Route,remote_models::Listing};
use cloak_core::pearl::{self as api,PearlResidency as Region,PearlModelRecord as Model,PearlCapability as Cap};
use gpui_kit::component::input::{Textarea,TextareaState};
use serde_json::{Value,json};

const PEARL:Route=Route::Pearl;

#[derive(Clone,Copy,PartialEq)]
enum Tab{Cloud,Paste,Json}
#[derive(Clone,Copy,PartialEq)]
enum Sort{Price,Window,Name}

fn capability(c:Cap)->&'static str{
    match c{
        Cap::Chat=>"Chat",Cap::Completions=>"Completions",Cap::Vision=>"Vision",Cap::Tools=>"Tools",
        Cap::Reasoning=>"Reasoning",Cap::StructuredJson=>"JSON",
    }
}
fn capabilities(model:&Model)->String{model.capabilities.iter().copied().map(capability).collect::<Vec<_>>().join(" · ")}
fn context(model:&Model)->String{
    model.context_window.map_or_else(||"Context unknown".into(),|n|format!("{} context",number(n as usize)))
}
fn from_cloud(source:&Listing)->Vec<Model>{
    source.entries.iter().map(|m|{
        let mut caps=vec![Cap::Chat];
        if m.tools{caps.push(Cap::Tools);}
        if m.reasoning{caps.push(Cap::Reasoning);}
        let pricing=m.pricing.as_ref();
        Model{id:m.upstream_model_id.clone(),owned_by:Some(m.serving_provider.clone()),
            context_window:(m.context_window>0).then_some(m.context_window),
            max_output_tokens:(m.max_output>0).then_some(m.max_output),
            quantization:None,input_usd_per_mtok:pricing.and_then(|p|p.input_usd_per_mtok),
            output_usd_per_mtok:pricing.and_then(|p|p.output_usd_per_mtok),
            cached_input_usd_per_mtok:pricing.and_then(|p|p.cached_input_usd_per_mtok),
            capabilities:caps,supported_parameters:vec![],created:None}
    }).collect()
}

#[derive(Clone,Copy)]
struct Size{input:u32,cached:u32,output:u32}
impl Size{
    fn total(self,m:&Model)->Option<f64>{
        let terms=[(self.input-self.cached,m.input_usd_per_mtok),(self.cached,m.cached_input_usd_per_mtok),(self.output,m.output_usd_per_mtok)];
        let mut total=0.;
        for (tokens,cost) in terms{
            if tokens>0{total+=f64::from(tokens)*cost?/1_000_000.;}
        }
        total.is_finite().then_some(total)
    }
    fn limit(self,m:&Model)->Option<&'static str>{
        if m.context_window.is_some_and(|n|u64::from(self.input)+u64::from(self.output)>n){
            Some("Over context")
        }else if m.max_output_tokens.is_some_and(|n|u64::from(self.output)>n){
            Some("Over output limit")
        }else{None}
    }
    fn summary(self,m:&Model)->String{
        if let Some(issue)=self.limit(m){return issue.into();}
        self.total(m).map_or("Price unknown".into(),dollars)
    }
}

#[derive(Default)]
struct Catalog{
    models:Arc<Vec<Model>>,
    words:Vec<String>,
    top:UniformListScrollHandle,
    visible:Arc<Vec<usize>>,
    selected:Option<usize>,
    return_at:Point<Pixels>,
}
impl Catalog{
    fn new(models:Vec<Model>)->Self{
        let words=models.iter().map(|m|format!("{} {} {} {} {}",m.id,m.owned_by.as_deref().unwrap_or(""),
            capabilities(m),m.supported_parameters.join(" "),m.quantization.as_deref().unwrap_or("")).to_lowercase()).collect();
        Self{models:Arc::new(models),words,..Default::default()}
    }
}

pub(super) struct Pearl{
    tab:Tab,network:bool,region:Region,listing:Option<Arc<Listing>>,cloud:Catalog,
    pasted:Option<Catalog>,raw:Entity<TextareaState>,error:Option<String>,
    query:Entity<InputState>,input:Entity<InputState>,output:Entity<InputState>,cached:Entity<InputState>,sort:Sort,filter:Option<Cap>,
    schema:Entity<TextareaState>,sample:Entity<TextareaState>,validation:Option<Result<Report,String>>,
}
impl Pearl{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let query=filter_field("Find model",w,cx);
        let input=field("2000","Input",w,cx);
        let output=field("500","Output",w,cx);
        let cached=field("0","Cached",w,cx);
        for f in [&query,&input,&output,&cached]{
            cx.subscribe(f,|s,_,e,cx|if matches!(e,InputEvent::Change){s.work.providers.pearl.filter(cx);cx.notify();}).detach();
        }
        let mut editor=|text:&'static str|cx.new(|cx|TextareaState::new(w,cx).placeholder(text).auto_grow(4,10));
        let raw=editor("Model JSON");
        let sample=editor("Output");
        let schema=editor("Schema");
        cx.subscribe(&raw,|s,_,e,cx|if matches!(e,InputEvent::Change){
            let p=&mut s.work.providers.pearl;
            p.pasted=None;p.error=None;
            if s.route.area==Area::Work&&s.route.key=="pearl"&&p.tab==Tab::Paste{s.work.stop();}
            cx.notify();
        }).detach();
        for f in [&schema,&sample]{
            cx.subscribe(f,|s,_,e,cx|if matches!(e,InputEvent::Change){
                s.work.providers.pearl.validation=None;
                if s.route.area==Area::Work&&s.route.key=="pearl"&&s.work.providers.pearl.tab==Tab::Json{s.work.stop();}
                cx.notify();
            }).detach();
        }
        Self{tab:Tab::Cloud,network:false,region:Region::Global,listing:None,cloud:Catalog::default(),pasted:None,
            raw,error:None,query,input,output,cached,sort:Sort::Price,filter:None,schema,sample,validation:None}
    }
    pub(super) fn sync(&mut self,d:&crate::Desk,cx:&App){
        let region=d.prefs.cloud.pearl;
        let list=d.prefs.listings.get(&PEARL);
        if region==self.region&&match (&self.listing,list){(Some(a),Some(b))=>Arc::ptr_eq(a,b),(None,None)=>true,_=>false}{return;}
        self.network=false;self.region=region;
        self.listing=list.cloned();
        self.cloud=Catalog::new(list.map_or_else(Vec::new,|l|from_cloud(l)));
        if self.tab==Tab::Cloud{self.filter(cx);}
    }
    fn size(&self,cx:&App)->Option<Size>{
        let n=|f:&Entity<InputState>|f.read(cx).value().trim().parse::<u32>().ok();
        let size=Size{input:n(&self.input)?,cached:n(&self.cached)?,output:n(&self.output)?};
        (size.cached<=size.input&&(size.input>0||size.output>0)).then_some(size)
    }
    fn current(&mut self)->Option<&mut Catalog>{
        match self.tab{Tab::Cloud=>Some(&mut self.cloud),Tab::Paste=>self.pasted.as_mut(),Tab::Json=>None}
    }
    fn filter(&mut self,cx:&App){
        let query=self.query.read(cx).value().to_lowercase();
        let terms=query.split_whitespace().collect::<Vec<_>>();
        let size=self.size(cx);
        let (filter,sort)=(self.filter,self.sort);
        let Some(data)=self.current()else{return};
        let cost=|m:&Model|size.and_then(|s|s.total(m)).unwrap_or(f64::INFINITY);
        let models=&data.models;
        let mut visible=(0..models.len()).filter(|i|{
            filter.is_none_or(|cap|models[*i].capabilities.contains(&cap))&&terms.iter().all(|key|data.words[*i].contains(key))
        }).collect::<Vec<_>>();
        visible.sort_by(|a,b|{
            let (a,b)=(&models[*a],&models[*b]);
            let compare=match sort{
                Sort::Price=>size.and_then(|s|s.limit(a)).is_some().cmp(&size.and_then(|s|s.limit(b)).is_some())
                    .then_with(||cost(a).total_cmp(&cost(b))),
                Sort::Window=>b.context_window.cmp(&a.context_window),
                Sort::Name=>std::cmp::Ordering::Equal,
            };
            compare.then_with(||a.id.cmp(&b.id))
        });
        if data.selected.is_some_and(|i|!visible.contains(&i)){data.selected=None;}
        data.top=Default::default();
        data.visible=Arc::new(visible);
    }
    pub(super) fn open(&mut self,text:&str,w:&mut Window,cx:&mut Context<Workspace>){
        self.tab=Tab::Json;self.validation=None;
        self.schema.update(cx,|v,cx|v.set_value(text.to_owned(),w,cx));
    }
}


impl Workspace{
    pub(super) fn pearl(&self,body:Div,cx:&Context<Self>)->Div{
        let p=&self.work.providers.pearl;
        let tabs=select("pearl-tab",&[(Tab::Cloud,"Models"),(Tab::Paste,"Inspect list"),(Tab::Json,"Check JSON")],p.tab,cx,
            |s,tab,_,cx|{
                s.work.stop();
                let p=&mut s.work.providers.pearl;
                p.tab=tab;
                if tab==Tab::Cloud&&matches!(p.filter,Some(Cap::Vision|Cap::StructuredJson)){p.filter=None;}
                p.filter(cx);
                s.scroll.set_offset(point(px(0.),px(0.)));
            });
        let body=body.child(tabs);
        match p.tab{
            Tab::Cloud=>self.pearl_cloud(body,cx),
            Tab::Paste=>self.pearl_paste(body,cx),
            Tab::Json=>self.pearl_json(body,cx),
        }
    }
    fn pearl_cloud(&self,body:Div,cx:&Context<Self>)->Div{
        let p=&self.work.providers.pearl;
        let d=self.desk.read(cx);
        let region=d.prefs.cloud.pearl;
        let in_flight=d.cloud.discovery.busy(PEARL);
        let open=d.connection(PEARL).is_some()&&region!=Region::EnterpriseCustom;
        let network=if d.prefs.require_tor(PEARL){"via Tor"}else{"directly"};
        let location=match region{
            Region::Global=>api::PEARL_GLOBAL_BASE_URL,
            Region::EnterpriseEu=>api::PEARL_EU_BASE_URL,
            Region::EnterpriseCustom=>"Custom host unavailable",
        };
        let toggle=button("pearl-show-network",if p.network{"Collapse"}else{"Connection"}).on_click(cx.listener(|s,_,_,cx|{
            let p=&mut s.work.providers.pearl;p.network=!p.network;cx.notify();
        }));
        let label=p.listing.as_ref().map(|list|{
            let source=if list.account{"Account list"}else{"Public list"};
            let age=Utc::now().signed_duration_since(list.checked).num_seconds();
            let age_note=if (0..=api::PEARL_CATALOG_TTL_SECS as i64).contains(&age){""}else{" · Refresh to check prices"};
            format!("{} · {source} · {}{age_note}",region.label(),stamp(list.checked))
        });
        if let Some(label)=&label&&!p.network&&!in_flight&&!d.cloud.discovery.errors.contains_key(&PEARL){
            let toolbar=line().justify_between().child(caption(label.clone(),cx).min_w_0().max_w_full()).child(toggle);
            return self.pearl_catalog(body.child(toolbar),&p.cloud,cx);
        }
        let regions=select("pearl-region",&[(Region::Global,"Global"),(Region::EnterpriseEu,"Enterprise EU")],region,cx,
            |s,r,w,cx|s.change(w,cx,|p|p.cloud.pearl=r));
        let mut controls=line().child(self.link("pearl-settings","Cloud",Area::Cloud.at(PEARL.as_str()),cx));
        let mut card=panel(cx).p_3().gap_2().child(section("Processing region"))
            .child(regions).child(caption(format!("{location} · Applies to all Pearl chats. Pearl can read prompts. Prompt storage is unknown."),cx));
        if open||in_flight{
            let label=if in_flight{"Stop refresh"}else{"Refresh publicly"};
            controls=controls.child(button("pearl-refresh",label).primary()
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{
                    if d.cloud.discovery.busy(PEARL)==in_flight&&d.prefs.cloud.pearl==region{d.refresh_listing(PEARL,false,cx);}
                }))));
            card=card.child(caption(format!("Refresh updates Cloud’s list {network} without a key, prompts or files."),cx));
        }else{
            let message=if !d.prefs.effective().allows_route(PEARL){
                controls=controls.child(self.link("pearl-general","General",Area::Settings.home(),cx));
                "Choose Allow cloud for public model lookups. You can still inspect a list or check JSON locally."
            }else if region==Region::EnterpriseCustom{"Choose Global or Enterprise EU for public models."}
            else{"Start Tor in Cloud before refreshing the list."};
            card=card.child(caption(message,cx));
        }
        card=card.child(controls.when(label.is_some()&&!in_flight&&!d.cloud.discovery.errors.contains_key(&PEARL),|bar|bar.child(toggle)));
        if let Some(error)=d.cloud.discovery.errors.get(&PEARL){
            let suffix=if p.listing.is_some(){" The previous list is unchanged."}else{""};
            card=card.child(caption(format!("{error}{suffix}"),cx).text_color(cx.theme().danger));
        }
        if in_flight{card=card.child(caption("Reading Pearl’s model list…",cx));}
        let Some(label)=label else{
            if in_flight{return body.child(card);}
            return body.child(card).child(section("No model list loaded"))
                .child(caption("Open Cloud for connection options. Inspect list reads a saved /models response offline.",cx));
        };
        card=card.child(caption(label,cx));
        self.pearl_catalog(body.child(card),&p.cloud,cx)
    }

    fn pearl_import(&mut self,file:bool,w:&mut Window,cx:&mut Context<Self>){
        if self.work.busy(){self.work.stop();cx.notify();return;}
        let p=&mut self.work.providers.pearl;
        p.error=None;
        let raw=if file{Vec::new()}else{p.raw.read(cx).value().as_bytes().to_vec()};
        let region=p.region;
        let picker=file.then(||work_file("Open model list",cx));
        let root=self.desk.read(cx).host.root.clone();
        self.read_work(w,cx,async move{
            let bytes=if let Some(picker)=picker{
                let Some(path)=picker.await? else{return Ok(None)};
                if !path.extension().is_some_and(|s|s.eq_ignore_ascii_case("json")){return Err("Choose a JSON model list.".into());}
                let (_,bytes)=cloak_core::taskmarket::read_safe_mcp_staging_bytes(&root,&path,1<<20,false)
                    .map_err(|_|"Choose a readable, public JSON list up to 1 MiB.")?;
                bytes
            }else{raw};
            let data=api::parse_models_response(&bytes,region,String::new(),String::new(),Utc::now())
                .map_err(|_|"Use a JSON array of models, or an object with a data array.".to_owned())?;
            Ok(Some(data.models))
        },|s,result,_,cx|{
            let p=&mut s.work.providers.pearl;
            match result{
                Ok(Some(data))=>{p.pasted=Some(Catalog::new(data));p.filter(cx);s.scroll.set_offset(point(px(0.),px(0.)));}
                Ok(None)=>{},
                Err(error)=>{p.error=Some(error);s.scroll.scroll_to_bottom();}
            }
        });
    }
    fn pearl_paste(&self,body:Div,cx:&Context<Self>)->Div{
        let p=&self.work.providers.pearl;
        if let Some(data)=&p.pasted{
            if data.selected.is_some(){return self.pearl_catalog(body.child(caption("Local preview · Cloud defaults stay unchanged.",cx)),data,cx);}
            let edit=button("pearl-edit","Back to input").on_click(cx.listener(|s,_,_,cx|{
                s.work.providers.pearl.pasted=None;cx.notify();
            }));
            let card=panel(cx).p_3().gap_2()
                .child(section(format!("Local preview · {}",count(data.models.len(),"model","models"))))
                .child(caption("Prices and capabilities come from your list. Cloud defaults stay unchanged.",cx))
                .child(line().child(edit));
            return self.pearl_catalog(body.child(card),data,cx);
        }
        let raw=p.raw.read(cx).value();
        let busy=self.work.busy();
        let parse=button("pearl-import",if busy{"Cancel"}else{"Inspect locally"}).primary()
            .disabled(!busy&&(raw.trim().is_empty()||raw.len()>1<<20))
            .on_click(cx.listener(|s,_,w,cx|s.pearl_import(false,w,cx)));
        let file=button("pearl-file","Open JSON…").disabled(busy)
            .on_click(cx.listener(|s,_,w,cx|s.pearl_import(true,w,cx)));
        let mut editor=panel(cx).p_3().gap_2().child(section("Inspect a model list offline"))
            .child(caption("Open or paste a Pearl /models response without credentials. Only records with a model ID are shown. This list stays in the window.",cx))
            .child(Textarea::new(&p.raw).text_align(TextAlign::Left).accessibility_id("pearl-data").aria_label("Catalog JSON"))
            .child(line().child(parse).child(file).child(caption(format!("{} bytes · 1 MiB limit",number(raw.len())),cx).min_w_0().max_w_full()));
        if let Some(e)=&p.error{editor=editor.child(caption(e.clone(),cx).text_color(cx.theme().danger));}
        body.child(editor)
    }

    fn pearl_catalog(&self,body:Div,data:&Catalog,cx:&Context<Self>)->Div{
        let p=&self.work.providers.pearl;
        if data.models.is_empty(){return body.child(section("No usable models in this list."));}
        if let Some(m)=data.selected.and_then(|i|data.models.get(i)){return self.pearl_model(body,m,cx);}
        let size=p.size(cx);
        let mut options=vec![(None,"All"),(Some(Cap::Tools),"Tools"),(Some(Cap::Reasoning),"Reasoning")];
        if p.tab==Tab::Paste{options.extend([(Some(Cap::StructuredJson),"JSON"),(Some(Cap::Vision),"Vision")]);}
        let filter=select("pearl-cap",&options,p.filter,cx,|s,f,_,cx|{
            let p=&mut s.work.providers.pearl;p.filter=f;p.filter(cx);
        });
        let sort=select("pearl-order",&[(Sort::Price,"Cost"),(Sort::Window,"Context"),(Sort::Name,"Name")],p.sort,cx,|s,order,_,cx|{
            let p=&mut s.work.providers.pearl;p.sort=order;p.filter(cx);
        });
        let planner=panel(cx).p_3().gap_2().child(section("Estimate a request"))
            .child(line().w_full().child(number_field("pearl-input","Input tokens",&p.input,cx))
                .child(number_field("pearl-cached","Cached input",&p.cached,cx))
                .child(number_field("pearl-output","Output tokens",&p.output,cx)))
            .when_else(size.is_none(),
                |v|v.child(caption("Use whole token counts above zero for input or output. Cached tokens cannot exceed input.",cx).text_color(cx.theme().danger)),
                |v|v.child(caption("Include cached tokens in your input count.",cx)));
        let n=data.visible.len();
        let body=body.child(planner).child(self.page_search("pearl-query",&p.query,"Find a model or publisher"))
            .child(line().justify_between().child(filter).child(sort));
        if n==0{return body.child(section("No matching models")).child(line()
            .child(button("pearl-clear","Clear filters").on_click(cx.listener(|s,_,w,cx|{
                let p=&mut s.work.providers.pearl;
                p.filter=None;p.query.update(cx,|v,cx|v.set_value("",w,cx));p.filter(cx);cx.notify();
            }))));}
        let rows=data.visible.clone();
        let all=data.models.clone();
        let target=cx.weak_entity();
        let narrow=self.narrow;
        let h=if narrow{6.8}else{4.4};
        let default=(p.tab==Tab::Cloud).then(||self.desk.read(cx).prefs.cloud.defaults.get(&PEARL).cloned()).flatten();
        let list=uniform_list("pearl-models",n,move|range,w,cx|{
            let title_width=(w.viewport_size().width.as_f32()/w.rem_size().as_f32()*1.45-4.).max(9.) as usize;
            range.map(|i|{
                let index=rows[i];
                let m=&all[index];
                let cost=size.map(|s|format!("{} · ",s.summary(m))).unwrap_or_default();
                let chosen=default.as_ref()==Some(&m.id);
                let info=format!("{} · {}",context(m),capabilities(m));
                let table=all.clone();
                let weak=target.clone();
                let details=button(("pearl-model",i),if chosen{"Default"}else{"Review"}).selected(chosen)
                    .on_click(move|_,_,cx|{
                        let _=weak.update(cx,|s,cx|{
                            if let Some(data)=s.work.providers.pearl.current()&&Arc::ptr_eq(&table,&data.models){
                                data.return_at=s.scroll.offset();
                                data.selected=Some(index);
                                s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
                            }
                        });
                    });
                let cell=if narrow{v_flex().items_start()}else{h_flex().items_center()};
                cell.w_full().min_w_0().gap_1().h(rems(h)).overflow_hidden().justify_center().px_3()
                    .border_b_1().border_color(cx.theme().border)
                    .child(v_flex().min_w_0().when_else(narrow,|v|v.w_full(),|v|v.flex_1()).gap_1()
                        .child(section(if narrow{middle(&m.id,title_width)}else{m.id.clone()}).truncate())
                        .child(caption(format!("{cost}{info}"),cx).truncate()))
                    .child(details)
            }).collect()
        }).track_scroll(&data.top).h(rems(h*n.min(8) as f32)).w_full().flex_shrink_0();
        body.child(panel(cx).overflow_hidden().child(caption(count(n,"match","matches"),cx).px_3().pt_2()).child(list))
    }


    fn pearl_model(&self,body:Div,m:&Model,cx:&Context<Self>)->Div{
        let p=&self.work.providers.pearl;
        let back=button("pearl-back","Model list").icon(chevron(false,cx)).on_click(cx.listener(|s,_,_,cx|{
            if let Some(data)=s.work.providers.pearl.current(){data.selected=None;s.scroll.set_offset(data.return_at);}
            cx.notify();
        }));
        let mut buttons=line().child(back).child(clipboard("pearl-copy-id","Copy ID",m.id.clone(),cx));
        let width=if self.narrow{36}else{88};
        let id=middle(&m.id,width);
        let owner=m.owned_by.as_ref().map(|o|middle(o,width));
        if id!=m.id||owner!=m.owned_by{
            let names=format!("{}\n{}",m.id,m.owned_by.as_deref().unwrap_or(""));
            buttons=buttons.child(button("pearl-names","Full names").on_click(move|_,w,cx|{
                work_record("Model",names.clone(),names.clone(),w,cx);
            }));
        }
        let mut card=panel(cx).p_3().gap_2().child(buttons).child(section(id));
        if let Some(owner)=owner{card=card.child(caption(owner,cx));}
        let mut facts=vec![context(m)];
        if let Some(n)=m.max_output_tokens{
            let label=if p.tab==Tab::Cloud{"Cloak output limit"}else{"output limit"};
            facts.push(format!("{} {label}",number(n as usize)));
        }
        if let Some(q)=&m.quantization{facts.push(q.clone());}
        if let Some(time)=m.created.and_then(|v|DateTime::from_timestamp(v,0)){facts.push(format!("Created {}",stamp(time)));}
        card=card.child(caption(facts.join(" · "),cx)).child(caption(capabilities(m),cx));
        if !m.supported_parameters.is_empty(){card=card.child(caption(format!("Parameters · {}",m.supported_parameters.join(", ")),cx));}
        card=card.child(divider(cx)).child(section("Per million tokens"))
            .child(caption(format!("Input {} · Cached {} · Output {}",rate(m.input_usd_per_mtok),rate(m.cached_input_usd_per_mtok),rate(m.output_usd_per_mtok)),cx));
        if let Some(size)=p.size(cx){
            let summary=format!("{} in · {} cached · {} out",number(size.input as usize),number(size.cached as usize),number(size.output as usize));
            card=card.child(section(size.summary(m))).child(caption(summary,cx));
            if size.cached>0&&m.cached_input_usd_per_mtok.is_none(){
                card=card.child(caption("No cache rate is listed. Set cached input to zero to price uncached tokens.",cx));
            }
            if m.context_window.is_none(){card=card.child(caption("Confirm the model’s context window before using this estimate.",cx));}
        }
        if p.tab==Tab::Cloud&&let Some(list)=&p.listing{
            let d=self.desk.read(cx);
            let default=d.prefs.model_for(PEARL).is_some_and(|v|v.upstream_model_id==m.id);
            let priced=m.input_usd_per_mtok.zip(m.output_usd_per_mtok).is_some_and(|(i,o)|i.is_finite()&&o.is_finite());
            let id=m.id.clone();
            let list=list.clone();
            let choose=button("pearl-default",if default{"Default model"}else{"Set default"})
                .selected(default).disabled(default||!priced||d.cloud.discovery.busy(PEARL))
                .on_click(cx.listener(move|s,_,w,cx|{
                    if s.desk.read(cx).prefs.listings.get(&PEARL).is_some_and(|data|Arc::ptr_eq(data,&list)){
                        s.change(w,cx,|p|{p.cloud.defaults.insert(PEARL,id.clone());});
                    }
                }));
            card=card.child(caption(if priced{"Choosing a Cloud default changes future Pearl chats. No request is sent."}
                else{"Set default needs published input and output prices."},cx)).child(line().child(choose));
        }
        body.child(card)
    }
}


struct Report{issues:Vec<String>,skipped:std::collections::BTreeSet<String>}
fn parse(text:&str,kind:&str)->Result<Value,String>{
    serde_json::from_str(text).map_err(|e|format!("{kind} · {e}"))
}
fn shape(sample:&Value)->Value{
    match sample{
        Value::Object(v)=>{
            let mut props=serde_json::Map::new();
            for (name,item) in v{props.insert(name.clone(),shape(item));}
            json!({"type":"object","properties":props,"required":v.keys().collect::<Vec<_>>()})
        }
        Value::Array(v) if !v.is_empty()=>json!({"type":"array","items":shape(&v[0])}),
        Value::Array(_)=>json!({"type":"array"}),
        Value::String(_)=>json!({"type":"string"}),
        Value::Bool(_)=>json!({"type":"boolean"}),
        Value::Null=>json!({"type":"null"}),
        Value::Number(_)=>json!({"type":"number"}),
    }
}
fn skipped(schema:&Value,keys:&mut std::collections::BTreeSet<String>){
    if schema.is_boolean(){return;}
    let Some(obj)=schema.as_object()else{keys.insert("Malformed schema".into());return};
    for(k,v)in obj{
        match k.as_str(){
            "type" if v.is_string()||v.as_array().is_some_and(|a|a.iter().all(Value::is_string))=>{},
            "const"|"title"|"examples"|"description"|"default"|"$comment"|"$schema"|"$id"=>{},
            "enum" if v.is_array()=>{},
            "additionalProperties" if v.is_boolean()=>{},
            "minLength"|"maxLength"|"maxItems"|"minItems" if v.is_u64()=>{},
            "minimum"|"maximum" if v.is_number()=>{},
            "pattern" if v.is_string()=>{},
            "required" if v.as_array().is_some_and(|a|a.iter().all(Value::is_string))=>{},
            "properties" if let Some(obj)=v.as_object()=>obj.values().for_each(|child|skipped(child,keys)),
            "items"=>skipped(v,keys),
            "anyOf"|"allOf"|"oneOf" if let Some(list)=v.as_array()=>list.iter().for_each(|child|skipped(child,keys)),
            _=>{keys.insert(k.clone());}
        }
    }
}
fn validate(schema:&str,sample:&str)->Result<Report,String>{
    let schema=parse(schema,"Schema")?;
    if !schema.is_boolean()&&!schema.is_object(){return Err("The schema must be a JSON object or a boolean.".into());}
    let sample=parse(sample,"Output")?;
    let mut ignored=Default::default();
    skipped(&schema,&mut ignored);
    let result=api::validate_json_against_schema(&sample,&schema);
    let total=result.errors.len();
    let mut issues=result.errors.into_iter().take(32).map(|e|format!("{} · {}",e.path,e.message)).collect::<Vec<_>>();
    if total>issues.len(){issues.push(format!("{} more issues",number(total-issues.len())));}
    Ok(Report{issues,skipped:ignored})
}

impl Workspace{
    fn pearl_json(&self,body:Div,cx:&Context<Self>)->Div{
        let p=&self.work.providers.pearl;
        let sample=p.sample.read(cx).value();
        let schema=p.schema.read(cx).value();
        let valid_sample=!sample.trim().is_empty()&&sample.len()<=16384;
        let valid_schema=!schema.trim().is_empty()&&schema.len()<=4096;
        let save=button("pearl-save","Save schema").disabled(!valid_schema||self.work.providers.shelf.busy)
            .on_click(cx.listener(|s,_,_,cx|{
                let text=s.work.providers.pearl.schema.read(cx).value().to_string();
                let data=serde_json::from_str::<Value>(&text).ok();
                let name=data.as_ref().and_then(|v|v["title"].as_str()).filter(|t|!t.trim().is_empty()).unwrap_or("Schema");
                s.store_copy(format!("{} · {} bytes",middle(name,48),number(text.len())),shelf::Document::Schema(text),cx);
            }));
        let busy=self.work.busy();
        let check=button("pearl-check",if busy{"Cancel"}else{"Check locally"}).primary()
            .disabled(!busy&&(!valid_schema||!valid_sample))
            .on_click(cx.listener(|s,_,w,cx|{
                if s.work.busy(){s.work.stop();cx.notify();return;}
                let p=&mut s.work.providers.pearl;
                p.validation=None;
                let schema=p.schema.read(cx).value().to_string();
                let sample=p.sample.read(cx).value().to_string();
                s.read_work(w,cx,async move{smol::unblock(move||validate(&schema,&sample)).await},
                    |s,result,_,_|{s.work.providers.pearl.validation=Some(result);s.scroll.scroll_to_bottom();});
            }));
        let input=panel(cx).p_3().gap_2().child(section("JSON output"))
            .child(caption("Check an answer on this device. No Pearl connection is needed. Saved copies keep only the schema.",cx))
            .child(Textarea::new(&p.sample).text_align(TextAlign::Left).accessibility_id("pearl-output-json").aria_label("JSON output"))
            .child(caption(format!("{} / 16,384 bytes",number(sample.len())),cx)
                .when(sample.len()>16384,|v|v.text_color(cx.theme().danger)));
        let mut editor=panel(cx).p_3().gap_2().child(section("Schema"));
        if schema.trim().is_empty(){
            editor=editor.child(caption("Paste a schema or derive one from your output. All fields become required. The first item defines each array.",cx))
                .child(line().child(button("pearl-shape","Derive schema").disabled(!valid_sample)
                    .on_click(cx.listener(|s,_,w,cx|{
                        let p=&mut s.work.providers.pearl;
                        let sample=p.sample.read(cx).value();
                        let result=parse(&sample,"Output").and_then(|v|{
                            let schema=shape(&v);
                            let text=serde_json::to_string_pretty(&schema).map_err(|_|"Couldn’t format the schema.")?;
                            if text.len()<=4096{Ok(text)}else{
                                let text=schema.to_string();
                                if text.len()<=4096{Ok(text)}else{Err("Derive from a smaller output so the schema fits in 4 KiB.".into())}
                            }
                        });
                        match result{
                            Ok(text)=>p.open(&text,w,cx),
                            Err(error)=>{p.validation=Some(Err(error));s.scroll.scroll_to_bottom();}
                        }
                        cx.notify();
                    }))));
        }
        editor=editor.child(Textarea::new(&p.schema).text_align(TextAlign::Left).accessibility_id("pearl-schema").aria_label("JSON schema"))
            .child(caption(format!("{} / 4,096 bytes",number(schema.len())),cx).when(schema.len()>4096,|v|v.text_color(cx.theme().danger)))
            .child(line().child(check).child(save).when(valid_schema,|v|v.child(clipboard("pearl-copy-schema","Copy schema",schema.to_string(),cx))));
        let mut body=body.child(input).child(editor);
        if let Some(result)=&p.validation{
            let mut card=panel(cx).p_3().gap_2();
            match result{
                Ok(r)=>{
                    let summary=if !r.issues.is_empty(){"Check the output"}
                        else if !r.skipped.is_empty(){"Partial check"}
                        else{"Validated by Cloak"};
                    card=card.child(section(summary));
                    if !r.skipped.is_empty(){
                        card=card.child(caption(format!("Skipped unsupported or malformed rules · {}",r.skipped.iter().cloned().collect::<Vec<_>>().join(", ")),cx));
                    }
                    if !r.issues.is_empty(){card=card.child(self.text_sections("pearl-issues",&r.issues.join("\n"),cx));}
                    else{card=card.child(caption("No differences found for the rules Cloak checked.",cx));}
                }
                Err(e)=>card=card.child(caption(e.clone(),cx).text_color(cx.theme().danger)),
            }
            body=body.child(card);
        }
        body
    }
}
