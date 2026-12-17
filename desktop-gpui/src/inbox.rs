use crate::{Area,Workspace,chat::{fresh,Source},files::{Collection,Origin,Prior},notebook::Book,ui::*};
use chrono::Utc;
use cloak_core::{PrivateInboxItem as Note,PrivateInboxSource as Kind,PrivateInboxStatus as Tray};
use gpui_kit::component::input::{Textarea,TextareaState};
use std::cell::Cell;
use uuid::Uuid;

const MAX_BODY:usize=64_000;
fn kind(source:Kind)->&'static str{
    match source{Kind::Note=>"Note",Kind::File=>"File",Kind::Clipboard=>"Clipboard",Kind::Pdf=>"PDF",Kind::AudioTranscript=>"Dictation",Kind::ImageOcr=>"Image text"}
}

fn key(item:&Note)->String{
    format!("inbox-{}-{}",item.id,crate::project::hash(format!("{}\n{}",item.title,item.content)))
}

pub fn draft(kind:Kind,title:String,content:String,source_label:Option<String>)->Note{
    let now=Utc::now();
    Note{id:Uuid::new_v4(),source:kind,title,content,source_label,status:Tray::Inbox,promoted_to:vec![],created_at:now,updated_at:now}
}

impl Collection {
    pub fn valid_note(&self,id:&str)->bool{
        let Some(uid)=id.strip_prefix("inbox-").and_then(|v|v.get(..36)).and_then(|v|Uuid::parse_str(v).ok()) else{return false;};
        self.note(uid).is_some_and(|item|key(item)==id)
    }

    fn note(&self,id:Uuid)->Option<&Note>{self.inbox.iter().find(|i|i.id==id)}

    fn in_memory(&self,note:&Note)->bool{
        let all=&self.memory.notes;
        all.match_indices(&note.content).any(|(i,text)|{
            let next=i+text.len();
            (i==0 || all[..i].ends_with("\n\n")) && (next==all.len() || all[next..].starts_with("\n\n"))
        })
    }
    fn promote(&mut self,id:Uuid){
        let Some(item)=self.inbox.iter_mut().find(|i|i.id==id) else{return;};
        let text=item.content.clone();
        if item.promoted_to.is_empty(){item.promoted_to.push("Memory".into());}
        item.status=Tray::Triaged;item.updated_at=Utc::now();
        if !self.memory.empty(){self.remember(Prior::Memory(self.memory.clone()));}
        self.memory.key=fresh();
        if !self.memory.notes.is_empty(){self.memory.notes.push_str("\n\n");}
        self.memory.notes.push_str(&text);
    }
}

