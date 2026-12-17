use std::cell::Cell;
use crate::{Workspace,Desk,chat::{Conversation,Turn,Mode,fresh},project::{Project,ProjectCommit,Review,ReviewState,SAMPLE_REQUEST},ui::*};
use gpui_kit::{base::SelectableText,component::checkbox::Checkbox};

impl Desk {
    fn edit_scope(&mut self,id:&str,cx:&mut Context<Self>,change:impl FnOnce(&mut Project)){
        self.edit_chat(id,false,cx,|c|{
            if !c.running() && !c.committing() && let Some(p)=&mut c.project {
                change(p);
                p.generation=fresh();
            }
        });
    }

    pub fn update_review(&mut self,id:&str,turn:&str,cx:&mut Context<Self>,f:impl FnOnce(&mut Review)) {
        self.edit_chat(id,false,cx,|chat|{
            chat.modified_turn=chat.turns.iter().position(|t|t.id==turn);
            if let Some(r)=chat.turns.iter_mut().find(|t|t.id==turn).and_then(|t|t.review.as_mut()) {f(r);}
        });
    }

    pub fn commit_project(&mut self,id:&str,turn:&str,digest:&str,undo:bool,cx:&mut Context<Self>){
        let Some(chat)=self.chats.items.get(id).filter(|c|c.mode==Mode::Agent && !c.running() && !c.committing() && !c.deleting) else {return;};
        let Some(project)=chat.project.as_ref().filter(|p|p.attached() && !p.read_only) else {return;};
        let Some(r)=chat.turns.iter().find(|t|t.id==turn).and_then(|t|t.reviews().find(|r|r.digest(project,undo)==digest)) else {return;};
        let allowed=matches!((&r.state,undo),(ReviewState::Proposed,false)|(ReviewState::Saved,true));
        let verify=matches!(r.state,ReviewState::Uncertain(_)) && undo==r.restoring;
        if !(allowed || verify) || project.identity!=r.identity {return;}
        let changes=r.selected(undo);
        if changes.is_empty(){return;}
        let operation=r.operation.clone();
        let action=ProjectCommit{operation:operation.clone(),project:project.clone(),changes,undo};
        self.edit_chat(id,false,cx,|c|{
            c.modified_turn=c.turns.iter().position(|t|t.id==turn);
            c.settled.retain(|op|*op!=operation);
            if let Some(r)=c.turns.iter_mut().find(|t|t.id==turn).and_then(|t|t.reviews_mut().find(|r|r.operation==operation)) {
                r.warning=None;r.restoring=undo;
                r.state=if undo{ReviewState::Undoing}else{ReviewState::Applying};
            }
        });
        let task=self.archive.run(move |lib|if verify {action.outcome()}else{action.commit(lib)});
        let (id,turn)=(id.to_owned(),turn.to_owned());
        cx.spawn(async move |weak,cx| {
            let result=task.recv().await.unwrap_or_else(|_|ReviewState::Uncertain("Couldn’t verify the results. Check the files.".into()));
            let _=weak.update(cx,|d,cx|{
                let resolved=!matches!(result,ReviewState::Uncertain(_));
                d.edit_chat(&id,false,cx,|c|{
                    c.modified_turn=c.turns.iter().position(|t|t.id==turn);
                    if let Some(t)=c.turns.iter_mut().find(|t|t.id==turn) {
                        t.finish_review(&operation,result);
                        if resolved {c.settled.push(operation);}
                    }
                });
            });
        }).detach();
    }
}

impl Workspace {
    pub fn sample_project(&mut self,w:&mut Window,cx:&mut Context<Self>) {
        if let Some(chat)=self.desk.read(cx).chats.items.get(&self.chat.id).filter(|c| c.started()) {
            if let Some(route)=chat.route{self.cloud_chat(route,w,cx);}else{self.start_chat(w,cx);}
        }
        let root=self.desk.read(cx).host.root.clone();
        let id=self.chat.id.clone();
        cx.spawn_in(w,async move|weak,cx| {
            let result=smol::unblock(move||Project::sample(&root)).await;
            let _=weak.update_in(cx,|s,w,cx|match result {
                Ok(project)=>{
                    s.desk.update(cx,|d,cx|d.edit_chat(&id,false,cx,|c|{
                        c.project=Some(project);
                        c.mode=Mode::Agent;
                        if c.draft.is_empty(){c.draft=SAMPLE_REQUEST.into();}
                    }));
                    if s.chat.id==id {s.chat.input.update(cx,|i,cx|i.focus(w,cx));}
                }
                Err(_)=>s.notice("Couldn’t make the example folder. Check available disk space.",cx),
            });
        }).detach();
    }

