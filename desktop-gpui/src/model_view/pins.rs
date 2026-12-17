use super::*;
use crate::catalog::pins::{self,Change,ExecutionProfile,ModelArtifact};
use gpui_kit::component::input::{Textarea,TextareaState};
use std::{cell::Cell,sync::Arc};

fn settings(p:&ExecutionProfile)->String{
    format!("{} · {}",middle(&p.engine_name,36),crate::inference::tuning_summary(p.context_length,p.temperature,p.top_p,p.seed))
}

fn source(a:&ModelArtifact)->String{
    use cloak_core::local_models_studio::ArtifactProvenance::*;
    match &a.provenance{
        HuggingFace{repo_id,revision,..}=>format!("{repo_id} @ {revision}"),
        LocalFile{path}=>path.rsplit(['/', '\\']).next().unwrap_or_default().to_string(),
    }
}
fn summary(a:&ModelArtifact,p:&ExecutionProfile,cx:&App)->Div{
    let bytes=a.files.iter().try_fold(0u64,|n,f|n.checked_add(f.size_bytes?));
    let usage=bytes.map_or_else(String::new,|n|format!(" · {}",size(n)));
    v_flex().w_full().min_w_0().gap_1()
        .child(section(middle(&a.display_name,120)))
        .child(caption(format!("{} · {}{usage}",middle(&a.artifact_id,56),count(a.files.len(),"file","files")),cx))
        .child(caption(middle(&source(a),66),cx))
        .when_some(a.files.iter().find(|f|f.role=="weights"||f.role=="shard"),|v,f|v.child(caption(middle(&f.path,80),cx)))
        .child(caption(settings(p),cx))
}