impl Workspace {
    pub fn inbox_page(&self,cx:&Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        let data=&d.files.data;
        let page=page_scroll("inbox",&self.scroll,self.narrow,cx);
        let mut body=self.collection_header("Private Inbox",cx);
        if !d.files.state.available(){return page.child(body).into_any_element();}
        if let Some(id)=&self.route.detail{
            let note=Uuid::parse_str(id).ok().and_then(|id|data.note(id));
            body=body.child(h_flex().child(self.link("all-notes","All notes",Area::Local.at("inbox"),cx).ghost().icon(Glyph::ChevronLeft)));
            return page.child(if let Some(note)=note {body.child(self.note_body(note,cx))}else{body.child(caption("This note was removed.",cx))}).into_any_element();
        }
        body=body.child(h_flex().gap_2().flex_wrap()
            .child(button("new-note","New note").primary().icon(Glyph::Plus).on_click(cx.listener(|s,_,w,cx|{
                s.note_editor(draft(Kind::Note,String::new(),String::new(),None),false,w,cx);
            })))
            .child(button("import-note","Import…").on_click(cx.listener(|s,_,w,cx|s.import_note(w,cx))))
            .child(button("paste-note","Paste").on_click(cx.listener(|s,_,w,cx|{
                let Some(text)=cx.read_from_clipboard().and_then(|v|v.text()).filter(|t|!t.trim().is_empty()) else{s.notice("Copy some text first.",cx);return;};
                s.note_editor(draft(Kind::Clipboard,String::new(),text,None),false,w,cx);
            }))));
        if data.inbox.is_empty(){
            body=body.child(panel(cx).p_4().gap_2().child(icon(Glyph::Inbox).size(px(25.)))
                .child(section("Collect notes, then decide what to keep"))
                .child(div().text_sm().child("Review a document, send a note to a local draft or add it to personal memory. Items stay encrypted on this device."))
                .child(caption("Images, text, PDF, Word, RTF and OpenDocument · Up to 8 MB per file",cx)));
        }else{
            body=body.child(h_flex().gap_1().flex_wrap().children([(Tray::Inbox,"Inbox"),(Tray::Triaged,"Reviewed"),(Tray::Archived,"Archived")].into_iter().enumerate().map(|(i,(tray,label))|{
                let n=data.inbox.iter().filter(|item|item.status==tray).count();
                button(("tray",i),format!("{label} · {}",number(n))).ghost().selected(tray==self.tray)
                    .on_click(cx.listener(move|s,_,_,cx|{s.tray=tray;s.inbox.reset();cx.notify();}))
            })));
            let query=self.inbox.query(cx);
            let matches=data.inbox.iter().filter(|n|n.status==self.tray && (query.is_empty()||n.title.to_lowercase().contains(&query)||n.content.to_lowercase().contains(&query))).collect::<Vec<_>>();
            let (tools,items)=self.inbox.page(&matches,self.narrow,cx);
            body=body.child(tools);
            if !items.is_empty(){
                let mut list=panel(cx);
                for (ix,item) in items.iter().enumerate(){
                    if ix!=0{list=list.child(divider(cx));}
                    let summary=format!("{} · {} · {}",kind(item.source),item.created_at.with_timezone(&chrono::Local).format("%b %-d"),brief(&item.content,94));
                    list=list.child(row(brief(&item.title,88),summary,
                        self.link(("open-note",ix),"Open",Area::Local.at("inbox").detail(item.id.to_string()),cx).accessibility_label(format!("Open {}",item.title)),self.narrow,cx));
                }
                body=body.child(list);
            }
        }
        page.child(body).into_any_element()
    }

    pub fn note_from_document(&self,doc:crate::chat::Source,w:&mut Window,cx:&mut Context<Self>){
        let source=if doc.name.to_lowercase().ends_with(".pdf"){Kind::Pdf}else if crate::media::image(std::path::Path::new(&doc.name)){Kind::ImageOcr}else{Kind::File};
        self.note_editor(draft(source,doc.name.clone(),doc.text,Some(doc.name)),false,w,cx);
    }

    pub fn import_note(&self,w:&mut Window,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Review document".into())});
        cx.spawn_in(w,async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else{return;};
            let Some(path)=paths.pop() else{return;};
            let result=smol::unblock(move||crate::chat_view::read_source(&path)).await;
            let _=weak.update_in(cx,|s,w,cx|match result{
                Ok(doc) if s.route==Area::Local.at("inbox") && !w.has_active_dialog(cx)=>{
                    s.note_from_document(doc,w,cx);
                }
                Ok(_)=>s.notice("Import cancelled when the active page changed.",cx),
                Err(_)=>s.notice("Choose a file up to 8 MB with selectable text.",cx)
            });
        }).detach();
    }
