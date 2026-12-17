use super::*;
use cloak_core::local_models_studio::*;
use crate::inference::{Pending,runtime};

enum ResultPage{
    Search(HfSearchResponse),
    Repo(Repo),
}
struct Repo{
    name:String,revision:String,license:Option<String>,gated:bool,
    choices:Vec<HfGgufCandidate>,selected:Option<String>,artifact:Option<ModelArtifact>,
    compatibility:CompatibilityVerdict,stats:Option<RangeInspectStats>,missing:Vec<String>,
}
impl Repo{
    fn incomplete(&self)->bool{
        if !self.missing.is_empty(){return true;}
        let Some(c)=self.choices.iter().find(|c|Some(&c.id)==self.selected.as_ref())else{return false;};
        c.files.iter().filter(|f|f.role!="mmproj").enumerate().any(|(i,f)|
            detect_split_gguf_shard(&f.path).is_some_and(|(_,index,n)|index as usize!=i+1||n!=c.split_shard_count))
    }
}

async fn lookup(query:String,file:Option<String>,mlx:bool,cfg:HfInspectConfig)->Result<ResultPage,StudioError>{
    let _request=crate::traffic::MODELS.begin();
    if !query.contains('/'){
        return if mlx{search_hf_mlx_repos(&query,20,&cfg).await}else{search_hf_gguf_repos(&query,20,&cfg).await}.map(ResultPage::Search);
    }
    Ok(ResultPage::Repo(if mlx{
        let r=inspect_hf_mlx_repo(&query,&cfg).await?;
        Repo{name:r.repo_id,revision:r.commit_sha,license:r.license,gated:r.gated,artifact:r.artifact,
            choices:vec![],selected:None,compatibility:r.compatibility,stats:None,missing:r.missing_indexed_shards}
    }else{
        let r=preview_hf_gguf_repo(&query,file.as_deref(),&cfg).await?;
        if file.is_some()&&file!=r.selected_candidate_id{return Err(StudioError::InvalidRef("The selected file is no longer in this revision.".into()));}
        Repo{name:r.repo_id,revision:r.commit_sha,license:r.license,gated:r.gated,artifact:r.selected_artifact,
            choices:r.candidates,selected:r.selected_candidate_id,compatibility:r.compatibility,stats:r.inspect_stats,missing:vec![]}
    }))
}

pub(super) struct Hub{
    field:Entity<InputState>,mlx:bool,
    search:Option<HfSearchResponse>,repo:Option<Repo>,
    job:Option<Task<()>>,error:Option<String>,
    files:Browse,versions:Browse,show_files:bool,smallest:bool,
}
impl Hub{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let field=cx.new(|cx|InputState::new(w,cx).placeholder("Model or repo"));
        cx.subscribe_in(&field,w,|s,_,event,w,cx|{
            let hub=&mut s.model_view.hub;
            match event{
                InputEvent::Change=>{hub.stop();hub.error=None;cx.notify();}
                InputEvent::PressEnter{..}=>s.hub_lookup(None,None,w,cx),
                _=>{}
            }
        }).detach();
        Self{field,mlx:false,search:None,repo:None,job:None,error:None,files:Browse::new(w,cx),versions:Browse::new(w,cx),show_files:false,smallest:false}
    }
    pub fn stop(&mut self){self.job=None;}
}

impl Workspace{
    pub(super) fn show_repo(&mut self,repo:&str,gguf:bool,w:&mut Window,cx:&mut Context<Self>){
        self.go(Area::Local.at("models").detail("hub"),w,cx);
        let h=&mut self.model_view.hub;
        h.stop();h.search=None;h.repo=None;h.error=None;h.mlx=!gguf;
        h.field.update(cx,|f,cx|{f.set_value(repo.to_owned(),w,cx);f.focus(w,cx);});
    }