impl Workspace{
    pub(super) fn model_pins(&self,cx:&Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        let pins=&d.catalog.pins;
        let mut body=stack().gap_3()
            .child(actions(cx).child(self.link("all-models","All models",Area::Local.at("models"),cx).ghost().icon(chevron(false,cx))))
            .child(title("Pinned models"))
            .child(caption("Pin a version from its model page or bring a recipe from another device. Pins keep settings and a file list. Model files stay where they are.",cx))
            .child(actions(cx)
                .child(button("paste-recipe","Paste recipe…").primary().disabled(pins.busy||pins.store.is_none())
                    .on_click(cx.listener(|s,_,w,cx|s.paste_recipe(w,cx))))
                .child(button("pick-recipe","Open recipe…").disabled(pins.busy||pins.store.is_none()||self.model_view.picker.is_some())
                    .on_click(cx.listener(|s,_,w,cx|s.pick_recipe(w,cx)))))
            .when_some(self.model_job(cx),|v,j|v.child(j));
        if pins.busy{body=body.child(caption("Updating model pins…",cx));}
        if let Some(error)=pins.error{
            body=body.child(row("Pinned models",error,button("reload-model-pins","Reload")
                .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.load_pins(cx)))),self.narrow,cx));
        }
        let page=page_scroll("pinned-models",&self.scroll,self.narrow,cx);
        let Some(store)=&pins.store else{return page.child(body).into_any_element();};
        if store.data.artifacts.is_empty(){
            return page.child(body.child(panel(cx).p_4().child(section("No pinned models"))
                .child(caption("Open a model in the catalog and choose Pin settings.",cx)))).into_any_element();
        }
        let search=&self.model_view.pins;
        let query=search.query(cx);
        let mut matches=store.data.artifacts.iter().rev().filter(|a|
            query.split_whitespace().all(|s|a.display_name.to_lowercase().contains(s)||a.artifact_id.to_lowercase().contains(s)||source(a).to_lowercase().contains(s)||a.files.iter().any(|f|f.path.to_lowercase().contains(s)))).collect::<Vec<_>>();
        matches.sort_by_key(|a|pins.active()!=Some(&a.artifact_id));
        let (tools,rows)=search.page(&matches,self.narrow,cx);
        body=body.child(tools);
        for (index,a) in rows.iter().enumerate(){
            let id=&a.artifact_id;
            let Some(p)=pins.profile(id)else{continue;};
            let mut card=panel(cx).p_4().gap_2().child(summary(a,p,cx));
            let selected=pins.active()==Some(id);
            let mut choices=actions(cx);
            if let Some(model)=d.pin_match(a).and_then(|key|d.models.get(key)){
                let key=model.spec.id.clone();
                let checked=d.pin_checked(a).is_some();
                let profile=d.pin_profile(&key,p);
                let status=match (checked,selected,model.installed){
                    (true,true,_) if profile.is_ok()=>"Verified · Active for connected apps",
                    (true,false,_)=>"Verified on this device",
                    (_,_,true) if !d.models.has_engine(&key)=>"The local engine is missing. Open Model to review availability.",
                    (_,_,true) if let Some(issue)=d.models.folder_issue(&key)=>issue,
                    (false,true,_)=>"Verify this model to resume using it for connected apps.",
                    (_,_,true)=>"Verify the installed files to use this pin.",
                    _=>"Install the matching version from its model page.",
                };
                card=card.child(caption(format!("{} · {status}",display(model)),cx));
                if let Err(error)=profile{card=card.child(caption(error,cx).text_color(cx.theme().danger));}
                if checked{
                    let chat=key.clone();
                    let tuning=profile.clone().ok().flatten();
                    let chat_tuning=tuning.clone();
                    choices=choices.child(button(("pin-chat",index),"New chat").primary().disabled(profile.is_err()||pins.busy)
                        .on_click(cx.listener(move|s,_,w,cx|{
                            s.start_model_chat(&chat,false,w,cx);
                            s.edit_current(false,cx,|c|c.model_profile=chat_tuning.clone());
                        })));
                    if let Some(pin)=tuning && (p.context_length!=model.spec.context_tokens||p.temperature.is_some()||p.top_p.is_some()||p.seed.is_some()){
                        let pair=vec![Variant::new(&key,false),Variant::pinned(&key,id,pin)];
                        choices=choices.child(button(("pin-compare",index),"Compare defaults").disabled(pins.busy)
                            .on_click(cx.listener(move|s,_,w,cx|s.select_models(pair.clone(),true,w,cx))));
                    }
                }else if model.installed&&d.models.has_engine(&key){
                    let verify=key.clone();
                    choices=choices.child(button(("pin-verify",index),"Verify").primary()
                        .disabled(d.catalog.active.is_some()||pins.busy).on_click(cx.listener(move|s,_,_,cx|{
                            s.scroll.set_offset(point(px(0.),px(0.)));
                            s.desk.update(cx,|d,cx|d.model_task(&verify,false,Action::Verify,cx));
                        })));
                }
                if model.spec.is_gguf&&(!cfg!(target_os="macos")||d.models.structured(&key)){
                    let pin=id.clone();
                    choices=choices.child(button(("pin-edit",index),"Edit settings…").disabled(pins.busy)
                        .on_click(cx.listener(move|s,_,w,cx|s.pin_edit(&pin,w,cx))));
                }
                choices=choices.child(self.link(("pin-info",index),"Model",Area::Local.at("models").detail(key),cx));
                if checked||selected{
                    let next=(!selected).then(||id.clone());
                    choices=choices.child(button(("pin-select",index),if selected{"Clear for apps"}else{"Use for apps"}).disabled(pins.busy||!selected&&profile.is_err())
                        .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.change_pin(Change::Select(next.clone()),cx)))));
                }
            }else{card=card.child(caption("Reference only · No version in this catalog matches all files.",cx));}
            let (export,save,drop_id,details)=(id.clone(),id.clone(),id.clone(),id.clone());
            choices=choices.child(button(("pin-list",index),"File list").ghost()
                .on_click(cx.listener(move|s,_,w,cx|s.show_pin_files(&details,w,cx))));
            choices=choices.child(button(("pin-copy",index),"Copy recipe").ghost().on_click(cx.listener(move|s,_,_,cx|{
                let value=s.desk.read(cx).catalog.pins.export(&export);
                if let Some(text)=value{copy(text,cx);s.notice("Recipe copied. Keep the model and hardware details private.",cx);}
                else{s.notice("Couldn’t copy this recipe. Check the saved settings and 1 MB limit.",cx);}
            }))).child(button(("pin-save",index),"Save recipe…").ghost().on_click(cx.listener(move|s,_,_,cx|{
                let value=s.desk.read(cx).catalog.pins.export(&save);
                if let Some(text)=value{s.save_export("Model.cloak-model-recipe.json",text.into_bytes(),cx);}
                else{s.notice("Couldn’t export this recipe. Check the saved settings and 1 MB limit.",cx);}
            }))).child(button(("pin-remove",index),"Remove…").ghost().disabled(pins.busy)
                .on_click(cx.listener(move|s,_,w,cx|s.pin_review(Change::Remove(drop_id.clone()),w,cx))));
            body=body.child(card.child(choices));
        }
        page.child(body).into_any_element()
    }

    pub(super) fn pin_catalog(&mut self,p:&Package,w:&mut Window,cx:&mut Context<Self>){
        let pair=self.desk.read(cx).pin_for(p);
        self.pin_review(Change::Save(Box::new(pair)),w,cx);
    }

    fn pick_recipe(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Open recipe".into())});
        self.model_view.picker=Some(cx.spawn_in(w,async move|weak,cx|{
            let choice=picker.await;
            let result=match choice{
                Ok(Ok(Some(mut files)))=>if let Some(path)=files.pop(){
                    smol::unblock(move||String::from_utf8(crate::library::source_file(&path,1<<20,&["json"]).ok()?).ok()).await.map(Some)
                }else{Some(None)},
                Ok(Ok(None))=>Some(None),
                _=>None,
            };
            let _=weak.update_in(cx,|s,w,cx|{
                s.model_view.picker=None;
                match result{
                    Some(Some(raw))=>s.recipe_import(raw,w,cx),
                    None=>s.notice("Choose a JSON model recipe up to 1 MB.",cx),
                    _=>{}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn paste_recipe(&self,w:&mut Window,cx:&mut Context<Self>){
        let text=cx.new(|cx|TextareaState::new(w,cx).placeholder("Paste recipe JSON"));
        let first=Cell::new(true);
        let weak=cx.weak_entity();
        let issue=std::rc::Rc::new(Cell::new(None::<&'static str>));
        w.open_dialog(cx,move|dialog,w,cx|{
            let weak=weak.clone();
            if first.replace(false){text.update(cx,|f,cx|f.focus(w,cx));}
            let field=text.clone();
            let error=issue.clone();
            dialog.title(dialog_heading(compact_label(w,"Import model recipe","Recipe"))).p(px(14.)).w((w.viewport_size().width-px(22.)).min(px(600.)))
                .child(v_flex().gap_2().flex_shrink_0()
                    .child(Textarea::new(&text).h((w.viewport_size().height*0.31).min(px(225.))).text_align(TextAlign::Left)
                        .accessibility_id("recipe-json").aria_label("Model recipe JSON"))
                    .child(caption(issue.get().unwrap_or("Review model and file details before saving."),cx)))
                .footer(actions(cx).justify_end()
                    .child(button("pin-cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("pin-review","Review").primary().on_click(move|_,w,cx|{
                        match pins::decode(field.read(cx).value().trim()){
                            Err(e)=>{error.set(Some(e));w.refresh();}
                            Ok(record)=>{w.close_dialog(cx);let _=weak.update(cx,|s,cx|s.pin_review(Change::Import(Box::new(record)),w,cx));}
                        }
                    })))
        });
    }

    pub(crate) fn recipe_import(&mut self,raw:String,w:&mut Window,cx:&mut Context<Self>){
        match pins::decode(raw.trim()){
            Ok(bundle)=>self.pin_review(Change::Import(Box::new(bundle)),w,cx),
            Err(message)=>self.notice(message,cx)
        }
    }
}
impl Workspace{
    pub(super) fn pin_review(&mut self,change:Change,w:&mut Window,cx:&mut Context<Self>){
        let snapshot=self.desk.read(cx).catalog.pins.store.clone();
        let Some(snapshot)=snapshot else{self.notice("Open Pinned models to check the library.",cx);return;};
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            let weak=weak.clone();
            let Some(owner)=weak.upgrade()else{return dialog;};
            let d=owner.read(cx).desk.read(cx);
            let stale=d.catalog.pins.store.as_ref().is_none_or(|next|!Arc::ptr_eq(&snapshot,next));
            let (art,profile)=match &change{
                Change::Save(pair)=>(&pair.0,&pair.1),
                Change::Import(b)=>(&b.artifact,&b.profile),
                Change::Remove(id)=>{
                    let art=snapshot.data.artifacts.iter().find(|a|&a.artifact_id==id);
                    let p=snapshot.data.profiles.iter().find(|p|&p.artifact_id==id);
                    let Some(pair)=art.zip(p)else{return dialog;};pair
                }
                _=>return dialog,
            };
            let remove=matches!(change,Change::Remove(_));
            let replaces=snapshot.data.artifacts.iter().any(|a|a.artifact_id==art.artifact_id);
            let full=!replaces&&snapshot.data.artifacts.len()>=200;
            let verb=if remove{"Remove"}else if replaces{"Replace"}else{"Pin"};
            let mut info=summary(art,profile,cx);
            let warning=if stale{"Pins changed in another window. Close and review again."}
                else if full{"Up to 200 pins fit here. Remove older pins to make room."}
                else if remove{"Removes this pin, its settings and checks. Existing model files and chats stay on this device."}
                else if replaces{"Replaces the matching pin and settings. The model files and existing chats stay unchanged."}
                else{"Stores a model reference and settings on this device. No model files will be downloaded."};
            info=info.child(divider(cx)).child(caption(warning,cx));
            if !remove{
                let name=d.pin_match(art).map(|id|d.models.label(id));
                info=info.child(caption(name.map_or_else(||"No catalog match. You can keep this as a reference.".to_string(),
                    |name|format!("Catalog match · {name}")),cx));
                if matches!(change,Change::Import(_)){
                    if let Some(key)=d.pin_match(art)&&let Err(reason)=d.pin_profile(key,profile){
                        info=info.child(caption(format!("This pin can’t run with these settings. {reason}"),cx).text_color(cx.theme().danger));
                    }
                    info=info.child(caption("Only a verified catalog match can run. Adapter paths and earlier checks won’t transfer.",cx));
                }
            }
            if d.catalog.pins.active()==Some(&art.artifact_id){
                info=info.child(caption("Connected apps will return to the local default.",cx));
            }
            let edit=change.clone();
            dialog.title(dialog_heading(if remove{compact_label(w,"Remove pin?","Remove?")}else{compact_label(w,"Review model pin","Review")})).p(px(14.))
                .w((w.viewport_size().width-px(22.)).min(px(570.))).child(info.flex_shrink_0())
                .footer(actions(cx).justify_end()
                    .child(button("keep-pins",compact_label(w,"Cancel","Back")).on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("apply-pin",verb).when(remove,|b|b.danger()).when(!remove,|b|b.primary())
                    .disabled(full||stale||d.catalog.pins.busy).on_click(move|_,w,cx|{
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|{
                            s.desk.update(cx,|d,cx|d.change_pin(edit.clone(),cx));
                            s.model_view.pins.field.update(cx,|q,cx|q.set_value("",w,cx));
                            s.model_view.pins.reset();
                            s.go(Area::Local.at("models").detail("pins"),w,cx);
                            s.scroll.set_offset(point(px(0.),px(0.)));
                        });
                    })))
        });
    }
}
impl Workspace{
    fn pin_edit(&self,id:&str,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let d=desk.read(cx);
        let pins=&d.catalog.pins;
        let Some((art,p))=pins.get(id).zip(pins.profile(id))else{return;};
        let Some(model)=d.pin_match(art).and_then(|key|d.models.get(key))else{return;};
        let (snapshot,art,p,key,limit)=(pins.store.clone(),art.clone(),p.clone(),model.spec.id.clone(),model.spec.context_tokens);
        let fields=[p.context_length.to_string(),p.temperature.map(|n|n.to_string()).unwrap_or_default(),
            p.top_p.map(|n|n.to_string()).unwrap_or_default(),p.seed.map(|n|n.to_string()).unwrap_or_default()]
            .map(|value|cx.new(|cx|InputState::new(w,cx).default_value(value).placeholder("Automatic")));
        let first=Cell::new(true);
        let previous=Cell::new(None);
        let scroll=ScrollHandle::new();
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){fields[0].update(cx,|f,cx|f.focus(w,cx));}
            let d=desk.read(cx);
            let pins=&d.catalog.pins;
            let parsed=(||{
                if !snapshot.as_ref().zip(pins.store.as_ref()).is_some_and(|(a,b)|Arc::ptr_eq(a,b)){
                    return Err("Pins changed in another window. Close and review again.");
                }
                let [context,temp,top,seed]=fields.each_ref().map(|f|f.read(cx).value().trim().to_string());
                let mut edit=p.clone();
                edit.context_length=context.parse().map_err(|_|"Enter a whole number of context tokens.")?;
                edit.temperature=(!temp.is_empty()).then(||temp.parse()).transpose().map_err(|_|"Enter a number for Temperature or leave it blank.")?;
                edit.top_p=(!top.is_empty()).then(||top.parse()).transpose().map_err(|_|"Enter a number for Top P or leave it blank.")?;
                edit.seed=(!seed.is_empty()).then(||seed.parse()).transpose().map_err(|_|"Enter a whole number for Seed or leave it blank.")?;
                d.pin_profile(&key,&edit)?;
                edit.refresh_fingerprint();
                Ok(edit)
            })();
            let focused=fields.iter().position(|field|field.read(cx).focus_handle(cx).is_focused(w));
            if previous.replace(focused)!=focused&&let Some(i)=focused{scroll.scroll_to_item(i+1);}
            let short=w.viewport_size().width<w.rem_size()*20.;
            let mut form=sheet("edit-pin",w).track_scroll(&scroll).flex_shrink_0()
                .max_h((w.viewport_size().height-px(140.)-w.rem_size()*3.8).min(w.rem_size()*29.).max(px(98.)))
                .child(v_flex().gap_1().child(section(middle(&art.display_name,if short{14}else{72})))
                    .child(caption(format!("2,048 to {} tokens. Blank fields use defaults.",number(limit as usize)),cx)));
            for ((id,label),field) in [("pin-context","Context tokens"),("pin-temperature","Temperature"),("pin-top-p","Top P"),("pin-seed","Seed")].into_iter().zip(&fields){
                form=form.child(v_flex().min_w_0().gap_1().py_1().child(caption(label,cx))
                    .child(Input::new(field).id(id).aria_label(label).text_align(TextAlign::Left)));
            }
            let active=pins.active()==Some(&art.artifact_id);
            form=form.child(caption(if active{"Connected apps will return to the local default. Choose Use for apps again to apply the new settings."}
                else{"Only new chats using this pin will change."},cx));
            if let Err(message)=&parsed{form=form.child(caption(*message,cx).text_color(cx.theme().danger));}
            let (desk,art,reset)=(desk.clone(),art.clone(),fields.clone());
            form=form.child(actions(cx).child(button("reset-tuning","Reset").ghost().tooltip("Restore the model’s default settings")
                        .on_click(move|_,w,cx|for (i,field) in reset.iter().enumerate(){
                            field.update(cx,|f,cx|f.set_value(if i==0{limit.to_string()}else{String::new()},w,cx));
                        })));
            dialog.title(dialog_heading(compact_label(w,"Edit model settings","Settings"))).p(px(14.)).w((w.viewport_size().width-px(22.)).min(px(510.)))
                .child(form).footer(actions(cx).justify_end()
                    .child(button("cancel-tuning","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("save-tuning","Save").primary().disabled(pins.busy||parsed.as_ref().is_err()||parsed.as_ref().ok()==Some(&p))
                        .on_click(move|_,w,cx|{
                            if let Ok(edit)=&parsed{
                                desk.update(cx,|d,cx|d.change_pin(Change::Save(Box::new((art.clone(),edit.clone()))),cx));
                                w.close_dialog(cx);
                            }
                        })))
        });
    }
}
impl Workspace{
    fn show_pin_files(&mut self,key:&str,w:&mut Window,cx:&mut Context<Self>){
        use std::fmt::Write;
        let Some(art)=self.desk.read(cx).catalog.pins.get(key)else{return;};
        let mut contents=format!("{}\n{}\n",art.display_name,source(art));
        for file in &art.files{
            let _=writeln!(contents,"\n{}\n{} · {}\n{}",file.path,file.role,file.size_bytes.map_or_else(||"Size unknown".into(),size),
                file.sha256.as_ref().map_or_else(||"No digest".into(),|d|format!("SHA-256 · {d}")));
        }
        let weak=cx.weak_entity();
        let id=format!("pin-files-{key}");
        self.reading.remove(&id);
        w.open_dialog(cx,move|dialog,w,cx|{
            let Ok(list)=weak.update(cx,|s,cx|s.text_sections(&id,&contents,cx))else{return dialog;};
            dialog.title(dialog_heading(compact_label(w,"Pinned files","Files"))).p(px(14.)).w((w.viewport_size().width-px(22.)).min(px(670.)))
                .child(list.flex_shrink_0()).footer(actions(cx).justify_end().child(button("pin-files-done","Done").on_click(|_,w,cx|w.close_dialog(cx))))
        });
    }
}