    pub fn pick_project(&self,w:&mut Window,cx:&mut Context<Self>) {
        let weak=cx.weak_entity();
        let target=self.chat.id.clone();
        let cloud=self.desk.read(cx).chats.items.get(&target).is_some_and(|c|c.route.is_some());
        w.open_dialog(cx,move |dialog,w,_|{
            let view=weak.clone();
            let id=target.clone();
            dialog.title(dialog_heading("Work on a folder")).w((w.viewport_size().width-px(26.)).min(px(470.)))
                .child(div().id("scope").max_h(w.viewport_size().height*0.49).overflow_y_scroll()
                    .child(div().text_sm().child(if cloud{"Agent can read visible text files in this folder and its subfolders. Review file names and content before each message goes to your provider. Saving changes requires a separate review."}else{"Agent can read visible text files in the folder you choose, including its subfolders. You can exclude files before sending. You review every proposed change before it’s saved."})))
                .child(h_flex().justify_end().flex_wrap().gap_2()
                    .child(button("cancel-folder","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("choose-folder","Choose folder…").primary().on_click(move |_,w,cx| {
                        w.close_dialog(cx);
                        let _=view.update(cx,|s,cx|s.choose_folder(id.clone(),cx));
                    })))
        });
    }

    fn choose_folder(&self,id:String,cx:&mut Context<Self>) {
        let picker=cx.prompt_for_paths(PathPromptOptions{files:false,directories:true,multiple:false,prompt:Some("Open project".into())});
        let prior=self.desk.read(cx).chats.items.get(&id).and_then(|c|c.project.clone());
        cx.spawn(async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else {return;};
            let Some(path)=paths.pop() else {return;};
            let result=smol::unblock(move ||match prior {
                Some(p) if !p.attached()=>p.reopen(path),
                _=>Project::open(path),
            }).await;
            let _=weak.update(cx,|s,cx|match result {
                Ok(project)=>s.desk.update(cx,|d,cx|d.edit_chat(&id,false,cx,|c|{
                    if !c.running() && !c.committing(){c.project=Some(project);c.mode=Mode::Agent;}
                })),
                Err(_)=>s.notice("Couldn’t open that folder. Choose the original location, without shortcuts or links.",cx),
            });
        }).detach();
    }

    fn reattach(&mut self,cx:&mut Context<Self>) {
        let Some(p)=self.desk.read(cx).chats.items.get(&self.chat.id).and_then(|c|c.project.clone()) else {return;};
        if p.sample && p.path.starts_with(self.desk.read(cx).host.root.join("samples")) {
            match p.reopen(p.path.clone()) {
                Ok(project)=>self.edit_current(false,cx,|c|c.project=Some(project)),
                Err(_)=>self.notice("The example folder moved or was removed. Try a new sample.",cx),
            }
        } else {self.choose_folder(self.chat.id.clone(),cx);}
    }

    pub fn project_bar(&self,chat:&Conversation,cx:&Context<Self>)->Div {
        let row=h_flex().w_full().gap(px(5.)).px(px(3.));
        let Some(project)=&chat.project else {
            return row
                .child(button("try-sample","Try a sample").ghost().on_click(cx.listener(|s,_,w,cx|s.sample_project(w,cx))))
                .child(button("open-folder","Open folder").ghost().on_click(cx.listener(|s,_,w,cx|s.pick_project(w,cx))));
        };
        let name=if project.name.trim().is_empty(){"Project folder".to_string()}else{project.name.clone()};
        let state=if chat.mode==Mode::Ask {if self.narrow{"Paused"}else{"Paused in Ask"}} else if !project.attached() {"Access paused"}
            else if project.read_only {"Read-only"} else if chat.route.is_some(){if self.narrow{"Review"}else{"Review before sharing"}} else if self.narrow {"Local"} else {"On this device · Changes need approval"};
        let path=project.path.clone();
        row.child(button("project",name.clone()).ghost().px(px(4.)).icon(Glyph::FolderOpen).max_w(relative(if !project.attached(){0.41}else if self.narrow{0.51}else{0.58})).tooltip(format!("{name} · {state}"))
            .on_click(cx.listener(|s,_,w,cx|s.project_files(w,cx))))
            .when_else(project.attached(),|r|r.child(caption(state,cx).min_w_0().flex_1().truncate())
                .when(chat.mode==Mode::Agent,|r|r.child(button("mention-project","@").ghost().px(px(7.)).tooltip("Mention a project file").accessibility_label("Mention a project file").on_click(cx.listener(|s,_,w,cx|s.start_mention(w,cx)))))
                .child(tool("show-project",Glyph::FolderSearch,"Show project in file manager").on_click(move |_,_,cx|cx.reveal_path(&path))),
                |r|r.child(button("grant-again","Reconnect").on_click(cx.listener(|s,_,_,cx|s.reattach(cx)))))
    }

    pub fn project_files(&mut self,w:&mut Window,cx:&mut Context<Self>) {
        let Some(mut project)=self.desk.read(cx).chats.items.get(&self.chat.id).and_then(|c|c.project.clone()) else {return;};
        if !project.attached() {self.reattach(cx);return;}
        project.excluded.clear();
        let identity=project.identity.clone();
        let id=self.chat.id.clone();
        cx.spawn_in(w,async move|weak,cx| {
            let names=smol::unblock(move||project.files()).await;
            let _=weak.update_in(cx,|s,w,cx|match names {
                Ok(files) if s.chat.id==id && s.desk.read(cx).chats.items.get(&id).and_then(|c|c.project.as_ref()).is_some_and(|p|p.identity==identity)=>s.folder_dialog(id,files,w,cx),
                Ok(_)=>{},
                Err(_)=>s.notice("Couldn’t read this project folder.",cx),
            });
        }).detach();
    }


    fn folder_dialog(&self,id:String,names:Vec<String>,w:&mut Window,cx:&mut Context<Self>) {
        let desk=self.desk.clone();
        let Some(identity)=desk.read(cx).chats.items.get(&id).and_then(|c|c.project.as_ref()).map(|p|p.identity.clone()) else {return;};
        let names=std::rc::Rc::new(names);
        let query=cx.new(|cx|InputState::new(w,cx).placeholder("Filter files"));
        w.open_dialog(cx,move |dialog,w,cx|{
            let Some(chat)=desk.read(cx).chats.items.get(&id) else {return dialog.title(dialog_heading("Conversation closed"))};
            let Some(project)=chat.project.as_ref().filter(|p|p.identity==identity && p.attached()) else {return dialog.title(dialog_heading("Folder disconnected"))};
            let locked=chat.running() || chat.committing();
            let compact=w.viewport_size().width<w.rem_size()*37. || w.viewport_size().height<w.rem_size()*31.;
            let input=query.read(cx).value().trim().to_lowercase();
            let positions=names.iter().enumerate().filter_map(|(i,n)|(input.is_empty() || n.to_lowercase().contains(&input)).then_some(i)).collect::<Vec<_>>();
            let target=id.clone();
            let list_desk=desk.clone();
            let paths=names.clone();
            let n=positions.len();
            let wscale=w.rem_size()>px(21.);
            let mut items=v_flex().gap_2().w_full()
                .child(section(if project.name.trim().is_empty(){"Project folder".to_owned()}else{project.name.clone()}).min_w_0().truncate())
                .when(!compact,|v|v.child(caption(project.path.display().to_string(),cx))
                    .child(caption("Agent can read checked files. Unchecking a file keeps it on disk. Commands require a separate Linux environment.",cx)));
            let scope=desk.clone();
            let key=id.clone();
            items=items.child(h_flex().flex_wrap().gap_2().justify_between()
                .child(Checkbox::new("project.read-only").label("Read only").checked(project.read_only).disabled(locked)
                    .on_click(move|value,_,cx|scope.update(cx,|d,cx|d.edit_scope(&key,cx,|p|p.read_only=*value))))
                .child(caption(count(names.iter().filter(|n|!project.excluded.contains(*n)).count(),if compact {"file"}else{"file included"},if compact{"files"}else{"files included"}),cx)))
                .when(names.len()>6,|v|v.child(search("scope-filter",&query,"Filter files")))
                .child(divider(cx));
            if n==0 {
                items=items.child(caption(if names.is_empty(){"No readable text files in this folder."}else{"No matching files."},cx));
            } else {
                items=items.child(uniform_list("file-scope",n,move|range,_,cx|{
                    let Some(project)=list_desk.read(cx).chats.items.get(&target).and_then(|c|c.project.as_ref()) else {return vec![];};
                    range.map(|i|{
                        let name=&paths[positions[i]];
                        let selected=!project.excluded.contains(name);
                        let scope=list_desk.clone();
                        let key=target.clone();
                        let file=name.clone();
                        let label=middle(name,if compact && wscale {10}else if compact {24}else{62});
                        h_flex().w_full().min_w_0().h(rems(2.)).gap_2().overflow_hidden()
                            .child(Checkbox::new(("scope",positions[i])).accessibility_label(name.clone()).checked(selected).disabled(locked)
                                .on_click(move |value,_,cx|scope.update(cx,|d,cx|d.edit_scope(&key,cx,|p|{
                                    if *value {p.excluded.remove(&file);}else{p.excluded.insert(file.clone());}
                                }))))
                            .child(div().id(("scope-label",positions[i])).flex_1().min_w_0().truncate().text_sm().child(label)
                                .tooltip({let full=name.clone();move|w,cx|gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(w,cx)}))
                    }).collect()
                }).w_full().h((w.viewport_size().height*0.33).min(w.rem_size()*2.*n as f32)).flex_shrink_0());
            }
            let key=id.clone();
            let disconnect=desk.clone();
            dialog.title(dialog_heading("Project files")).w((w.viewport_size().width-px(22.)).min(px(580.))).p(px(14.))
                .child(div().id("scope-list").max_h(w.viewport_size().height*0.56).overflow_y_scroll().child(items))
                .child(h_flex().gap_2().flex_wrap().justify_end()
                    .child((if compact {tool("disconnect",Glyph::Unplug,"Disconnect folder")}else{button("disconnect","Disconnect")}).disabled(locked).on_click(move|_,w,cx|{
                        w.close_dialog(cx);
                        disconnect.update(cx,|d,cx|d.edit_chat(&key,false,cx,|c|{
                            if !c.running() && !c.committing() {c.project=None;c.mode=Mode::Ask;}
                        }));
                    }))
                    .child(button("close-scope","Done").primary().on_click(|_,w,cx|w.close_dialog(cx))))
        });
    }

    pub fn evidence(&self,chat:&Conversation,t:&Turn,cx:&Context<Self>)->Div {
        let mut view=v_flex().w_full().gap_2();
        if !t.sources.is_empty() {
            let turn=t.id.clone();
            view=view.child(h_flex().flex_wrap().gap_2().children(t.sources.iter().enumerate().map(|(i,source)| {
                let target=turn.clone();
                let name=if source.origin.is_some(){format!("[{}] {}",i+1,middle(&source.name,if self.narrow{12}else{28}))}else{middle(&source.name,28)};
                button(format!("source.{target}.{i}"),name).icon(Glyph::FileText)
                    .max_w_full().tooltip(source.name.clone()).on_click(cx.listener(move|s,_,w,cx|{
                        let Some(file)=s.desk.read(cx).chats.items.get(&s.chat.id)
                            .and_then(|c|c.turns.iter().find(|t|t.id==target)).and_then(|t|t.sources.get(i)) else {return;};
                        if file.origin.is_some(){
                            s.preview_citation(target.clone(),i,w,cx);
                        }else{s.read_text(file.name.clone(),file.text.clone(),w,cx);}
                    }))
            })));
        }
        let Some(review)=&t.review else {
            if let Some(p)=chat.project.as_ref().filter(|p|p.attached() && !p.read_only)
                && chat.mode==Mode::Agent && !chat.running() && !chat.committing() {
                view=view.child(h_flex().w_full().flex_wrap().gap_2().children(t.sources.iter().enumerate()
                    .filter(|(_,f)|f.from_project.as_ref()==Some(&p.identity) && !p.excluded.contains(&f.name))
                    .map(|(ix,f)|{
                        let target=t.id.clone();
                        button(format!("draft.{target}.{ix}"),format!("Edit {}",middle(&f.name,24))).max_w_full().ghost().icon(Glyph::Pencil)
                            .tooltip(format!("Draft a change to {}",f.name))
                            .on_click(cx.listener(move|s,_,w,cx|s.draft_from_source(&target,ix,w,cx)))
                    })));
            }
            return view;
        };
        for receipt in &t.receipts{view=view.child(self.review_panel(chat,t,receipt,false,cx));}
        view.child(self.review_panel(chat,t,review,true,cx))
    }

    fn review_panel(&self,chat:&Conversation,t:&Turn,review:&Review,current:bool,cx:&Context<Self>)->Div{
        let proposed=review.state==ReviewState::Proposed;
        let undo=review.state==ReviewState::Saved;
        let key=if current{&t.id}else{&review.operation};
        let connected=chat.project.as_ref().is_some_and(|p|p.identity==review.identity && p.attached() && !p.read_only);
        let excluded=chat.project.as_ref().is_some_and(|p|review.changes.iter().any(|c|c.selected && c.files().any(|f|p.excluded.contains(f))));
        let selectable=connected && chat.mode==Mode::Agent && !chat.running() && !chat.committing();
        let ready=selectable && !excluded;
        let changed=|path:&str|self.chat.watch.as_ref().is_some_and(|s|s.differs(&review.operation,path));
        let stale=review.changes.iter().any(|c|c.selected&&changed(&c.path));
        let label=review.description(!t.receipts.is_empty(),stale);
        let mut body=panel(cx).p(px(13.)).gap_2().child(section(label));
        if let ReviewState::Conflict(reason)|ReviewState::Uncertain(reason)=&review.state {
            body=body.child(caption(reason.clone(),cx));
        }
        if let Some(reason)=&review.warning{body=body.child(caption(format!("Last attempt · {reason}"),cx).text_color(cx.theme().danger));}
        for (ix,change) in review.changes.iter().enumerate() {
            let turn=t.id.clone();
            let op=review.operation.clone();
            let label=format!("{} · {}",change.verb(),change.label());
            let display=if self.narrow{format!("{} · {}",change.verb(),middle(&change.label(),24))}else{label.clone()};
            let edit=turn.clone();
            let pending=proposed&&(review.changes.len()>1||!t.receipts.is_empty()||!change.selected);
            let differs=changed(&change.path);
            body=body.child(h_flex().w_full().gap_2()
                .when(pending,|h|h.child(Checkbox::new(format!("include.{turn}.{ix}"))
                    .checked(change.selected).disabled(!selectable).accessibility_label(label.clone()).on_click(cx.listener(move|s,value,_,cx|{
                        s.desk.update(cx,|d,cx|d.update_review(&s.chat.id,&turn,cx,|r|{
                            if r.state==ReviewState::Proposed&&r.operation==op&&let Some(item)=r.changes.get_mut(ix){item.selected=*value;r.warning=None;}
                        }));
                    }))))
                .child(div().id(format!("name.{key}.{ix}")).min_w_0().flex_1().text_sm().child(display)
                    .tooltip(move|w,cx|gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(w,cx)))
                .when(proposed && change.after.is_some() && change.destination.is_none()&&!differs,|h|h.child(
                    tool(format!("revise.{edit}.{ix}"),Glyph::Pencil,"Edit proposal").disabled(!selectable)
                        .on_click(cx.listener(move|s,_,w,cx|s.revise_change(&edit,ix,w,cx))))));
            if differs&&undo {
                body=body.child(caption("This file changed after saving or is unavailable. Undo won’t overwrite newer work.",cx));
            }
            if proposed&&(differs||self.chat.watch.as_ref().is_some_and(|s|!s.live)){
                let turn=t.id.clone();
                let op=review.operation.clone();
                body=body.child(h_flex().flex_wrap().w_full().gap_2()
                    .child(button(format!("refresh.{turn}.{ix}"),"Review again").icon(Glyph::RefreshCw).disabled(!selectable)
                        .on_click(cx.listener(move|s,_,w,cx|s.compare_proposal(&turn,&op,ix,w,cx))))
                    .when(differs,|row|row.child(caption("File changed or unavailable",cx))));
            }
            if proposed && change.selected {
                body=body.child(v_flex().w_full().rounded(px(7.)).overflow_hidden()
                    .children(change.excerpt().into_iter().map(|(added,line)|{
                        let tone=if added {cx.theme().green}else{cx.theme().red};
                        h_flex().items_start().px_2().py_1().gap_2().w_full().bg(tone.opacity(0.11))
                            .child(div().font_semibold().w(px(12.)).flex_shrink_0().child(if added{"+"}else{"−"}))
                            .child(div().min_w_0().flex_1().text_sm().line_height(rems(1.25)).child(line))
                    })));
            }
        }
        let operation=review.operation.clone();
        body=body.child(button(format!("diff.{key}"),if self.narrow {"View diff"}else{"Show exact changes"}).ghost().icon(Glyph::GitCompare)
            .on_click(cx.listener(move|s,_,w,cx|s.exact_changes(&operation,w,cx))));
        if proposed || review.report.is_some() || (current&&self.desk.read(cx).check.as_ref().is_some_and(|a|a.turn==t.id)){
            body=body.child(self.check_panel(chat,t,review,ready,stale,cx));
        }
        if proposed || undo {
            let turn=t.id.clone();
            let digest=chat.project.as_ref().map(|p|review.digest(p,undo)).unwrap_or_default();
            let discard=turn.clone();
            let op=review.operation.clone();
            let n=review.changes.iter().filter(|c|c.selected).count();
            if !ready {
                body=body.child(caption(if excluded {"A selected file is excluded. Include it in Project files or deselect its change."} else if chat.mode==Mode::Ask {"Switch to Agent to resume this review."}
                    else if chat.running() {"Wait for the current reply or choose Stop."}else if chat.committing() {"Finishing another change…"}else{"Reconnect the original project and allow changes to continue."},cx));
            }else if proposed&&n==0{
                body=body.child(caption("Select the files you want to review and save.",cx));
            }
            body=body.child(h_flex().w_full().gap_2().flex_wrap()
                .child(button(format!("commit.{key}"),if undo{"Undo"}else{"Apply changes"}).primary().disabled(!ready || n==0)
                    .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.commit_project(&s.chat.id,&turn,&digest,undo,cx)))))
                .when(proposed,|h|h.child(button(format!("discard.{discard}"),"Discard").on_click(cx.listener(move|s,_,_,cx|{
                    s.desk.update(cx,|d,cx|d.update_review(&s.chat.id,&discard,cx,|r|if r.state==ReviewState::Proposed&&r.operation==op{r.state=ReviewState::Discarded;}));
                }))))
                .child(caption(count(n,"file","files"),cx)));
        } else if matches!(review.state,ReviewState::Uncertain(_)) {
            let turn=t.id.clone();
            let undo=review.restoring;
            let digest=chat.project.as_ref().map(|p|review.digest(p,undo)).unwrap_or_default();
            body=body.child(button(format!("verify.{key}"),"Check files").disabled(!ready)
                 .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.commit_project(&s.chat.id,&turn,&digest,undo,cx)))));
        } else if matches!(review.state,ReviewState::Conflict(_)) {
            let prompt=t.question.clone();
            body=body.child(button(format!("again.{key}"),"Review again").on_click(cx.listener(move|s,_,w,cx|{
                s.edit_current(false,cx,|c|{c.mode=Mode::Agent;c.draft=format!("{prompt}\n{}",c.draft).trim().into();});
                s.chat.input.update(cx,|i,cx|i.focus(w,cx));
            })));
        }
        body
    }

    fn exact_changes(&self,operation:&str,w:&mut Window,cx:&mut Context<Self>) {
        let Some(review)=self.desk.read(cx).chats.items.get(&self.chat.id)
            .and_then(|c|c.turns.iter().flat_map(Turn::reviews).find(|r|r.operation==operation))else{return;};
        let text=review.changes.iter().map(|c|format!("{} · {}\n{}",if c.selected{"Included"}else{"Unselected"},c.label(),c.diff())).collect::<Vec<_>>().join("\n");
        self.read_text("Exact changes".into(),text,w,cx);
    }

    pub fn read_text(&self,name:String,text:String,w:&mut Window,cx:&mut Context<Self>) {
        self.read_material(name,text,None,w,cx)
    }

    pub fn read_material(&self,name:String,text:String,origin:Option<String>,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let mut bounds=vec![0];
        let mut start=0;
        while text.len()-start>16_384{
            let end=text.floor_char_boundary(start+16_384);
            let next=text[..end].rfind('\n').filter(|i|*i>start+12_288).map_or(end,|i|i+1);
            bounds.push(next);
            start=next;
        }
        bounds.push(text.len());
        let pages=bounds.len()-1;
        let page=std::rc::Rc::new(Cell::new(0usize));
        let scroll=ScrollHandle::new();
        let text=std::rc::Rc::new(text);
        w.open_dialog(cx,move |dialog,w,cx| {
            if origin.as_ref().is_some_and(|id|!desk.read(cx).files.data.valid(id)){
                return dialog.title(dialog_heading("Source withdrawn")).child(caption("This attachment is no longer available.",cx))
                    .child(button("close-body","Done").on_click(|_,w,cx|w.close_dialog(cx)));
            }
            let value=text.clone();
            let i=page.get();
            let body=text[bounds[i]..bounds[i+1]].to_owned();
            let go=|n:usize|{
                let (page,scroll)=(page.clone(),scroll.clone());
                move|_:&ClickEvent,w:&mut Window,_:&mut App|{
                    page.set(n);
                    scroll.set_offset(point(px(0.),px(0.)));
                    w.refresh();
                }
            };
            let short=w.viewport_size().width<w.rem_size()*23.;
            let room=w.viewport_size().height-w.rem_size()*(if pages>1&&short{9.5}else{7.5})-px(32.);
            dialog.title(dialog_heading(middle(&name,if short{12}else{42}))).w((w.viewport_size().width-px(22.)).min(px(760.))).p(px(15.))
                .child(div().id("source-content").max_h((w.viewport_size().height*0.57).min(room.max(px(76.)))).overflow_y_scroll().track_scroll(&scroll)
                    .child(div().w_full().text_sm().line_height(rems(1.35)).child(SelectableText::new(("body",i),body))))
                .child(h_flex().gap_2().flex_wrap().justify_end()
                    .when(pages>1,|row|row.child(h_flex().gap_1().flex_wrap().flex_shrink_0()
                        .child(tool("body-start",Glyph::ChevronsLeft,"First page").disabled(i==0).on_click(go(0)))
                        .child(tool("body-prev",Glyph::ChevronLeft,"Previous page").disabled(i==0).on_click(go(i.saturating_sub(1))))
                        .child(caption(format!("{} / {pages}",i+1),cx))
                        .child(tool("body-next",Glyph::ChevronRight,"Next page").disabled(i+1>=pages).on_click(go(i+1)))
                        .child(tool("body-end",Glyph::ChevronsRight,"Last page").disabled(i+1>=pages).on_click(go(pages-1)))))
                    .child(button("copy-body",if pages>1{"Copy all"}else{"Copy"}).when(!short,|v|v.icon(Glyph::Copy)).on_click(move|_,_,cx|copy(value.as_str(),cx)))
                    .child(button("close-body","Done").primary().on_click(|_,w,cx|w.close_dialog(cx))))
        });
    }
}
impl Workspace {
    fn revise_change(&self,turn:&str,ix:usize,w:&mut Window,cx:&mut Context<Self>) {
        let Some(chat)=self.desk.read(cx).chats.items.get(&self.chat.id) else {return;};
        let Some(r)=chat.turns.iter().find(|t|t.id==turn).and_then(|t|t.review.as_ref()) else{return;};
        if let Some(change)=r.changes.get(ix) {
            self.edit_preview(turn.to_owned(),Some(r.operation.clone()),change.clone(),None,w,cx);
        }
    }