    pub(crate) fn sync_hub(&mut self,cx:&App){
        let hub=&mut self.model_view.hub;
        if hub.job.is_some()&&!downloads(&self.desk.read(cx).prefs){
            hub.stop();hub.error=Some("The connection setting changed. The lookup stopped.".into());
        }
    }
    fn hub_lookup(&mut self,repo:Option<String>,file:Option<String>,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        let hub=&mut self.model_view.hub;
        let query=repo.unwrap_or_else(||hub.field.read(cx).value().trim().to_owned());
        if !downloads(&d.prefs)||query.is_empty(){return;}
        hub.stop();hub.error=None;
        self.scroll.set_offset(point(px(0.),px(0.)));
        let cfg=HfInspectConfig{security_profile:d.prefs.effective(),offline_session_enforced:d.prefs.offline,
            host_free_disk_bytes:free_bytes(&d.host.root),host_ram_bytes:d.models.ram.unwrap_or_default()<<30,
            is_apple_silicon:is_apple_silicon_host(),base_url:cloak_core::models::DEFAULT_HUGGINGFACE_BASE_URL.into(),bearer_token:None};
        let worker=runtime().spawn(lookup(query,file,hub.mlx,cfg));
        let pending=Pending(worker.abort_handle());
        hub.job=Some(cx.spawn_in(w,async move|weak,cx|{
            let outcome=worker.await;
            drop(pending);
            let _=weak.update_in(cx,|s,w,cx|{
                let h=&mut s.model_view.hub;
                h.stop();
                if !downloads(&s.desk.read(cx).prefs){return;}
                match outcome{
                    Ok(Ok(ResultPage::Search(results)))=>{h.search=Some(results);h.repo=None;}
                    Ok(Ok(ResultPage::Repo(result)))=>{
                        if h.repo.as_ref().is_none_or(|last|last.name!=result.name||last.revision!=result.revision){
                            h.versions.field.update(cx,|f,cx|f.set_value("",w,cx));h.versions.reset();
                        }
                        h.files.field.update(cx,|f,cx|f.set_value("",w,cx));h.files.reset();
                        h.repo=Some(result);h.show_files=false;
                    }
                    Ok(Err(StudioError::InvalidRef(msg)))=>h.error=Some(brief(&msg,240)),
                    Ok(Err(StudioError::Network(msg))) if msg.contains("404")=>h.error=Some("Hugging Face couldn’t find this repository or revision. Check the name or try the default branch.".into()),
                    _=>h.error=Some("Couldn’t read the model details. Check the connection, repository and revision, then retry.".into())
                }
                s.scroll.set_offset(point(px(0.),px(0.)));
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn hub_page(&self,cx:&Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        let h=&self.model_view.hub;
        let busy=h.job.is_some();
        let query=h.field.read(cx).value();
        let online=downloads(&d.prefs);
        let mut body=stack().gap_3().child(actions(cx)
            .child(self.link("all-models","Models",Area::Local.at("models"),cx).ghost().icon(chevron(false,cx)))
            .child(self.link("model-pins","Pinned models",Area::Local.at("models").detail("pins"),cx)))
            .child(title("Hugging Face"))
            .child(caption("Search by name or inspect owner/repository. Add @branch, @tag or @commit for a specific version. Hugging Face receives your query and IP address. Inspection reads file details and model headers only.",cx))
            .child(search("hub-query",&h.field,"Model, repository or revision"))
            .child(actions(cx).children([(false,"GGUF"),(true,"MLX")].into_iter().map(|(mlx,label)|
                button(label,label).selected(h.mlx==mlx).on_click(cx.listener(move|s,_,_,cx|{
                    let hub=&mut s.model_view.hub;
                    if hub.mlx!=mlx{hub.stop();hub.mlx=mlx;hub.search=None;hub.repo=None;hub.error=None;cx.notify();}
                }))))
                .child(button("hub-search",if query.contains('/'){"Inspect"}else{"Search"}).primary().disabled(!online||busy||query.trim().is_empty())
                    .on_click(cx.listener(|s,_,w,cx|s.hub_lookup(None,None,w,cx))))
                .when(busy,|v|v.child(button("hub-stop","Cancel").on_click(cx.listener(|s,_,_,cx|{s.model_view.hub.stop();s.model_view.hub.error=Some("Lookup cancelled.".into());cx.notify();}))).child(caption("Reading details…",cx))));
        if online&&h.repo.is_none()&&!busy&&h.error.is_none()&&let Some(item)=d.models.items.iter().find(|m|m.spec.repo==query.trim()){
            body=body.child(caption(format!("{} · Inspect to compare with the catalog revision {}.",display(item),middle(&item.spec.revision,16)),cx));
        }
        if !online{body=body.child(row("Online lookup is off","To use Hugging Face, choose Allow cloud and turn off Strict offline. Saved pins work offline.",
            self.link("hub-settings","Connections",Area::Settings.at("general"),cx),self.narrow,cx));}
        if let Some(message)=&h.error{
            body=body.child(caption(message.clone(),cx));
            if h.repo.is_some()||h.search.is_some(){body=body.child(caption("Showing the previous result.",cx));}
        }
        if let Some(r)=&h.repo{
            body=body.child(self.hub_detail(r,online&&!busy,cx));
        }else if let Some(search)=&h.search{
            body=body.child(section(format!("{} · {}",middle(&search.query,64),count(search.hits.len(),"result","results"))));
            for (i,item) in search.hits.iter().enumerate(){
                let repo=item.repo_id.clone();
                let info=format!("{} downloads · {} likes{}",number(item.downloads as usize),number(item.likes as usize),if item.gated{" · Restricted"}else{""});
                body=body.child(row(middle(&repo,128),info,button(("hub-hit",i),"Inspect").disabled(!online||busy)
                    .on_click(cx.listener(move|s,_,w,cx|s.hub_lookup(Some(repo.clone()),None,w,cx))),self.narrow,cx));
            }
        }
        page_scroll("hub",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }
}
impl Workspace{
    fn hub_detail(&self,r:&Repo,can_read:bool,cx:&Context<Self>)->Div{
        let h=&self.model_view.hub;
        let d=self.desk.read(cx);
        let mut body=v_flex().w_full().min_w_0().gap_3();
        if h.search.is_some(){
            body=body.child(actions(cx).child(button("hub-back","Results").ghost().icon(chevron(false,cx))
                .on_click(cx.listener(|s,_,_,cx|{
                    let h=&mut s.model_view.hub;h.stop();h.repo=None;h.error=None;
                    s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
                }))));
        }
        let mut card=panel(cx).p_4().gap_2().child(section(middle(&r.name,112)));
        if !r.revision.is_empty(){
            let id=r.revision.clone();
            card=card.child(row(format!("Revision · {}",middle(&id,16)),format!("License · {}",brief(r.license.as_deref().unwrap_or("Not listed"),68)),
                button("hub-sha","Copy revision").ghost().on_click(move|_,_,cx|copy(id.clone(),cx)),self.narrow,cx));
        }
        if !r.revision.is_empty(){
            for m in d.models.items.iter().filter(|m|m.spec.repo==r.name){
                let label=if m.spec.revision.eq_ignore_ascii_case(&r.revision){"Same revision"}else{"Different revision"};
                card=card.child(caption(format!("Catalog · {} · {label}",display(m)),cx));
            }
        }
        if r.gated{card=card.child(caption("Access restricted. This view only reads public metadata.",cx));}
        let status=match &r.compatibility{
            CompatibilityVerdict::Supported=>"Supported format · This view won’t install or run a model.".into(),
            CompatibilityVerdict::Experimental{reason}|CompatibilityVerdict::Unsupported{reason}|CompatibilityVerdict::MetadataIncomplete{reason}=>format!("{} · {}",r.compatibility.label(),brief(reason,202))
        };
        if let Some(art)=&r.artifact{
            let incomplete=r.incomplete();
            let info=&art.resource_estimate;
            card=card.child(divider(cx))
                .child(section(middle(r.selected.as_deref().unwrap_or(&art.display_name),105)))
                .child(caption(format!("{} · {}{}",count(art.files.len(),"file","files"),info.download_bytes_known.map_or_else(||"Unknown size".into(),size),if info.has_missing_file_sizes{" or more"}else{""}),cx))
                .child(caption(brief(&info.fit_summary,218),cx));
            if let Some(meta)=&art.gguf_metadata{
                let context=meta.context_length.map_or_else(||"Unknown context".to_owned(),|n|format!("Up to {} tokens",number(n as usize)));
                card=card.child(caption(format!("GGUF v{} · {} · {context}",meta.version,middle(meta.architecture.as_deref().unwrap_or("Unknown architecture"),42)),cx));
            }
            if let Some(stats)=r.stats{card=card.child(caption(format!("Read {} of the model header",size(stats.bytes_fetched)),cx));}
            if incomplete{card=card.child(caption("Some parts of this model are missing. Choose a complete file set.",cx).text_color(cx.theme().danger));}
            let id=art.artifact_id.clone();
            card=card.child(caption(status,cx)).child(actions(cx)
                .child(button("hub-pin","Pin reference…").primary()
                    .disabled(incomplete||h.job.is_some()||d.catalog.pins.busy||d.catalog.pins.store.is_none())
                    .on_click(cx.listener(move|s,_,w,cx|{
                        let Some(artifact)=s.model_view.hub.repo.as_ref().and_then(|r|r.artifact.as_ref()).filter(|a|a.artifact_id==id)else{return;};
                        let backend=s.desk.read(cx).models.backend.label().to_lowercase();
                        let profile=ExecutionProfile::default_for_artifact(artifact,"Cloak Dev T",backend);
                        s.pin_review(catalog::pins::Change::Save(Box::new((artifact.clone(),profile))),w,cx);
                    })))
                .child(button("hub-files",if h.show_files{"Hide files"}else{"Show files"}).on_click(cx.listener(|s,_,_,cx|{
                    let h=&mut s.model_view.hub;h.show_files=!h.show_files;cx.notify();
                }))));
            body=body.child(card);
            if h.show_files{
                let q=h.files.query(cx);
                let listed=art.files.iter().filter(|f|f.path.to_lowercase().contains(&q)).collect::<Vec<_>>();
                let (tools,files)=h.files.page(&listed,self.narrow,cx);
                body=body.child(tools);
                for f in files{
                    body=body.child(v_flex().gap_1().child(section(middle(&f.path,144))).child(caption(format!("{} · {}",
                        f.size_bytes.map_or("Size unknown".into(),size),f.sha256.as_ref().map_or("No file digest".into(),|s|format!("SHA-256 · {}",middle(s,24)))),cx)));
                }
                return body;
            }
        }else{body=body.child(card.child(caption(status,cx)));}
        if !r.choices.is_empty(){
            let q=h.versions.query(cx);
            let mut listed=r.choices.iter().filter(|c|c.filename.to_lowercase().contains(&q)).collect::<Vec<_>>();
            if h.smallest{listed.sort_by_key(|c|(c.has_missing_sizes,c.total_bytes_known.unwrap_or(u64::MAX)));}
            let (tools,choices)=h.versions.page(&listed,self.narrow,cx);
            body=body.child(actions(cx).child(section("Available versions"))
                .child(button("hub-size","Smallest first").selected(h.smallest).on_click(cx.listener(|s,_,_,cx|{
                    let h=&mut s.model_view.hub;h.smallest=!h.smallest;h.versions.reset();cx.notify();
                })))).child(tools);
            for (i,c) in choices.iter().enumerate(){
                let source=format!("{}@{}",r.name,r.revision);
                let file=c.id.clone();
                let selected=Some(&file)==r.selected.as_ref();
                let info=format!("{} · {} · {}",c.quant_label,c.total_bytes_known.map_or_else(||"Size unknown".into(),size),count(c.files.len(),"file","files"));
                body=body.child(row(middle(&file,114),info,button(("hub-version",i),if selected{"Selected"}else{"Inspect"}).disabled(selected||!can_read)
                    .on_click(cx.listener(move|s,_,w,cx|s.hub_lookup(Some(source.clone()),Some(file.clone()),w,cx))),self.narrow,cx));
            }
        }
        body
    }
}
