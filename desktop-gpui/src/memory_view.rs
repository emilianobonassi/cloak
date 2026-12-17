use crate::{Area,Workspace,files::*,chat::{Source,fresh},ui::*};
use chrono::Utc;
use cloak_core::{projects::{ProjectProfile,ProjectRoutePreference,PROJECT_NAME_LIMIT,PROJECT_LOCAL_NOTES_LIMIT},task_grant::{EscalationPolicy,RetentionRequirement}};
use gpui_kit::component::{input::{Textarea,TextareaState},checkbox::Checkbox};
use std::{cell::{Cell,RefCell},rc::Rc};
use uuid::Uuid;

fn blank_project()->ProjectProfile{
    let now=Utc::now();
    ProjectProfile{id:Uuid::new_v4(),name:String::new(),approved_folders:vec![],private_terms:String::new(),local_notes:String::new(),
        route:ProjectRoutePreference::Local,door_model_override:String::new(),escalation_policy:EscalationPolicy::AskBeforeCloud,
        allowed_providers:vec![],allowed_hosts:vec![],retention_requirement:RetentionRequirement::Any,max_task_cost_micro_usd:None,
        pinned_model_ids:Default::default(),created_at:now,updated_at:now}
}

impl Workspace {
    pub fn projects_page(&self,cx:&Context<Self>)->AnyElement {
        let files=&self.desk.read(cx).files;
        let data=&files.data;
        let mut body=self.collection_header("Memory & Projects",cx);
        if files.state.available(){
            let m=&data.memory;
            let mut memory=panel(cx).child(row("Personal memory","Encrypted on this device. Use in Chat attaches a copy only to a new local draft.",
                button("edit-memory",if m.empty(){"Add memory"}else{"Edit"}).on_click(cx.listener(|s,_,w,cx|s.edit_memory(None,w,cx))),self.narrow,cx));
            if !m.empty() {
                for (ix,(name,text,label)) in [("USER.md",&m.about,"About you"),("MEMORY.md",&m.notes,"Notes")].into_iter().enumerate(){
                    if text.is_empty(){continue;}
                    let key=m.key.clone();
                    memory=memory.child(divider(cx)).child(row(label,brief(text,164),
                        tool(("export-memory",ix),Glyph::Download,format!("Save unencrypted {name}…")).on_click(cx.listener(move |s,_,_,cx|{
                            let m=&s.desk.read(cx).files.data.memory;
                            if m.key==key {
                                let text=if ix==0{&m.about}else{&m.notes};
                                s.save_export(name,text.as_bytes().to_vec(),cx);
                            }
                        })),self.narrow,cx));
                }
                memory=memory.child(h_flex().px_4().pb_3().child(button("memory-draft","Use in Chat").on_click(cx.listener(|s,_,w,cx|{
                    let sources=s.desk.read(cx).files.data.memory.sources();
                    s.local_draft(String::new(),sources,w,cx);
                }))));
            }
            body=body.child(memory)
                .child(h_flex().flex_wrap().gap_2().justify_between().child(section("Projects"))
                    .child(button("create-project","New project").primary().icon(Glyph::Plus).on_click(cx.listener(|s,_,w,cx|s.edit_project(None,false,w,cx)))));
            if data.projects.is_empty(){
                body=body.child(panel(cx).p_4().gap_2().child(section("Keep work for each client separate"))
                    .child(caption("Choose the folders to search together. Project notes travel with the passages you select. Agent access stays separate.",cx))
                    .child(h_flex().child(self.link("setup-files","Choose folders",Area::Local.at("files"),cx))));
            }
            let filter=self.file_view.project_filter.read(cx).value().trim().to_lowercase();
            let projects=data.projects.iter().filter(|p|filter.is_empty()||p.name.to_lowercase().contains(&filter)||p.local_notes.to_lowercase().contains(&filter)).collect::<Vec<_>>();
            const PER_PAGE:usize=12;
            let pages=projects.len().div_ceil(PER_PAGE);
            let page=self.file_view.project_page.min(pages.saturating_sub(1));
            if data.projects.len()>5 || !filter.is_empty(){
                body=body.child(search("project-filter",&self.file_view.project_filter,"Find project"));
                if pages==0{body=body.child(caption("No matching projects.",cx));}
                if pages>1{
                    body=body.child(h_flex().gap_2().flex_wrap().child(caption(format!("{} · {} of {pages}",count(projects.len(),"project","projects"),page+1),cx))
                        .child(tool("earlier-projects",Glyph::ChevronLeft,"Previous page").disabled(page==0).on_click(cx.listener(move|s,_,_,cx|{s.file_view.project_page=page.saturating_sub(1);cx.notify();})))
                        .child(tool("later-projects",Glyph::ChevronRight,"Next page").disabled(page+1>=pages).on_click(cx.listener(move|s,_,_,cx|{s.file_view.project_page=page+1;cx.notify();}))));
                }
            }
            for (ix,p) in projects.into_iter().skip(page*PER_PAGE).take(PER_PAGE).enumerate(){
                let id=p.id;
                let notes=if p.local_notes.is_empty(){String::new()}else{brief(&p.local_notes,175)};
                let mut item=panel(cx).p_4().gap_2()
                    .child(h_flex().min_w_0().gap_2().flex_wrap()
                        .child(div().min_w_0().when_else(self.narrow,|v|v.w_full(),|v|v.flex_1()).child(section(p.name.clone())))
                        .child(tool(("edit-project",ix),Glyph::Pencil,format!("Edit {}",p.name)).on_click(cx.listener(move|s,_,w,cx|{
                            if let Some(p)=s.desk.read(cx).files.data.projects.iter().find(|p|p.id==id).cloned(){s.edit_project(Some(p),false,w,cx);}
                        })))
                        .child(tool(("remove-project",ix),Glyph::Trash,format!("Remove {}",p.name)).on_click(cx.listener(move|s,_,w,cx|{
                            s.remove_saved_project(id,w,cx);
                        }))))
                    .child(caption(format!("{} · {} · Local only",count(p.approved_folders.len(),"folder","folders"),
                        count(p.private_terms.split([',','\n']).filter(|t|!t.trim().is_empty()).count(),"private word","private words")),cx));
                if !notes.is_empty(){item=item.child(div().text_sm().child(notes));}
                body=body.child(item.child(h_flex().flex_wrap().gap_2()
                    .child(button(("project-search",ix),"Search").icon(Glyph::Search).on_click(cx.listener(move|s,_,w,cx|{
                        s.file_view.project=Some(id.to_string());s.file_view.scope=None;s.file_view.target=None;s.file_view.selected.clear();
                        s.file_view.field.update(cx,|f,cx|f.set_value("",w,cx));
                        s.query_files(0,cx);s.go(Area::Local.at("files"),w,cx);s.find(w,cx);
                    })))
                    .child(button(("project-chat",ix),"New chat").on_click(cx.listener(move |s,_,w,cx|{
                        let Some(p)=s.desk.read(cx).files.data.projects.iter().find(|p|p.id==id) else{return;};
                        let sources=p.local_context_block().map(|text|Source{name:format!("{} · Notes",p.name),
                            text,origin:Some(Origin{id:note_key(p),location:None}),from_project:None}).into_iter().collect();
                        s.local_draft(String::new(),sources,w,cx);s.edit_current(false,cx,|c|c.scope=Some(id.to_string()));
                    })))));
            }
            if !data.history.is_empty(){
                body=body.child(panel(cx).child(row("Earlier versions","Review or restore previous text. Restoring a version won’t grant access to a folder.",
                    button("memory-history","History").on_click(cx.listener(|s,_,w,cx|s.knowledge_history(w,cx))),self.narrow,cx)));
            }
        }
        page_scroll("projects",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }
fn edit_memory(&self,prior:Option<Memory>,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let current=desk.read(cx).files.data.memory.clone();
        let key=current.key.clone();
        let memory=prior.as_ref().unwrap_or(&current);
        let about=cx.new(|cx|TextareaState::new(w,cx).auto_grow(2,6).placeholder("What should Cloak know about you?").default_value(memory.about.clone()));
        let notes=cx.new(|cx|TextareaState::new(w,cx).auto_grow(4,10).placeholder("Details you want to reuse").default_value(memory.notes.clone()));
        let first=Cell::new(true);
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){about.update(cx,|f,cx|f.focus(w,cx));}
            let stale=desk.read(cx).files.data.memory.key!=key;
            let memory=Memory{key:String::new(),about:about.read(cx).value().trim().to_owned(),notes:notes.read(cx).value().trim().to_owned()};
            let clear=memory.empty();
            let unchanged={let old=&desk.read(cx).files.data.memory;old.about==memory.about&&old.notes==memory.notes};
            let mut content=v_flex().gap_2().w_full().min_w_0()
                .child(section("About you")).child(Textarea::new(&about).aria_label("About you"))
                .child(section("Notes")).child(Textarea::new(&notes).aria_label("Notes"))
                .child(caption("Editing removes earlier versions from future replies. Up to 50 versions stay in local history until cleared.",cx));
            if prior.is_some(){content=content.child(caption("You’re reviewing an earlier version. Save to replace the current text.",cx));}
            if stale {content=content.child(caption("Memory changed in another window. Reopen this editor.",cx));}
            let (desk,key)=(desk.clone(),key.clone());
            dialog.title(dialog_heading(compact_label(w,"Personal memory","Memory"))).w((w.viewport_size().width-px(22.)).min(px(590.))).p(px(14.))
                .child(sheet("memory-scroll",w).child(content))
                .child(h_flex().gap_2().flex_wrap().justify_end()
                    .child(button("cancel-memory","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("commit-memory",if clear&&!unchanged{"Clear"}else{"Save"}).primary().disabled(stale||unchanged).on_click(move |_,w,cx|{
                        if desk.read(cx).files.data.memory.key!=key{return;}
                        desk.update(cx,|d,cx|d.change_files(cx,|data|{
                            if !data.memory.empty(){data.remember(Prior::Memory(data.memory.clone()));}
                            data.memory=Memory{key:fresh(),..memory.clone()};
                        }));
                        w.close_dialog(cx);
                    })))
        });
    }

    fn edit_project(&self,original:Option<ProjectProfile>,restore:bool,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let draft=original.clone().unwrap_or_else(blank_project);
        let old=desk.read(cx).files.data.projects.iter().find(|p|p.id==draft.id).cloned();
        let name=cx.new(|cx|InputState::new(w,cx).placeholder("Project name").default_value(draft.name.clone()));
        let notes=cx.new(|cx|TextareaState::new(w,cx).auto_grow(2,5).placeholder("Context to include in local drafts").default_value(draft.local_notes.clone()));
        let private=cx.new(|cx|InputState::new(w,cx).placeholder("Names or terms, separated by commas").default_value(draft.private_terms.clone()));
        let groups=Rc::new(RefCell::new(old.as_ref().map(|p|p.approved_folders.clone()).unwrap_or_default()));
        let first=Cell::new(true);
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){name.update(cx,|f,cx|f.focus(w,cx));}
            let data=&desk.read(cx).files.data;
            let stale=data.projects.iter().find(|p|p.id==draft.id)!=old.as_ref();
            let mut project=draft.clone();
            project.name=name.read(cx).value().trim().into();
            project.local_notes=notes.read(cx).value().trim().into();
            project.private_terms=private.read(cx).value().trim().into();
            project.approved_folders=groups.borrow().iter().filter(|key|data.folder(key).is_some()).cloned().collect();
            let len=project.local_notes.chars().count();
            let long_name=project.name.chars().count()>PROJECT_NAME_LIMIT;
            let long=len>PROJECT_LOCAL_NOTES_LIMIT;
            let bad=stale||long_name||long||project.name.is_empty();
            let mut form=v_flex().w_full().min_w_0().gap_2()
                .child(Input::new(&name).aria_label("Project name"))
                .when(long_name,|v|v.child(caption(format!("Use up to {PROJECT_NAME_LIMIT} characters."),cx).text_color(cx.theme().danger)))
                .child(section("Search these folders"))
                .when(data.folders.is_empty(),|v|v.child(caption("Add a folder under Files & Search, then edit this project.",cx)));
            for (ix,p) in data.folders.iter().enumerate(){
                let groups=groups.clone();
                let key=p.generation.clone();
                let checked=groups.borrow().contains(&key);
                form=form.child(h_flex().items_start().w_full().min_w_0().gap_2()
                    .child(Checkbox::new(("choose-folder",ix)).checked(checked).accessibility_label(p.name.clone())
                        .on_click(move|selected,w,_|{
                            let mut ids=groups.borrow_mut();ids.retain(|id|*id!=key);if *selected{ids.push(key.clone());}w.refresh();
                        }))
                    .child(v_flex().min_w_0().flex_1().child(div().text_sm().child(p.name.clone())).child(caption(p.path.display().to_string(),cx))));
            }
            form=form.child(section("Local notes")).child(Textarea::new(&notes).aria_label("Local notes"))
                .child(caption(format!("{len} of {PROJECT_LOCAL_NOTES_LIMIT} characters"),cx).when(long,|v|v.text_color(cx.theme().danger)))
                .child(section("Private words")).child(Input::new(&private).aria_label("Private words"))
                .child(caption("Stored locally. Private words stay out of the project prompt.",cx));
            if restore{form=form.child(caption("Only the text will be restored. Review the current folder selection.",cx));}
            if stale{form=form.child(caption("This project changed in another window. Reopen it to edit.",cx));}
            let (desk,old,weak)=(desk.clone(),old.clone(),weak.clone());
            let title=if old.is_some(){"Edit project"}else{"New project"};
            dialog.title(dialog_heading(compact_label(w,title,"Project"))).w((w.viewport_size().width-px(22.)).min(px(580.))).p(px(14.))
                .child(sheet("project-editor",w).child(form))
                .child(h_flex().gap_2().flex_wrap().justify_end().child(button("cancel-project","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("save-project",if old.is_some(){"Save"}else{"Create"}).primary().disabled(bad).on_click(move |_,w,cx|{
                        if desk.read(cx).files.data.projects.iter().find(|p|p.id==project.id)!=old.as_ref(){return;}
                        desk.update(cx,|d,cx|d.change_files(cx,|data|{
                            if let Some(old)=old.clone(){data.remember(Prior::Project(old));}
                            let mut value=project.clone().normalized();
                            value.approved_folders.retain(|id|data.folder(id).is_some());
                            value.updated_at=Utc::now();
                            data.projects.retain(|p|p.id!=value.id);
                            data.projects.insert(0,value);
                        }));
                        let _=weak.update(cx,|s,cx|{
                            s.file_view.project_filter.update(cx,|f,cx|f.set_value("",w,cx));
                            s.file_view.project_page=0;s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
                        });
                        w.close_dialog(cx);
                    })))
        });
    }
