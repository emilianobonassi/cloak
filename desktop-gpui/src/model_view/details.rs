use super::*;

impl Workspace {
    pub(super) fn model_info(&self,key:&str,cx:&Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        let view=page_scroll("models-info",&self.scroll,self.narrow,cx);
        let mut body=stack().gap_3().child(h_flex().flex_row_dir(cx).justify_flex_start().child(self.back_link("library-back","All models",Area::Local.at("models"),cx)));
        let Some(package)=d.models.package(key,false) else{return view.child(body.child(section("This model is no longer in the catalog."))).into_any_element();};
        let item=&package.model;
        let spec=&item.spec;
        let ready=d.models.runnable(item);
        let default=d.prefs.default_model==key;
        let name=display(item);
        let heading=if self.narrow && name.chars().count()>22{section(name)}else{title(name)};
        body=body.child(heading)
            .child(caption(format!("{} · {} · {} · {}",spec.role_title,if spec.has_mmproj{"Text and images"}else{"Text"},spec.engine,spec.license),cx))
            .when(default,|v|v.child(caption("Selected by default for new local chats.",cx)))
            .when_some(self.model_job_for(key,cx),|v,job|v.child(job));
        if let Some(state)=&self.model_view.share{
            return view.child(body.child(self.share_panel(state,cx))).into_any_element();
        }
        body=body.when_some(self.inspection_panel(cx),|v,p|v.child(p));
        let mut controls=actions(cx);
        if ready{controls=controls.child(self.chat_with_model(&package,cx)).child(self.try_model(&package,cx));}
        if d.catalog.pins.get(key).is_some_and(|a|d.pin_match(a)==Some(key)){
            controls=controls.child(self.link("pinned-settings","Pinned models",Area::Local.at("models").detail("pins"),cx));
        }else{
            let item=package.clone();
            controls=controls.child(button("pin-model","Pin settings…").disabled(d.catalog.pins.busy||d.catalog.pins.store.is_none())
                .on_click(cx.listener(move|s,_,w,cx|s.pin_catalog(&item,w,cx))));
        }
        controls=controls.child(self.ready_link(key,cx));
        if ready||default{
            let id=key.to_owned();
            controls=controls.child(button("default-model",if default{"Clear default"}else{"Set as default"}).on_click(cx.listener(move|s,_,w,cx|{
                s.change(w,cx,|p|p.default_model=if default{String::new()}else{id.clone()});
            })));
        }
        let cap=d.engine.memory.snapshot().memory_budget_bytes;
        let mut info=panel(cx).p_4().gap_2()
            .child(section(ready_label(d,item)))
            .child(caption(format!("Worker model · {}",spec.manifest_name),cx))
            .child(caption(format!("{} of files · {} GiB memory · {}",size(package.bytes()),spec.memory_gib,
                count(spec.context_tokens as usize,"token","tokens")),cx));
        if let Some(cap)=cap{
            let budget=gib(cap);
            let detail=if spec.memory_gib>budget{
                format!("Above this desk’s {budget:.1} GiB memory budget. Choose a smaller model to run a local chat. Your selection will stay as it is.")
            }else{format!("Fits the {budget:.1} GiB memory budget by estimate.")};
            info=info.child(caption(detail,cx));
        }
        if !d.models.has_engine(key){
            info=info.child(caption(format!("The {} runtime is missing. You can still inspect and verify files.",spec.engine),cx));
        }
        body=body.child(info.child(controls));
        if d.engine.resident().is_some_and(|m|m.model.id()==key){body=body.child(self.memory_panel(cx));}
        body=body.child(self.package_card(&package,cx));
        if let Some(adapter)=d.models.package(key,true){body=body.child(self.package_card(&adapter,cx));}
        body=body.child(panel(cx).child(row("Need help with this model?",
            "Review a Patchbay draft with just the public model ID. Nothing is sent.",
            self.model_draft("model-help",key.to_owned(),"download",cx),self.narrow,cx)));
        view.child(body).into_any_element()
    }

    pub(super) fn model_draft(&self,id:&'static str,key:String,subject:&'static str,cx:&Context<Self>)->Button{
        button(id,"Draft question").on_click(cx.listener(move|s,_,w,cx|{
            let text=format!("Model · {key}\n\nWhat I expected\n\nWhat happened\n\nWhat I tried\n");
            s.new_regents_draft("patchbay",format!("Help with model {subject}"),text,w,cx);
        }))
    }

