use super::*;
use std::time::{Duration,Instant};

impl Workspace {
    pub(crate) fn inspect_model(&mut self,package:Option<Package>,prior:Option<Proposal>,cx:&mut Context<Self>){
        self.inspect_selection(package,prior,None,cx);
    }
    pub fn inspect_path(&mut self,path:std::path::PathBuf,cx:&mut Context<Self>){
        self.inspect_selection(None,None,Some(path),cx);
    }
    fn inspect_selection(&mut self,package:Option<Package>,prior:Option<Proposal>,path:Option<std::path::PathBuf>,cx:&mut Context<Self>){
        self.model_view.share=None;
        self.model_view.selection_issue=None;
        let collecting=prior.is_some();
        let packages=package.map_or_else(||self.desk.read(cx).models.packages(),|p|vec![p]);
        let picker=path.is_none().then(||cx.prompt_for_paths(PathPromptOptions{directories:true,files:true,multiple:false,prompt:Some("Inspect model files".into())}));
        self.model_view.picker=Some(cx.spawn(async move|weak,cx|{
            let choice=if let Some(picker)=picker{picker.await}else{Ok(Ok(Some(path.into_iter().collect())))};
            let result=match choice{
                Ok(Ok(Some(mut paths))) if !paths.is_empty()=>{
                    let path=paths.remove(0);
                    let _=weak.update(cx,|s,cx|{s.model_view.checking=Some((0,0));cx.notify();});
                    let (updates,mut progress)=tokio::sync::watch::channel((0,0));
                    let worker=crate::inference::runtime().spawn_blocking(move||{
                        let mut last=Instant::now()-Duration::from_secs(1);
                        catalog::inspect(path,packages,prior,move|done,total|{
                            if updates.is_closed(){return false;}
                            if last.elapsed()>=Duration::from_millis(100)||(total>0&&done==total){
                                updates.send_replace((done,total));last=Instant::now();
                            }
                            true
                        }).map_err(|e|e.to_string())
                    });
                    while progress.changed().await.is_ok(){
                        let state=*progress.borrow_and_update();
                        if weak.update(cx,|s,cx|{s.model_view.checking=Some(state);cx.notify();}).is_err(){return;}
                    }
                    Some(worker.await.unwrap_or_else(|_|Err("Couldn’t finish reading these files.".into())))
                }
                Ok(Ok(_))=>None,
                _=>Some(Err("Couldn’t open the file picker. Try again.".into())),
            };
            let _=weak.update(cx,|s,cx|{
                s.model_view.picker=None;
                s.model_view.checking=None;
                if let Some(review)=result{
                    if let Err(error)=&review&&collecting{
                        s.model_view.selection_issue=Some(error.clone());
                        cx.notify();
                        return;
                    }
                    s.model_view.inspection=Some(review);
                    s.model_view.inspection_page=0;
                    s.model_view.expanded_source=None;
                    s.scroll.set_offset(point(px(0.),px(0.)));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn inspection_panel(&self,cx:&Context<Self>)->Option<Div>{
        let state=&self.model_view;
        if state.picker.is_some(){
            let (done,total)=state.checking.unwrap_or_default();
            let text=if total>0{format!("Reading SHA-256 · {} of {}",size(done),size(total))}else if state.checking.is_some(){"Reading local files".into()}else{"Waiting for a selection".into()};
            return Some(panel(cx).p_4().gap_2().child(section(text))
                .child(Progress::new("inspect-progress").accessibility_label("Reading the selected file").loading(total==0)
                    .value(done as f32*100./total.max(1) as f32))
                .child(h_flex().child(button("stop-inspection","Cancel").on_click(cx.listener(|s,_,_,cx|{
                    s.model_view.picker=None;s.model_view.checking=None;cx.notify();
                })))));
        }
        let result=state.inspection.as_ref()?;
        let d=self.desk.read(cx);
        let mut review=panel(cx).p_4().gap_2().child(actions(cx).justify_between()
            .child(section("File review")).child(button("dismiss-gguf","Dismiss").on_click(cx.listener(|s,_,_,cx|{s.model_view.inspection=None;cx.notify();}))));
        let inspection=match result{
            Ok(data)=>data,Err(error)=>return Some(review.child(caption(error.clone(),cx))),
        };
        let source=inspection.path.clone();
        review=review.child(div().text_sm().child(inspection.name.clone()))
            .children(inspection.notes.iter().map(|line|caption(line.clone(),cx)))
            .child(actions(cx)
                .child(button("show-source","Show source").on_click(move|_,_,cx|cx.reveal_path(&source)))
                .when_some(inspection.digest.clone(),|r,sum|r.child(button("copy-gguf","Copy SHA-256").on_click(cx.listener(move|s,_,_,cx|{
                    copy(sum.clone(),cx);s.notice("Copied the file checksum.",cx);
                })))));
        if let Some(digest)=&inspection.digest{review=review.child(caption(format!("SHA-256 · {}",grouped(digest)),cx));}
        if let Some(issue)=&state.selection_issue{
            review=review.child(div().text_sm().text_color(cx.theme().danger).child(issue.clone()));
        }
        if inspection.matches.is_empty(){
            return Some(review.child(caption("No match in the selected catalog. Only the bundled versions can run here. Your files are unchanged.",cx)));
        }
        review=review.child(caption("Import checks the copied files against the catalog’s SHA-256 values before installation.",cx));
        if inspection.matches.iter().any(|p|p.package.adapter)&&inspection.matches.iter().any(|p|!p.package.adapter){
            review=review.child(caption("Choose each model and adapter separately.",cx));
        }
        let pages=inspection.matches.len().div_ceil(6);
        let page=state.inspection_page.min(pages.saturating_sub(1));
        if pages>1{
            review=review.child(caption(count(inspection.matches.len(),"match","matches"),cx))
                .child(self.pages("review",page,pages,cx.listener(|s,next:&usize,_,cx|{
                    s.model_view.expanded_source=None;
                    s.model_view.inspection_page=*next;
                    cx.notify();
                }),cx));
        }
        for (i,candidate) in inspection.matches.iter().enumerate().skip(page*6).take(6){
            let package=&candidate.package;
            let key=package.key();
            let base=package.model.spec.id.clone();
            let source=d.models.package(&base,package.adapter);
            let own=source.as_ref().is_some_and(|p|p.dir.is_some()&&!p.shared(&d.models));
            let available=candidate.paths.iter().flatten().count();
            let missing=package.bytes().saturating_sub(candidate.found());
            let sizes=if available<candidate.paths.len(){format!("{} missing",size(missing))}else{size(package.bytes())};
            let files=count(candidate.paths.len(),"file","files");
            let matched=if available==candidate.paths.len(){format!("{files} found by size")}
                else{format!("{available} of {files} by size")};
            review=review.child(divider(cx).mx_0()).child(section(package.label()))
                .child(caption(format!("{matched} · {sizes}"),cx));
            let folders=candidate.paths.iter().flatten().filter_map(|path|path.parent()?.file_name()?.to_str())
                .collect::<std::collections::BTreeSet<_>>();
            if folders.len()>1{
                review=review.child(caption(format!("Sources · {}",folders.into_iter().collect::<Vec<_>>().join(", ")),cx));
            }
            let mut actions=actions(cx);
            if package.adapter{
                review=review.child(caption(format!("Compatible with {}",display(&package.model)),cx));
            }
            let exact=source.as_ref().and_then(|p|p.dir.as_ref()).is_some_and(|dir|package.files().iter().zip(&candidate.paths)
                .all(|(file,found)|found.as_ref()==Some(&dir.join(&file.path))));
            if (exact||own)&&d.models.choose(&base,package.adapter).is_some(){
                let (model,addon)=(base.clone(),package.adapter);
                let label=if own{"Use desk copy"}else{"Use in place"};
                actions=actions.child(button(format!("use-here-{i}"),label).on_click(cx.listener(move|s,_,w,cx|{
                    s.start_model_chat(&model,addon,w,cx);
                })));
            }
            if exact&&!own{review=review.child(caption("This version is available read-only from the shared library. Use it here without making a copy.",cx));}
            if own{
                review=review.child(caption("There’s already a local copy in this desk.",cx));
            }else if let Some(paths)=candidate.complete(){
                let (model,addon)=(base.clone(),package.adapter);
                actions=actions.child(button(format!("use-gguf-{i}"),"Import copy").primary().disabled(d.catalog.active.is_some())
                    .on_click(cx.listener(move|s,_,_,cx|{
                        s.scroll.set_offset(point(px(0.),px(0.)));
                        s.desk.update(cx,|d,cx|d.model_task(&model,addon,Action::Import(paths.clone()),cx));
                    })));
            }else{
                let required=package.files().iter().zip(&candidate.paths).filter_map(|(file,path)|path.is_none().then_some(file.path.as_str()))
                    .collect::<Vec<_>>().join(", ");
                let prior=candidate.clone();
                review=review.child(caption(format!("Missing or different size · {required}"),cx));
                actions=actions.child(button(format!("find-parts-{i}"),"Add files…").on_click(cx.listener(move|s,_,_,cx|{
                    s.inspect_model(Some(prior.package.clone()),Some(prior.clone()),cx);
                })));
            }
            if self.route.detail.as_deref()!=Some(&base){
                actions=actions.child(self.link(format!("inspect.{key}"),"Details",Area::Local.at("models").detail(base),cx));
            }
            let expanded=state.expanded_source==Some(i);
            actions=actions.child(button(format!("source-files-{i}"),if expanded{"Hide paths"}else{"Review paths"})
                .selected(expanded)
                .on_click(cx.listener(move|s,_,_,cx|{
                    s.model_view.expanded_source=(!expanded).then_some(i);
                    cx.notify();
                })));
            review=review.child(actions);
            if expanded{
                for (file,path) in package.files().iter().zip(&candidate.paths){
                    let label=path.as_deref().map_or_else(||format!("Missing · {}",file.path),|p|p.to_string_lossy().into_owned());
                    review=review.child(div().w_full().min_w_0().text_sm().child(label))
                        .child(caption(format!("{} · Expected SHA-256 {}",size(file.size),grouped(&file.sha256)),cx));
                }
            }
        }
        Some(review)
    }
}

pub(super) fn revision(id:&str,narrow:bool)->String{
    if narrow&&id.len()==40&&id.bytes().all(|b|b.is_ascii_hexdigit()){grouped(id)}else{id.to_owned()}
}

pub(super) fn grouped(digest:&str)->String{
    digest.as_bytes().chunks(8).map(String::from_utf8_lossy).collect::<Vec<_>>().join(" ")
}