fn remove_saved_project(&self,id:Uuid,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let Some(project)=desk.read(cx).files.data.projects.iter().find(|p|p.id==id).cloned() else{return;};
        w.open_dialog(cx,move |dialog,w,cx|{
            let (item,desk)=(project.clone(),desk.clone());
            let stale=desk.read(cx).files.data.projects.iter().find(|p|p.id==id)!=Some(&item);
            dialog.title(dialog_heading(compact_label(w,"Remove project?","Remove?"))).w((w.viewport_size().width-px(22.)).min(px(460.))).p(px(14.))
                .child(sheet("confirm-project",w).child(v_flex().gap_2().child(section(project.name.clone()))
                    .child(caption(if stale{"This project changed. Reopen it to continue."}else{"Files, folder permissions and past chats stay in place. You can restore the notes from History."},cx))))
                .child(h_flex().gap_2().flex_wrap().child(button("cancel-removal","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("remove-project","Remove").danger().disabled(stale).on_click(move |_,w,cx|{
                        if !desk.read(cx).files.data.projects.contains(&item){return;}
                        desk.update(cx,|d,cx|d.change_files(cx,|data|{
                            data.remember(Prior::Project(item.clone()));
                            data.projects.retain(|p|p.id!=id);
                        }));
                        w.close_dialog(cx);
                    })))
        });
    }

    fn knowledge_history(&self,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let weak=cx.weak_entity();
        let clearing=Rc::new(Cell::new(false));
        w.open_dialog(cx,move|dialog,w,cx|{
            let mut entries=v_flex().gap_2().w_full();
            let history=&desk.read(cx).files.data.history;
            let compact=w.viewport_size().width<w.rem_size()*30.;
            for (i,(time,prior)) in history.iter().enumerate(){
                if i!=0{entries=entries.child(divider(cx));}
                let label=match prior{Prior::Memory(_)=>"Personal memory".into(),Prior::Project(p)=>p.name.clone()};
                let prior=prior.clone();
                let weak=weak.clone();
                entries=entries.child(row(label,time.with_timezone(&chrono::Local).format("%b %-d, %Y · %H:%M").to_string(),
                    button(("restore-version",i),"Review").on_click(move |_,w,cx|{
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|match prior.clone(){
                            Prior::Memory(m)=>s.edit_memory(Some(m),w,cx),
                            Prior::Project(p)=>s.edit_project(Some(p),true,w,cx)
                        });
                    }),compact,cx));
            }
            let (desk,clearing)=(desk.clone(),clearing.clone());
            let ready=clearing.get();
            dialog.title(dialog_heading("History")).w((w.viewport_size().width-px(22.)).min(px(560.))).p(px(14.))
                .child(sheet("timeline",w).child(entries))
                .child(h_flex().gap_2().flex_wrap()
                    .child(button("clear-history",if ready{"Erase all versions"}else{"Clear…"}).when(ready,|b|b.danger()).on_click(move |_,w,cx|{
                        if !clearing.replace(true){w.refresh();return;}
                        desk.update(cx,|d,cx|d.change_files(cx,|data|data.history.clear()));
                        w.close_dialog(cx);
                    }))
                    .child(button("done-history","Done").on_click(|_,w,cx|w.close_dialog(cx))))
        });
    }

    pub fn save_export(&self,name:&str,bytes:Vec<u8>,cx:&mut Context<Self>){
        let Some(dirs)=directories::UserDirs::new() else{return;};
        let picker=cx.prompt_for_new_path(dirs.document_dir().unwrap_or(dirs.home_dir()),Some(name));
        cx.spawn(async move|weak,cx|{
            let Ok(Ok(Some(path)))=picker.await else{return;};
            let result=smol::unblock(move||crate::library::save_copy(&path,&bytes)).await;
            let _=weak.update(cx,|s,cx|s.notice(if result.is_ok(){"Copy saved."}else{"Couldn’t save. Choose a new filename in a writable folder."},cx));
        }).detach();
    }
}
