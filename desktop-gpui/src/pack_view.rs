use crate::{Area,Workspace,ui::*,project::Project,catalog::{size,downloads,free_bytes},packs::{self,PACKS,Job,Pack,Asset,Article}};
use gpui_kit::component::progress::Progress;
use std::collections::HashMap;
use smol::channel::Sender;

struct Reading{
    asset:&'static Asset,
    sha:String,
    query:String,
    hits:Result<Vec<Article>,String>,
    selection:Option<usize>,
    stop:Option<Sender<()>>,
}
impl Drop for Reading{fn drop(&mut self){if let Some(stop)=self.stop.take(){let _=stop.try_send(());}}}

pub struct PackView {
    levels:HashMap<String,usize>,
    pub input:Entity<InputState>,
    reader:Option<Reading>,
}
impl PackView{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let input=cx.new(|cx|InputState::new(w,cx).placeholder("Find in this archive"));
        cx.subscribe(&input,|s,_,ev,cx|{
            if matches!(ev,InputEvent::PressEnter{..})&&let Some(reader)=&s.pack.reader{s.read_pack(reader.asset,cx);}
        }).detach();
        Self{levels:HashMap::new(),input,reader:None}
    }
}
impl Workspace{
    pub fn offline_page(&self,cx:&Context<Self>)->AnyElement{
        let page=page_scroll("offline-packs",&self.scroll,self.narrow,cx);
        let d=self.desk.read(cx);
        let packs=&d.packs;
        let mut body=stack();
        if let Some(job)=&packs.active{
            let source=PACKS.iter().find(|p|p.id==job.set).map_or("Pack",|p|p.name.as_str());
            body=body.child(panel(cx).child(row(if job.removing{"Moving to Trash"}else if job.stopping(){"Stopping"}else if job.network{"Saving offline"}else{"Reading local file"},format!("{source} · {}",job.status),
                button("stop-pack",if job.network{"Pause"}else{"Stop"}).disabled(job.stopping()||job.removing).on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{
                    if let Some(job)=&d.packs.active{job.stop();cx.notify();}
                }))),self.narrow,cx)));
        }else if let Some((set,note))=&packs.message && self.route.detail.as_ref().is_none_or(|key|key==set){
            body=body.child(caption(brief(note,if self.narrow{72}else{192}),cx));
        }
        if let Some(id)=&self.route.detail{
            if let Some(p)=PACKS.iter().find(|p|&p.id==id){
                body=body.child(h_flex().child(self.link("pack-home","Offline Packs",Area::Local.at("offline"),cx).ghost().icon(Glyph::ChevronLeft)))
                    .child(title(p.name.clone()));
                return page.child(self.pack_details(body,p,cx)).into_any_element();
            }
            if let Some(r)=self.pack.reader.as_ref().filter(|r|&r.asset.id==id&&packs.installed.get(id).is_some_and(|a|a.sha256==r.sha)){
                return page.child(self.pack_reader(body,r,cx)).into_any_element();
            }
        }
        let used=packs.installed.values().map(|r|r.bytes).sum::<u64>();
        let free=free_bytes(&d.host.root).unwrap_or(0);
        body=body.child(title("Offline Packs"))
            .child(panel(cx).gap_3().p_4()
                .child(section(format!("{} saved · {}",count(packs.installed.len(),"file","files"),size(used))))
                .when(free>0,|b|b.child(Progress::new("pack-space").accessibility_label("Offline pack storage").value(used as f32*100./(free+used) as f32)).child(caption(format!("{} available on this drive",size(free)),cx)))
                .child(caption("Save public references here. You choose which ones to add to Files & Search.",cx)));
        let mut list=panel(cx);
        for (i,p) in PACKS.iter().enumerate(){
            let downloaded=p.files.iter().filter(|a|packs.installed.contains_key(&a.id)).count();
            let minimum=p.files.iter().filter(|a|a.min_level==1).map(Asset::expected).sum::<u64>();
            let range=if p.tiers.len()==1{size(minimum)}else{format!("{} to {}",size(minimum),size(p.files.iter().map(Asset::expected).sum()))};
            let (icon,what)=match p.id.as_str(){
                "devdocs"=>(Glyph::Terminal,"Developer documentation"),
                "kiwix"=>(Glyph::BookOpen,"Encyclopedias and reference wikis"),
                "courtlistener"=>(Glyph::BriefcaseBusiness,"US courts and opinions"),
                _=>(Glyph::Blocks,"Portable reference library"),
            };
            let desc=if downloaded==0{format!("{range} · {what}")}else{format!("{} of {} saved · {what}",downloaded,p.files.len())};
            let dest=Area::Local.at("offline").detail(p.id.clone());
            if i!=0{list=list.child(divider(cx));}
            list=list.child(action_row(("pack",i),icon,p.name.clone(),desc,cx).on_click(cx.listener(move|s,_,w,cx|s.go(dest.clone(),w,cx))));
        }
        body=body.child(list).child(h_flex().flex_wrap().gap_2()
            .child(button("scan-packs","Rescan").ghost().on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{d.packs.refresh();d.packs.message=None;cx.notify();}))))
            .child(self.link("pack-access","Local Access",Area::Local.at("access"),cx).ghost())
            .child(self.link("pack-archives","Backup & Restore",Area::Local.at("archive"),cx).ghost()));
        page.child(body).into_any_element()
    }

    fn pack_details(&self,mut body:Div,p:&'static Pack,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let packs=&d.packs;
        let busy=packs.active.is_some();
        let online=downloads(&d.prefs);
        let level=self.pack.levels.get(&p.id).copied().unwrap_or_else(||p.files.iter().filter(|a|packs.installed.contains_key(&a.id)).map(|a|a.min_level).max().unwrap_or(1));
        let chosen=p.files.iter().filter(|a|a.min_level<=level).collect::<Vec<_>>();
        let missing=chosen.iter().copied().filter(|a|!packs.installed.contains_key(&a.id)).collect::<Vec<_>>();
        let total=chosen.iter().map(|a|a.expected()).sum::<u64>();
        let left=missing.iter().map(|a|a.expected().saturating_sub(packs.unfinished.get(&a.id).copied().unwrap_or(0))).sum::<u64>();
        let downloaded=chosen.len()-missing.len();
        let source=p.website_url.clone();
        let mut card=panel(cx).p_4().gap_3()
            .child(h_flex().gap_2().flex_wrap().children(p.tiers.iter().map(|t|{
                let n=t.level;
                button(("tier",n),t.label.clone()).aria_selected(level==n).when(level==n,|b|b.primary())
                    .on_click(cx.listener(move|s,_,_,cx|{s.pack.levels.insert(p.id.clone(),n);cx.notify();}))
            })))
            .child(section(format!("{downloaded} of {} saved · About {}",chosen.len(),size(total))))
            .child(div().text_sm().child(if p.id=="tinfoilkit"{"Original bundle and readable offline guides".into()}else{p.tiers.iter().filter(|t|t.level<=level).map(|t|t.summary.trim_start_matches("+ ")).collect::<Vec<_>>().join(" · ")}))
            .child(Progress::new("installed-pack").accessibility_label("Offline files").value(downloaded as f32*100./chosen.len() as f32));
        if !missing.is_empty(){
            let host=missing[0].source();
            let action=if online{
                button("get-pack",if left<missing.iter().map(|a|a.expected()).sum(){"Resume"}else{"Download"}).primary().disabled(busy)
                    .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.run_pack(&p.id,Job::Download(missing.clone()),cx))))
            }else{self.link("allow-pack","Connection",Area::Settings.home(),cx)};
            card=card.child(caption(if online{format!("About {} remaining · Direct HTTPS from {host}",size(left))}
                else{format!("{} pauses direct downloads from {host}. You can import a saved file.",d.prefs.network())},cx))
                .child(h_flex().gap_2().flex_wrap().child(action)
                    .child(button("copy-pack-source","Copy source").ghost().on_click(cx.listener(move|s,_,_,cx|{copy(source.clone(),cx);s.notice("Copied publisher link.",cx);} ))));
        }
        body=body.child(card);
        let detail=match p.id.as_str(){
            "kiwix"=>"Cloak checks the publisher’s SHA-256 before opening each ZIM. Search by title inside the archive.",
            "tinfoilkit"=>"Cloak checks the release SHA-256 and extracts readable text. Setup scripts stay inside the archive.",
            _=>"Cloak checks the file format and saves a SHA-256 so you can check for later changes. The catalog has no published hash for these files.",
        };
        body=body.child(caption(detail,cx));
        for (i,a) in chosen.into_iter().enumerate(){
            let mut actions=h_flex().gap_2().flex_wrap();
            let status;
            if let Some(receipt)=packs.installed.get(&a.id){
                let when=receipt.saved.with_timezone(&chrono::Local).format("%b %-d, %Y");
                status=format!("{} · Saved {when}{}",size(receipt.bytes),if a.pin().is_some(){" · Publisher hash matched"}else{""});
                if receipt.parts>0{
                    let linked=d.files.data.folders.iter().any(|f|f.path==a.text(&packs.root));
                    actions=actions.child(button(("use-pack",i),if linked{"Search"}else{"Add to search"}).on_click(cx.listener(move|s,_,w,cx|s.use_pack(a,w,cx))));
                }
                if a.zim()||a.filename.ends_with(".bz2"){
                    actions=actions.child(button(("read-pack",i),"Browse").on_click(cx.listener(move|s,_,w,cx|{
                        s.pack.input.update(cx,|input,cx|input.set_value("",w,cx));
                        s.read_pack(a,cx);
                        s.go(Area::Local.at("offline").detail(a.id.clone()),w,cx);
                    })));
                }
                let file=a.path(&packs.root);
                let sha=receipt.sha256.clone();
                actions=actions.child(button(("verify-pack",i),"Check").disabled(busy).on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.run_pack(&p.id,Job::Check(a),cx)))))
                    .child(tool(("sha-pack",i),Glyph::Copy,"Copy saved SHA-256").on_click(cx.listener(move|s,_,_,cx|{copy(sha.clone(),cx);s.notice("Copied SHA-256.",cx);})))
                    .child(tool(("show-pack",i),Glyph::FolderOpen,"Show in folder").on_click(move|_,_,cx|cx.reveal_path(&file)));
            }else{
                let part=packs.unfinished.get(&a.id).copied().unwrap_or(0);
                status=if part>0{format!("{} of about {}",size(part),size(a.expected()))}else{size(a.expected())};
                if online&&p.files.len()>1{
                    actions=actions.child(button(("fetch-pack",i),if part>0{"Resume"}else{"Get"}).disabled(busy).on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.run_pack(&p.id,Job::Download(vec![a]),cx)))));
                }
                actions=actions.child(button(("import-pack",i),"Import…").disabled(busy).on_click(cx.listener(move|s,_,_,cx|s.import_pack(p,a,cx))));
            }
            let partial=!packs.root.join(&a.id).exists();
            if !partial||packs.unfinished.contains_key(&a.id){
                actions=actions.child(tool(("remove-pack",i),Glyph::Trash,if partial{"Discard partial file"}else{"Move pack to Trash"}).disabled(busy)
                    .on_click(cx.listener(move|s,_,w,cx|s.trash_pack(p,a,partial,w,cx))));
            }
            let heading=h_flex().min_w_0().gap_2().child(div().min_w_0().flex_1().child(section(a.name())))
                .child(tool(("filename",i),Glyph::FileText,format!("Copy file name · {}",a.filename)).on_click(cx.listener(move|s,_,_,cx|{copy(a.filename.clone(),cx);s.notice("Copied file name.",cx);})));
            let note=if self.narrow{status}else{format!("{status} · {}",a.filename)};
            body=body.child(panel(cx).gap_2().p_3().child(heading).child(caption(note,cx)).child(actions));
        }
        body
    }