    fn compare_proposal(&self,turn:&str,operation:&str,ix:usize,w:&mut Window,cx:&mut Context<Self>){
        let id=self.chat.id.clone();
        let Some(chat)=self.desk.read(cx).chats.items.get(&id)else{return};
        let Some(project)=chat.project.clone()else{return};
        let Some(r)=chat.turns.iter().find(|t|t.id==turn).and_then(|t|t.review.as_ref()).filter(|r|r.operation==operation)else{return};
        let Some(change)=r.changes.get(ix).cloned()else{return};
        let (turn,op)=(turn.to_owned(),operation.to_owned());
        let generation=project.generation.clone();
        cx.spawn_in(w,async move|weak,cx|{
            let preview=smol::unblock(move||project.compare(change)).await;
            let _=weak.update_in(cx,|s,w,cx|{
                if s.chat.id!=id||s.route.area!=crate::Area::Chat||w.has_active_dialog(cx){return;}
                let Some(chat)=s.desk.read(cx).chats.items.get(&id)else{return};
                if !chat.project.as_ref().is_some_and(|p|p.generation==generation){return}
                match preview{
                    Err(e)=>s.notice(e.to_string(),cx),
                    Ok(comparison)=>s.edit_preview(turn,Some(op),comparison.proposal.clone(),Some(comparison),w,cx),
                }
            });
        }).detach();
    }