    pub(super) fn chat_with_model(&self,package:&Package,cx:&Context<Self>)->Button {
        let id=package.model.spec.id.clone();
        let adapter=package.adapter;
        button(if adapter{"adapter-chat"}else{"use-model"},if adapter{"Adapter chat"}else{"New chat"}).primary()
            .on_click(cx.listener(move|s,_,w,cx|{
                s.start_model_chat(&id,adapter,w,cx);
            }))
    }

    pub(super) fn start_model_chat(&mut self,id:&str,adapter:bool,w:&mut Window,cx:&mut Context<Self>){
        self.start_chat(w,cx);
        self.edit_current(false,cx,|c|{c.model=id.to_owned();c.adapter=adapter;c.route=None;});
    }

    fn package_card(&self,p:&Package,cx:&Context<Self>)->Div {
        let d=self.desk.read(cx);
        let base=&p.model;
        let id=&base.spec.id;
        let key=p.key();
        let addon=p.adapter;
        let installed=p.dir.is_some();
        let shared=p.shared(&d.models);
        let failed=d.models.failed.contains(key);
        let proof=d.catalog.verified.get(key);
        let busy=d.catalog.active.is_some()||self.model_view.picker.is_some();
        let mut card=panel(cx).p_4().gap_2().child(section(if addon{"Optional adapter"}else{"Model files"}))
            .child(caption(format!("{} · {}",size(p.bytes()),count(p.files().len(),"file","files")),cx));
        if addon{
            card=card.child(div().text_sm().child(key.to_owned()))
                .child(caption("Only chats you start with this adapter use it. Regular chats keep the base model.",cx));
        }
        if let Some(issue)=d.models.folder_issue(key){card=card.child(caption(issue,cx));}
        let mut actions=actions(cx);
        if installed{
            if failed{card=card.child(caption("Verification failed. Correct the files, then verify again to use them.",cx));}
            let place=if shared{"Shared library · Read only"}else{"This desk"};
            card=card.child(div().text_sm().child(place));
            if let Some(receipt)=proof{
                card=card.child(caption(format!("Checked all files on {} UTC",receipt.verified_at.format("%b %-d at %H:%M")),cx));
            }else if !failed{card=card.child(caption("File sizes match. Verify to check the contents.",cx));}
            if addon&&d.models.choose(id,true).is_some(){
                actions=actions.child(self.chat_with_model(p,cx)).child(self.try_model(p,cx));
                let base=id.clone();
                actions=actions.child(button("trial-both","Compare both").on_click(cx.listener(move|s,_,w,cx|{
                    s.select_models(vec![Variant::new(&base,false),Variant::new(&base,true)],true,w,cx);
                })));
            }
            if shared{
                let id=id.clone();
                card=card.child(caption("A desk copy leaves the originals in place. The next new request loads the verified copy.",cx));
                actions=actions.child(button(if addon{"adopt-adapter"}else{"adopt-model"},"Copy to desk").disabled(busy)
                    .on_click(cx.listener(move|s,_,_,cx|{
                        s.scroll.set_offset(point(px(0.),px(0.)));
                        s.desk.update(cx,|d,cx|d.model_task(&id,addon,Action::Adopt,cx));
                    })));
            }
            actions=actions.child(self.verify_files(id,addon,cx).disabled(busy));
            let package=p.clone();
            actions=actions.child(button(if addon{"export-adapter"}else{"export-model"},"Export…").disabled(busy)
                .on_click(cx.listener(move|s,_,_,cx|s.export_model(package.clone(),cx))));
            if let Some(dir)=&p.dir{
                let path=if addon{d.models.adapter_path(key).map(ToOwned::to_owned)}else{base.weights_path.clone()}.unwrap_or_else(||dir.clone());
                actions=actions.child(button(if addon{"show-adapter"}else{"show-model"},"Show in folder").on_click(move|_,_,cx|cx.reveal_path(&path)));
                let receipt=catalog::record_path(dir,p.key());
                if !shared&&receipt.is_file(){
                    actions=actions.child(button(if addon{"adapter-receipt"}else{"model-receipt"},"Show receipt").on_click(move|_,_,cx|cx.reveal_path(&receipt)));
                }
            }
            card=card.child(actions).child(caption("Review the format and destination before exporting. Cloak checks every file, then creates a new folder.",cx));
        }else if let Some(job)=d.catalog.active.as_ref().filter(|j|j.id==key){
            card=card.child(caption(job.progress_note().to_owned(),cx));
        }else{
            let saved=if addon{base.unfiltered.as_ref().map_or(0,|a|a.downloaded_bytes)}
                else{base.partial_bytes.saturating_add(base.installed_bytes)};
            if saved>0{card=card.child(caption(format!("{} already on disk. Resume to reuse matching files.",size(saved)),cx));}
            if free_bytes(&d.host.root).is_some_and(|bytes|p.bytes().saturating_sub(saved)>bytes){
                card=card.child(caption("There isn’t enough free space for this download.",cx));
            }
            let inspect=p.clone();
            actions=actions.child(button(if addon{"import-adapter"}else{"import-model"},"Import files…").disabled(busy)
                .on_click(cx.listener(move|s,_,_,cx|s.inspect_model(Some(inspect.clone()),None,cx))));
            if downloads(&d.prefs)&&d.models.has_engine(id){
                let package=p.clone();
                actions=actions.child(button(if addon{"get-adapter"}else{"get-model"},if saved>0{"Resume…"}else{"Download…"}).primary().disabled(busy)
                    .on_click(cx.listener(move|s,_,w,cx|s.download_sheet(&package,w,cx))));
            }else if !downloads(&d.prefs){
                card=card.child(caption(format!("{} pauses downloads. Import a local folder or change the connection setting.",d.prefs.network()),cx));
                actions=actions.child(self.link(if addon{"adapter-network"}else{"model-network"},"Connections",Area::Settings.home(),cx));
            }
            card=card.child(actions);
        }
        let expanded=self.model_view.expanded.contains_key(key);
        let history=p.clone();
        let key=key.to_owned();
        let package=p.clone();
        let (repo,gguf)=(p.repo().to_owned(),p.model.spec.is_gguf);
        card=card.child(divider(cx).mx_0()).child(section(p.repo().to_owned()))
            .child(caption(format!("Revision · {}",review::revision(p.revision(),self.narrow)),cx))
            .child(super::actions(cx)
                .child(button(if addon{"adapter-files"}else{"model-files"},if expanded{"Hide files"}else{"File list"}).selected(expanded)
                    .on_click(cx.listener(move|s,_,_,cx|{
                        let selected=&mut s.model_view.expanded;
                        if expanded{selected.remove(&key);}else{selected.insert(key.clone(),if shared{None}else{history.copy_history()});}
                        cx.notify();
                    })))
                .when(!addon,|v|v.child(button("compare-repo","Compare revision…")
                    .on_click(cx.listener(move|s,_,w,cx|s.show_repo(&repo,gguf,w,cx)))))
                .child(button(if addon{"adapter-copy"}else{"model-copy"},"Copy file list").on_click(cx.listener(move|s,_,_,cx|{
                    let record=package.record(s.desk.read(cx).catalog.verified.get(package.key()));
                    if let Ok(text)=serde_json::to_string_pretty(&record){
                        copy(text,cx);s.notice("Copied the source and file checksums.",cx);
                    }
                }))));
        if expanded{
            if let Some(Some((dir,record)))=self.model_view.expanded.get(p.key())&&p.dir.as_ref()==Some(dir){
                card=card.child(caption(record.clone(),cx));
            }
            for file in p.files(){
                card=card.child(divider(cx).mx_0()).child(div().text_sm().child(file.path.clone()))
                    .child(caption(format!("{} · SHA-256 · {}",size(file.size),review::grouped(&file.sha256)),cx));
                if file.source_repo!=p.repo()||file.source_revision!=p.revision(){
                    card=card.child(caption(format!("{} · {}",file.source_repo,review::revision(&file.source_revision,self.narrow)),cx));
                }
            }
        }
        card
    }