fn import_pack(&self,p:&'static Pack,a:&'static Asset,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Import offline pack".into())});
        cx.spawn(async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else{return;};
            let Some(path)=paths.pop() else{return;};
            let _=weak.update(cx,|s,cx|s.desk.update(cx,|d,cx|d.run_pack(&p.id,Job::Import(a,path),cx)));
        }).detach();
    }
    fn use_pack(&mut self,a:&Asset,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        if !d.files.state.available(){
            self.notice("Open Files & Search to check folder access.",cx);return;
        }
        let dir=a.text(&d.packs.root);
        let key=if let Some(folder)=d.files.data.folders.iter().find(|p|p.path==dir){
            folder.generation.clone()
        }else{
            let Ok(mut f)=Project::open(dir)else{self.notice("This pack’s text is missing. Check the saved folder.",cx);return;};
            f.read_only=true;
            f.name=a.name();
            let key=f.generation.clone();
            self.desk.update(cx,|d,cx|{d.change_files(cx,|c|c.folders.push(f));d.refresh_folder(&key,cx);});
            key
        };
        self.file_view.scope=Some(key);
        self.file_view.project=None;
        self.file_view.target=None;
        self.file_view.selected.clear();
        self.file_view.field.update(cx,|f,cx|f.set_value("",w,cx));
        self.query_files(0,cx);
        self.go(Area::Local.at("files"),w,cx);
    }

    fn read_pack(&mut self,a:&'static Asset,cx:&mut Context<Self>){
        let root=&self.desk.read(cx).packs.root;
        let query=self.pack.input.read(cx).value().to_string();
        let path=a.path(root);
        let Some(sha)=self.desk.read(cx).packs.installed.get(&a.id).map(|r|r.sha256.clone())else{return;};
        let (stop,cancel)=smol::channel::bounded(1);
        self.pack.reader=Some(Reading{asset:a,sha,query:query.clone(),hits:Ok(vec![]),selection:None,stop:Some(stop.clone())});
        cx.spawn(async move|weak,cx|{
            let hits=smol::unblock(move||packs::read(path,query,cancel).map_err(|_|"Couldn’t open this archive. Check the saved file and try again.".to_string())).await;
            let _=weak.update(cx,|s,cx|{
                if let Some(r)=s.pack.reader.as_mut()&&r.stop.as_ref().is_some_and(|tx|tx.same_channel(&stop)){
                    r.stop=None;
                    r.hits=hits;
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }
    fn pack_reader(&self,mut body:Div,r:&Reading,cx:&Context<Self>)->Div{
        let a=r.asset;
        let pack=PACKS.iter().find(|p|p.files.iter().any(|f|f.id==a.id)).unwrap();
        body=body.child(h_flex().child(self.link("leave-reader",pack.name.clone(),Area::Local.at("offline").detail(pack.id.clone()),cx).ghost().icon(Glyph::ChevronLeft)));
        if let Ok(list)=&r.hits&&let Some(article)=r.selection.and_then(|ix|list.get(ix)){
            let title_=article.title.clone();
            let text=article.text.clone();
            let limit=text.floor_char_boundary(text.len().min(64_000));
            return body.child(title(title_.clone()))
                .child(h_flex().gap_2().flex_wrap()
                    .child(button("read-back","All results").on_click(cx.listener(|s,_,_,cx|{if let Some(r)=&mut s.pack.reader{r.selection=None;}cx.notify();})))
                    .child(button("read-inbox",if text.len()>limit{"Save excerpt…"}else{"Save to Inbox…"}).on_click(cx.listener(move|s,_,w,cx|{
                        let note=crate::inbox::draft(cloak_core::PrivateInboxSource::File,title_.clone(),text[..limit].to_string(),Some(a.filename.clone()));
                        s.note_editor(note,false,w,cx);
                    }))))
                .child(caption(a.filename.clone(),cx))
                .child(self.text_sections(&format!("archive-{}-{}",a.id,r.selection.unwrap_or_default()),&article.text,cx));
        }
        body=body.child(title(a.name()))
            .child(caption(if a.zim(){"Search titles on this device. Showing the first 20 matches."}else{"Search rows in this table. Showing the first 20 matches."},cx))
            .child(search("pack-query",&self.pack.input,"Search archive"))
            .child(h_flex().child(button("find-article","Find").primary().on_click(cx.listener(move|s,_,_,cx|s.read_pack(a,cx)))));
        if r.stop.is_some(){
            return body.child(h_flex().gap_2().child(caption("Searching offline…",cx))
                .child(button("cancel-find","Stop").on_click(cx.listener(|s,_,_,cx|{
                    if let Some(r)=&mut s.pack.reader&&let Some(tx)=r.stop.take(){let _=tx.try_send(());r.hits=Err("Stopped.".into());cx.notify();}
                }))));
        }
        if !r.query.trim().is_empty(){body=body.child(caption(format!("Results for “{}”",brief(&r.query,60)),cx));}
        let rows=match &r.hits{Ok(rows)=>rows,Err(e)=>return body.child(caption(e.clone(),cx))};
        if rows.is_empty(){return body.child(caption("No matching entries. Try a shorter phrase.",cx));}
        let mut list=panel(cx);
        for (i,article) in rows.iter().enumerate(){
            if i>0{list=list.child(divider(cx));}
            list=list.child(action_row(("article",i),Glyph::BookOpen,article.title.clone(),brief(&article.text,90),cx)
                .on_click(cx.listener(move|s,_,_,cx|{
                    if let Some(r)=&mut s.pack.reader{r.selection=Some(i);}
                    s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
                })));
        }
        body.child(list)
    }
}
impl Workspace{
    fn trash_pack(&self,p:&'static Pack,a:&'static Asset,partial:bool,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let current=&desk.read(cx).packs;
        let version=current.installed.get(&a.id).map(|r|r.saved);
        let progress=current.unfinished.get(&a.id).copied();
        w.open_dialog(cx,move|dialog,w,cx|{
            let desk=desk.clone();
            let state=&desk.read(cx).packs;
            let changed=version!=state.installed.get(&a.id).map(|r|r.saved)||progress!=state.unfinished.get(&a.id).copied();
            let note=if changed{"This copy has changed. Review it again."}else if partial{"This moves the partial download to the Trash."}else{"The local copy and its search files move to the Trash. Cloak will remove access to this pack."};
            dialog.w((w.viewport_size().width-px(22.)).min(px(435.))).p(px(14.)).close_button(false).title("Move to Trash?")
                .child(v_flex().gap_3().flex_shrink_0()
                    .child(section(a.filename.clone())).child(caption(note,cx)))
                .footer(h_flex().flex_row_dir(cx).flex_wrap().justify_end().gap_2()
                        .child(button("keep-pack","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                        .child(button("trash-pack","Move to Trash").danger().disabled(changed||state.active.is_some()).on_click(move|_,w,cx|{
                            desk.update(cx,|d,cx|d.run_pack(&p.id,Job::Remove(a,partial),cx));
                            w.close_dialog(cx);
                        })))
        });
    }

    pub fn sync_pack(&mut self,cx:&mut Context<Self>){
        if let Some(r)=&mut self.pack.reader{
            let installed=self.desk.read(cx).packs.installed.get(&r.asset.id).is_some_and(|a|a.sha256==r.sha);
            if !installed{self.pack.reader=None;}
            else if self.route.detail.as_deref()!=Some(&r.asset.id)&&let Some(stop)=r.stop.take(){
                let _=stop.try_send(());
                r.hits=Err("The search stopped when you left this pack. Select Find to run it again.".into());
            }
        }
    }
}