fn note_body(&self,n:&Note,cx:&Context<Self>)->Div{
        let id=n.id;
        let version=n.updated_at;
        let added=self.desk.read(cx).files.data.in_memory(n);
        let archived=n.status==Tray::Archived;
        let mut actions=h_flex().flex_wrap().gap_2()
            .child(button("edit-note","Edit").icon(Glyph::Pencil).on_click(cx.listener(move|s,_,w,cx|{
                if let Some(n)=s.desk.read(cx).files.data.note(id).cloned(){s.note_editor(n,true,w,cx);}
            })))
            .child(button("note-chat","Ask in Chat").primary().on_click(cx.listener(move|s,_,w,cx|{
                let Some(item)=s.desk.read(cx).files.data.note(id) else{return;};
                let source=Source{from_project:None,origin:Some(Origin{id:key(item),location:None}),name:item.title.clone(),text:item.content.clone()};
                s.local_draft(String::new(),vec![source],w,cx);
            })))
            .child(button("note-review",if n.status==Tray::Inbox{"Mark reviewed"}else{"Move to inbox"}).on_click(cx.listener(move|s,_,_,cx|{
                s.set_tray(id,version,cx,|state|if state==Tray::Inbox{Tray::Triaged}else{Tray::Inbox});
            })))
            .when(!archived,|r|r.child(button("archive-note","Archive").on_click(cx.listener(move|s,_,_,cx|s.set_tray(id,version,cx,|_|Tray::Archived)))))
            .child(tool("delete-note",Glyph::Trash,"Delete note").on_click(cx.listener(move|s,_,w,cx|s.delete_note(id,w,cx))));
        if self.narrow{actions=actions.gap_1();}
        let label=n.source_label.as_deref().filter(|label|*label!=n.title).map(|t|format!(" · {t}")).unwrap_or_default();
        let info=format!("{}{label} · {} · {}",kind(n.source),n.updated_at.with_timezone(&chrono::Local).format("%b %-d, %Y · %H:%M"),
            match n.status{Tray::Inbox=>"Inbox",Tray::Triaged=>"Reviewed",Tray::Archived=>"Archived"});
        let mut item=v_flex().w_full().min_w_0().gap_3()
            .child(section(n.title.clone())).child(caption(info,cx)).child(actions);
        let tools=h_flex().flex_wrap().gap_2()
            .when_else(added,|v|v.child(self.link("memory-added","View memory",Area::Local.at("projects"),cx)),|v|v.child(
                button("promote-note","Add to memory").on_click(cx.listener(move|s,_,_,cx|{
                    let data=&s.desk.read(cx).files.data;
                    if data.note(id).is_some_and(|n|n.updated_at==version && !data.in_memory(n)){
                        s.desk.update(cx,|d,cx|d.change_files(cx,|data|data.promote(id)));
                        s.tray=Tray::Triaged;cx.notify();
                    }
                }))))
            .child(button("as-notebook","Copy to notebook").disabled(!self.desk.read(cx).studio.available()).on_click(cx.listener(move|s,_,w,cx|{
                use cloak_core::notebooks::{NotebookCell,NotebookCellType};
                if let Some(n)=s.desk.read(cx).files.data.note(id){
                    let book=Book::new(n.title.clone(),vec![NotebookCell::new("note","note",NotebookCellType::Markdown,n.content.clone())]);
                    s.add_notebook(book,w,cx);
                }
            })))
            .child(button("export-note","Save as…").on_click(cx.listener(move|s,_,_,cx|{
                if let Some(n)=s.desk.read(cx).files.data.note(id){
                    s.save_export(&cloak_core::safe_library_slug(&n.title),n.content.as_bytes().to_vec(),cx);
                }
            })));
        item=item.child(panel(cx).p_4().gap_2().child(tools).child(caption(if added{"This text is in memory. Saved copies are independent."}
            else{"Copying to memory or a notebook makes a separate, editable copy."},cx)).child(divider(cx))
            .child(self.text_sections(&n.id.to_string(),&n.content,cx)));
        item
    }

    fn set_tray(&mut self,id:Uuid,version:chrono::DateTime<Utc>,cx:&mut Context<Self>,change:impl FnOnce(Tray)->Tray){
        let mut next=self.tray;
        self.desk.update(cx,|d,cx|d.change_files(cx,|data|{
            if let Some(item)=data.inbox.iter_mut().find(|i|i.id==id && i.updated_at==version){
                next=change(item.status);item.status=next;item.updated_at=Utc::now();
            }
        }));
        self.tray=next;self.inbox.reset();cx.notify();
    }