    fn download_sheet(&self,package:&Package,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let package=package.clone();
        w.open_dialog(cx,move|dialog,w,cx|{
            let d=desk.read(cx);
            let (desk,id,addon)=(desk.clone(),package.model.spec.id.clone(),package.adapter);
            let can=downloads(&d.prefs)&&d.catalog.active.is_none();
            dialog.title(dialog_heading(compact_label(w,"Download files?","Download?"))).w((w.viewport_size().width-px(24.)).min(px(485.))).p(px(14.))
                .child(sheet("get-model-body",w).child(v_flex().gap_2()
                    .child(section(format!("{} · {}",package.repo(),size(package.bytes()))))
                    .child(caption("Cloak contacts Hugging Face directly. The host sees your IP address and requested files. No chat or profile text is sent.",cx))
                    .child(caption("Cloak checks file sizes and checksums after download. Pause and resume from Models.",cx))
                    .when(!can,|p|p.child(caption("Downloads are unavailable. Check your connection setting or the current transfer.",cx)))))
                .child(h_flex().flex_wrap().gap_2().justify_end().child(button("cancel-get","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("confirm-get",compact_label(w,"Download","Get")).primary().disabled(!can).on_click(move|_,w,cx|{
                        w.close_dialog(cx);desk.update(cx,|d,cx|d.model_task(&id,addon,Action::Download,cx));
                    })))
        });
    }
}