    fn draft_from_source(&self,turn:&str,ix:usize,w:&mut Window,cx:&mut Context<Self>) {
        let Some(chat)=self.desk.read(cx).chats.items.get(&self.chat.id) else {return;};
        let Some(project)=chat.project.clone().filter(|p|p.attached() && !p.read_only) else {return;};
        let Some(t)=chat.turns.iter().find(|t|t.id==turn) else {return;};
        let Some(source)=t.sources.get(ix).filter(|f|f.from_project.as_ref()==Some(&project.identity)) else{return;};
        let path=source.name.clone();
        let text=source.text.clone();
        let turn=turn.to_owned();
        let id=chat.id.clone();
        let generation=project.generation.clone();
        cx.spawn_in(w,async move|weak,cx|{
            let content=smol::unblock(move||project.read(&path).ok().flatten().filter(|v|v.text==text)
                .map(|old|crate::project::Change {path,destination:None,before:Some(old.clone()),after:Some(old),selected:true})).await;
            let _=weak.update_in(cx,|s,w,cx|{
                if s.chat.id!=id || !s.desk.read(cx).chats.items.get(&id).and_then(|c|c.project.as_ref()).is_some_and(|p|p.generation==generation) {return;}
                if let Some(change)=content {s.edit_preview(turn,None,change,None,w,cx);}
                else {s.notice("The file or its access changed. Read it again before editing.",cx);}
            });
        }).detach();
    }