pub fn note_editor(&self,item:Note,editing:bool,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let title=cx.new(|cx|InputState::new(w,cx).placeholder("Title, or use first line").default_value(item.title.clone()));
        let content=cx.new(|cx|TextareaState::new(w,cx).auto_grow(6,14).placeholder("Write or paste a note").default_value(item.content.clone()));
        let first=Cell::new(true);let max_lines=Cell::new(14);
        let weak=cx.weak_entity();
        w.open_dialog(cx,move |dialog,w,cx|{
            if first.replace(false){content.update(cx,|f,cx|f.focus(w,cx));}
            let rows=((w.viewport_size().height.as_f32()*0.56)/(w.rem_size().as_f32()*1.45)-3.).floor().clamp(2.,14.) as usize;
            if max_lines.replace(rows)!=rows{content.update(cx,|f,cx|f.set_auto_grow(rows.min(6),rows,cx));}
            let stale=editing&&desk.read(cx).files.data.note(item.id).is_none_or(|n|n.updated_at!=item.updated_at);
            let text=content.read(cx).value();
            let len=text.chars().count();
            let long=len>MAX_BODY||title.read(cx).value().trim().chars().count()>200;
            let mut form=v_flex().w_full().min_w_0().gap_2().child(Input::new(&title).aria_label("Note title"))
                .child(Textarea::new(&content).aria_label("Note content"))
                .child(caption(format!("{} · {}",kind(item.source),count(len,"character","characters")),cx));
            let unavailable=!desk.read(cx).files.state.available();
            if unavailable{form=form.child(caption("Private Inbox is unavailable. Keep your draft until it opens.",cx));}
            if long{form=form.child(caption("Use up to 200 characters for the title and 64,000 for the note.",cx).text_color(cx.theme().danger));}
            if stale{form=form.child(caption("This note changed elsewhere. Copy your edits before reopening it.",cx));}
            if editing {form=form.child(caption("Saving changes removes the older version from future replies. Separate copies stay unchanged.",cx));}
            let (source,title,content,weak)=(item.clone(),title.clone(),content.clone(),weak.clone());
            dialog.title(dialog_heading(compact_label(w,if editing{"Edit note"}else{"New note"},"Note"))).w((w.viewport_size().width-px(22.)).min(px(660.))).p(px(14.))
                .child(sheet("note-draft",w).child(form))
                .child(h_flex().gap_2().flex_wrap().justify_end().child(button("dismiss-note","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("save-note","Save").primary().disabled(unavailable||stale||long||text.trim().is_empty()).on_click(move|_,w,cx|{
                        let mut n=source.clone();
                        let body=content.read(cx).value().trim().to_string();
                        let mut name=title.read(cx).value().trim().to_string();
                        if name.is_empty() || (name==n.title && name==brief(n.content.lines().next().unwrap_or_default(),72)){name=brief(body.lines().next().unwrap_or_default(),72);}
                        if n.content!=body{n.promoted_to.clear();}
                        n.title=name;n.content=body;n.updated_at=Utc::now();
                        let id=n.id;
                        let _=weak.update(cx,|s,cx|{
                            if editing&&s.desk.read(cx).files.data.note(id).is_none_or(|n|n.updated_at!=source.updated_at){return;}
                            s.tray=n.status;
                            if s.bar_open(){s.desk.update(cx,|d,_|d.quick.current=None);}
                            s.desk.update(cx,|d,cx|d.change_files(cx,|data|{
                                data.inbox.retain(|i|i.id!=id);
                                data.inbox.insert(0,n);
                            }));
                            w.close_dialog(cx);
                            s.inbox.field.update(cx,|f,cx|f.set_value("",w,cx));s.inbox.reset();
                            s.go(Area::Local.at("inbox").detail(id.to_string()),w,cx);
                        });
                    })))
        });
    }

    fn delete_note(&self,id:Uuid,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let weak=cx.weak_entity();
        let Some(old)=desk.read(cx).files.data.note(id).cloned() else{return;};
        w.open_dialog(cx,move|dialog,w,cx|{
            let stale=desk.read(cx).files.data.note(id).is_none_or(|n|n.updated_at!=old.updated_at);
            let (weak,version)=(weak.clone(),old.updated_at);
            dialog.title(dialog_heading(compact_label(w,"Delete note?","Delete?"))).w((w.viewport_size().width-px(22.)).min(px(460.))).p(px(14.))
                .child(sheet("delete-note-summary",w).child(v_flex().gap_2().child(section(old.title.clone()))
                    .child(caption(if stale{"This note changed. Reopen it to continue."}else{"Earlier answers and copies saved to memory or notebooks will remain."},cx))))
                .child(h_flex().gap_2().flex_wrap().child(button("keep-note","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("remove-note","Delete").danger().disabled(stale).on_click(move |_,w,cx|{
                        let _=weak.update(cx,|s,cx|{
                            s.desk.update(cx,|d,cx|d.change_files(cx,|data|data.inbox.retain(|i|i.id!=id||i.updated_at!=version)));
                            w.close_dialog(cx);s.go(Area::Local.at("inbox"),w,cx);
                        });
                    })))
        });
    }
}