    fn edit_preview(&self,turn:String,operation:Option<String>,change:crate::project::Change,comparison:Option<crate::project::Comparison>,w:&mut Window,cx:&mut Context<Self>){
        use gpui_kit::component::input::{Editor,EditorState};
        let desk=self.desk.clone();
        let id=self.chat.id.clone();
        let Some(project)=desk.read(cx).chats.items.get(&id).and_then(|c|c.project.as_ref()) else{return;};
        let generation=project.generation.clone();
        let editable=change.destination.is_none()&&change.after.is_some();
        let text=change.after.as_ref().map_or("",|v|v.text.as_str());
        let crlf=text.contains("\r\n");
        let initial=text.replace("\r\n","\n");
        let field=cx.new(|cx|EditorState::new(w,cx).default_value(initial.clone()).line_number(!self.narrow).soft_wrap(true));
        let first=Cell::new(true);
        let reviewed=comparison.is_some();
        let overlap=comparison.as_ref().is_some_and(|c|c.overlap);
        let patch=if reviewed&&!overlap{change.diff()}else{String::new()};
        w.open_dialog(cx,move|dialog,w,cx|{
            let valid=desk.read(cx).chats.items.get(&id).is_some_and(|c|c.mode==Mode::Agent && !c.running() && !c.committing() && !c.deleting
                && c.project.as_ref().is_some_and(|p|p.generation==generation && p.attached() && !p.read_only)
                && c.turns.iter().find(|t|t.id==turn).is_some_and(|t| match (&t.review,&operation) {
                    (Some(r),Some(op))=>r.state==ReviewState::Proposed && r.operation==*op,
                    (None,None)=>true,
                    _=>false,
                }));
            if !valid {return dialog.title(dialog_heading("The review changed")).child(caption("Close this editor and open the latest proposal.",cx));}
            if first.replace(false)&&editable&&!reviewed{field.update(cx,|i,cx|i.focus(w,cx));}
            let value=field.read(cx).value();
            let changed=value.as_ref()!=initial;
            let same=editable&&change.before.as_ref().is_some_and(|v|v.text.replace("\r\n","\n")==value.as_ref());
            let bytes=value.len()+if crlf {value.bytes().filter(|b|*b==b'\n').count()}else{0};
            let within=bytes<=1<<20 && !value.contains('\0');
            let save=desk.clone();
            let (key,target,original,editor)=(id.clone(),turn.clone(),change.clone(),field.clone());
            let size=w.viewport_size();
            let compact=size.width<w.rem_size()*22.;
            let height=(size.height*if reviewed{0.29}else{0.48}).min((size.height-w.rem_size()*10.).max(px(93.)));
            let mut body=v_flex().w_full().min_w_0().gap_2()
                .child(div().id("edit-filename").w_full().truncate().text_sm().font_semibold()
                    .child(middle(&change.path,if compact {14}else{72}))
                    .tooltip({let path=change.path.clone();move|w,cx|gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(w,cx)}));
            if let Some(compare)=&comparison{
                let line=if overlap{"Both edits touch the same text. The editor starts from the current file. Make your change there."}
                    else if !editable{"The file changed. Confirm the new preview before applying this action."}
                    else{"The updated preview keeps the outside edits. Updating this preview will not write to your project."};
                body=body.child(caption(line,cx)).child(section("Changed outside Cloak"))
                    .child(div().w_full().text_sm().child(SelectableText::new("external-changes",if compare.outside.is_empty(){"File permissions changed".to_string()}else{compare.outside.clone()})))
                    .child(section(if overlap{"Earlier proposal"}else{"Updated proposal"}))
                    .child(div().w_full().text_sm().child(SelectableText::new("preview-patch",if overlap{compare.earlier.clone()}else{patch.clone()})));
            }
            if editable{body=body.child(Editor::new(&field).aria_label("Proposed file").h(height));}
            body=body.child(caption(if same&&changed {"Matches current file"}else if !within {"1 MB maximum"}else if compact||reviewed {"Preview only"}else{"Only the preview will change."},cx));
            let expected=operation.clone();
            let scope=generation.clone();
            dialog.title(dialog_heading(if reviewed{"Review again"}else{"Edit preview"})).w((size.width-px(22.)).min(px(780.))).p(px(14.))
                .child(div().id("preview-scroll").max_h((size.height*0.64).min((size.height-w.rem_size()*7.).max(px(88.)))).overflow_y_scroll().child(body))
                .child(h_flex().flex_wrap().justify_end().gap_2()
                    .child(button("preview-cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("preview-update","Update").primary().disabled((!changed && !reviewed)||!within||same)
                        .on_click(move|_,w,cx|{
                            let mut change=original.clone();
                            let text=editor.read(cx).value();
                            if changed&&let Some(after)=change.after.as_mut(){
                                after.text=if crlf {text.replace("\r\n","\n").replace('\n',"\r\n")}else{text.to_string()};
                            }
                            save.update(cx,|d,cx|d.edit_chat(&key,false,cx,|c|{
                                let Some(index)=c.turns.iter().position(|t|t.id==target)else{return};
                                let Some(project)=&c.project else{return};
                                if project.generation!=scope||c.committing()||c.running()||c.mode!=Mode::Agent{return;}
                                c.modified_turn=Some(index);
                                let t=&mut c.turns[index];
                                match (&mut t.review,&expected){
                                    (Some(r),Some(op)) if r.operation==*op&&r.state==ReviewState::Proposed=>{
                                        if let Some(saved)=r.changes.iter().find(|v|v.path==change.path){change.selected=saved.selected;}
                                        r.revise(change);
                                    }
                                    (None,None)=>t.review=Some(Review::new(vec![change],project.identity.clone())),
                                    _=>{}
                                }
                            }));
                            w.close_dialog(cx);
                        })))
        });
    }
}
