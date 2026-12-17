use crate::{Area,Desk,Workspace,Host,backup::{self,Selection,Set,CopyInfo,Contents},files::Index,ui::*};
use gpui_kit::component::checkbox::Checkbox;
use std::{cell::Cell,path::PathBuf};
use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroizing;

#[derive(Default)]
pub struct Backup{
    request:Selection,
    busy:Option<&'static str>,
    note:String,
    review:Option<Contents>,
    last:Option<PathBuf>,
}
impl Backup{
    fn begin(&mut self,label:&'static str){self.busy=Some(label);self.note.clear();self.last=None;self.review=None;}
    fn finish(&mut self,message:impl Into<String>){self.busy=None;self.note=message.into();}
}

impl Workspace{
    pub fn sync_backup(&mut self,cx:&Context<Self>){
        if let Some(id)=&self.backup.request.folder&&self.desk.read(cx).files.data.folder(id).is_none(){
            self.backup.request.folder=None;
            if self.backup.busy.is_none(){self.backup.finish("The selected folder is no longer connected.");}
        }
    }
    pub fn backup_page(&self,cx:&Context<Self>)->AnyElement{
        let page=page_scroll("backup",&self.scroll,self.narrow,cx);
        let d=self.desk.read(cx);
        let b=&self.backup;
        let busy=b.busy.is_some();
        let mut body=stack().child(title("Backup & Restore"));
        if let Some(parent)=&d.copies.parent{
            let info=parent.read(cx).copies.list.iter().find(|c|c.path(&parent.read(cx).host.root)==d.host.root);
            let copy=info.map(CopyInfo::title).unwrap_or_else(||"Separate workspace".into());
            let mut card=panel(cx).p_4().gap_2().child(section("Restored workspace")).child(caption(copy,cx))
                .child(div().text_sm().child("Changes here stay in this copy. Review folder access before using local files."));
            if let Some(name)=info.and_then(|i|i.folder.as_ref())&&name.starts_with("Cloak Library ")&&name.chars().all(|c|c.is_ascii_alphanumeric()||c==' '){
                let path=d.host.root.join(name);
                card=card.child(h_flex().child(button("copy-files","Show restored files").on_click(move|_,_,cx|cx.reveal_path(&path))));
            }
            body=body.child(card.child(h_flex().child(button("main-desk","Original workspace").on_click(cx.listener(|s,_,_,cx|s.open_copy(None,cx))))));
        }
        if let Some(task)=b.busy{
            body=body.child(panel(cx).p_4().child(section(task)));
        }else if !b.note.is_empty(){
            body=body.child(panel(cx).p_4().gap_2().child(div().text_sm().child(b.note.clone()))
                .when_some(b.last.clone(),|card,path|card.child(h_flex().child(button("reveal-backup","Show in folder").on_click(move|_,_,cx|cx.reveal_path(&path))))));
        }
        if let Some(data)=&b.review{
            let date=data.date.map(|t|format!(" · {}",t.with_timezone(&chrono::Local).format("%b %-d, %Y %H:%M"))).unwrap_or_default();
            let mut review=panel(cx).p_4().gap_3().child(section(format!("Review archive · v{}{date}",data.format)))
                .child(div().text_sm().child(data.summary()))
                .child(caption("This creates a separate workspace in Local only. The original stays open. No connections, pending actions, folder permissions or approvals carry over.",cx));
            if data.source.is_some(){review=review.child(section("The included source files will be unpacked into a new local folder."));}
            if data.skipped>0{review=review.child(caption(format!("{} unrecognized recipes will be skipped.",data.skipped),cx));}
            body=body.child(review.child(h_flex().gap_2().flex_wrap()
                .child(button("archive-cancel","Cancel").on_click(cx.listener(|s,_,_,cx|{s.backup.review=None;cx.notify();})))
                .child(button("archive-restore","Restore copy").primary().on_click(cx.listener(|s,_,_,cx|s.restore_copy(cx))))));
            return page.child(body).into_any_element();
        }
        body=body.child(panel(cx).child(row("Open a backup","Review .cloaklibrary files before restoring.",
            button("archive-open","Open…").disabled(busy).on_click(cx.listener(|s,_,w,cx|s.open_backup(w,cx))),self.narrow,cx)));
        if !d.copies.list.is_empty(){
            let mut copies=panel(cx).p_3().gap_1().child(section("Restored workspaces"));
            let query=self.copies.query(cx);
            let rows=d.copies.list.iter().filter(|v|query.is_empty()||v.title().to_lowercase().contains(&query)).collect::<Vec<_>>();
            let (filter,rows)=self.copies.page(&rows,self.narrow,cx);
            if d.copies.list.len()>8||!query.is_empty(){copies=copies.child(filter);}
            for (i,&info) in rows.iter().enumerate(){
                let copy=info.clone();
                let open=cx.listener(move|s,_,_,cx|s.open_copy(Some(copy.clone()),cx));
                copies=if self.narrow{
                    copies.child(row(info.title(),"",button(("copy",i),"Open").on_click(open),true,cx))
                }else{
                    copies.child(action_row(("copy",i),Glyph::Archive,info.title(),"Open in a separate window",cx).on_click(open))
                };
            }
            body=body.child(copies);
        }
        let mut items=panel(cx).p_4().gap_3().child(section("Create an encrypted backup"))
            .child(caption("Select what to include. Temporary chats, credentials, model files and access rules stay on this device.",cx));
        let mut n=0;
        for (i,(kind,total)) in Set::ALL.into_iter().zip(d.backup_counts()).enumerate(){
            let checked=b.request.sets.contains(&kind)&&total!=0;
            if checked{n+=total;}
            items=items.child(Checkbox::new(("backup-set",i)).checked(checked).disabled(total==0||busy)
                .label(format!("{} · {}",kind.title(),number(total)))
                .on_click(cx.listener(move|s,on,_,cx|{if *on{s.backup.request.sets.insert(kind);}else{s.backup.request.sets.remove(&kind);}cx.notify();})));
        }
        if b.request.sets.contains(&Set::Chats){
            items=items.child(caption("Saved chats can include attachments and draft text. Desktop restores preserve these conversations.",cx));
            if d.chats.failed()>0{items=items.child(caption("This backup can include only the chats that opened. Retry in Chat to recover missing records.",cx));}
        }
        if !d.files.data.folders.is_empty(){
            items=items.child(section("Optional source folder")).child(caption("Include the indexed files in one approved folder, up to 64 MB. A restore creates ordinary files.",cx));
            for (i,f) in d.files.data.folders.iter().enumerate(){
                let id=f.generation.clone();
                let ready=matches!(d.files.indexes.get(&id),Some(Index::Ready(..)));
                let on=b.request.folder.as_ref()==Some(&id);
                items=items.child(Checkbox::new(("backup-folder",i)).disabled(busy||!ready&&!on).checked(on).label(middle(&f.name,50))
                    .on_click(cx.listener(move|s,choice:&bool,_,cx|{s.backup.request.folder=choice.then(||id.clone());cx.notify();})));
            }
        }
        let empty=n==0&&b.request.folder.is_none();
        items=items.child(h_flex().gap_2().flex_wrap()
            .child(button("archive-write","Save backup…").primary().disabled(busy||empty)
                .on_click(cx.listener(|s,_,w,cx|s.archive_password(None,w,cx))))
            .child(caption(if empty{"No items selected".into()}else{format!("{}{}",count(n,"item","items"),if b.request.folder.is_some(){" and one folder"}else{""})},cx)));
        body=body.child(items).child(caption("Older Cloak versions can read the portable items. Restore notebooks, guides, websites, voice notes and saved chats here.",cx));
        page.child(body).into_any_element()
    }
fn open_backup(&self,w:&mut Window,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Choose backup".into())});
        cx.spawn_in(w,async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else{return;};
            let Some(path)=paths.pop() else{return;};
            let _=weak.update_in(cx,|s,w,cx|s.archive_password(Some(path),w,cx));
        }).detach();
    }
    fn archive_password(&self,path:Option<PathBuf>,w:&mut Window,cx:&mut Context<Self>){
        let open=path.is_some();
        let field=cx.new(|cx|InputState::new(w,cx).masked(true).placeholder("Password"));
        let confirm=cx.new(|cx|InputState::new(w,cx).masked(true).placeholder("Repeat password"));
        let first=Cell::new(true);
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){field.update(cx,|i,cx|i.focus(w,cx));}
            let value=Zeroizing::new(field.read(cx).text().to_string());
            let second=Zeroizing::new(confirm.read(cx).text().to_string());
            let short=!open&&value.graphemes(true).count()<12;
            let mismatch=!open&&second!=value;
            let message=if let Some(p)=&path{format!("Enter the password for {}.",middle(&p.file_name().unwrap_or_default().to_string_lossy(),45))}
                else{"Use at least 12 characters. Keep the password somewhere safe. Cloak can’t recover it.".into()};
            let mut body=v_flex().gap_3().child(div().text_sm().child(message))
                .child(Input::new(&field).id("archive-password").aria_label("Backup password").mask_toggle());
            if !open{
                body=body.child(Input::new(&confirm).id("archive-repeat").aria_label("Repeat backup password").mask_toggle());
                if mismatch&&!second.is_empty(){body=body.child(caption("The passwords don’t match.",cx).text_color(cx.theme().danger));}
            }
            let (input,weak,path)=(field.clone(),weak.clone(),path.clone());
            body=body.child(h_flex().gap_2().flex_wrap().child(button("archive-dismiss","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                .child(button("archive-unlock",if open{"Review"}else{"Save…"}).primary().disabled(value.is_empty()||short||mismatch)
                    .on_click(move|_,w,cx|{
                        let secret=Zeroizing::new(input.read(cx).text().to_string());
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|match path.clone(){
                            Some(p)=>s.unlock_archive(p,secret,cx),
                            None=>s.write_archive(secret,cx),
                        });
                    })));
            dialog.title(dialog_heading(if open{compact_label(w,"Open backup","Open")}else{compact_label(w,"Protect backup","Protect")}))
                .w((w.viewport_size().width-px(22.)).min(px(440.))).p(px(14.)).child(sheet("backup-password",w).child(body))
        });
    }
    fn backup_status(&self,cx:&mut Context<Self>){
        if self.route==Area::Local.at("archive"){self.scroll.set_offset(point(px(0.),px(0.)));}
        cx.notify();
    }
    fn write_archive(&mut self,secret:Zeroizing<String>,cx:&mut Context<Self>){
        let Some(dirs)=directories::UserDirs::new() else{self.notice("Couldn’t find your home folder.",cx);return;};
        let picker=cx.prompt_for_new_path(dirs.document_dir().unwrap_or(dirs.home_dir()),Some("Cloak Backup.cloaklibrary"));
        cx.spawn(async move|weak,cx|{
            let Ok(Ok(Some(mut path)))=picker.await else{return;};
            if !path.extension().is_some_and(|e|e.eq_ignore_ascii_case("cloaklibrary")){path.as_mut_os_string().push(".cloaklibrary");}
            let Ok(Some((capture,folder)))=weak.update(cx,|s,cx|{
                match s.desk.read(cx).capture(&s.backup.request){
                    Ok(capture)=>{
                        s.backup.begin("Encrypting and checking the backup…");
                        s.backup_status(cx);
                        Some((capture,s.backup.request.folder.clone()))
                    }
                    Err(e)=>{s.backup.finish(e.to_string());s.backup_status(cx);None}
                }
            })else{return;};
            let encrypted=smol::unblock(move||capture.seal(&secret)).await;
            if let Some(id)=folder&&weak.update(cx,|s,cx|{
                let ready=s.desk.read(cx).files.data.folder(&id).is_some();
                if !ready{s.backup.request.folder=None;s.backup.finish("Folder access changed. Select the contents again.");s.backup_status(cx);}
                ready
            }).ok()!=Some(true){return;}
            let save=path.clone();
            let result=smol::unblock(move||match encrypted{
                Ok(bytes)=>cloak_core::library_archive::save_archive(&save,&bytes),
                Err(e)=>Err(e.to_string()),
            }).await;
            let _=weak.update(cx,|s,cx|{
                match result{
                    Ok(())=>{s.backup.finish(format!("Encrypted, verified and saved {}.",middle(&path.file_name().unwrap_or_default().to_string_lossy(),48)));s.backup.last=Some(path);}
                    Err(e)=>s.backup.finish(e),
                }
                s.backup_status(cx);
            });
        }).detach();
    }
    fn unlock_archive(&mut self,path:PathBuf,secret:Zeroizing<String>,cx:&mut Context<Self>){
        self.backup.begin("Opening backup…");
        self.backup_status(cx);
        cx.spawn(async move|weak,cx|{
            let result=smol::unblock(move||backup::read(&path,&secret)).await;
            let _=weak.update(cx,|s,cx|{
                match result{
                    Ok(data)=>{s.backup.finish("");s.backup.review=Some(data);}
                    Err(e)=>s.backup.finish(e.to_string()),
                }
                s.backup_status(cx);
            });
        }).detach();
    }
    fn restore_copy(&mut self,cx:&mut Context<Self>){
        let Some(data)=self.backup.review.take() else{return;};
        self.backup.begin("Restoring a separate copy and checking the records…");
        self.backup_status(cx);
        let home=self.desk.read(cx).copies.parent.clone().unwrap_or_else(||self.desk.clone());
        let root=home.read(cx).host.root.clone();
        cx.spawn(async move|weak,cx|{
            let result=smol::unblock(move||data.restore(&root)).await;
            if let Ok(info)=&result{home.update(cx,|d,cx|{d.copies.list.insert(0,info.clone());cx.notify();});}
            let _=weak.update(cx,|s,cx|{
                match result{
                    Ok(info)=>{
                        s.backup.finish(format!("Restored and checked {}.",info.title()));
                        s.open_copy(Some(info),cx);
                    }
                    Err(e)=>s.backup.finish(format!("Couldn’t finish this copy. {e}")),
                }
                s.backup_status(cx);
            });
        }).detach();
    }
    fn open_copy(&mut self,info:Option<CopyInfo>,cx:&mut Context<Self>){
        let home=self.desk.read(cx).copies.parent.clone().unwrap_or_else(||self.desk.clone());
        let view=if let Some(info)=info{
            if let Some(view)=home.read(cx).copies.live.get(&info.id).and_then(|v|v.upgrade()){view}
            else{
                let root=info.path(&home.read(cx).host.root);
                let host=match Host::at(root,None){
                    Ok(Some(host))=>host,
                    Ok(None)=>{self.notice("This copy is already open.",cx);return;}
                    Err(e)=>{self.notice(format!("Couldn’t open the copy. {e}"),cx);return;}
                };
                let view=cx.new(|cx|{let mut child=Desk::open(host,cx);child.copies.parent=Some(home.clone());child});
                crate::quick::listen(&view,cx);
                home.update(cx,|d,_|{d.copies.live.insert(info.id,view.downgrade());});
                view
            }
        }else{home};
        let task=crate::open(view,Area::Local.at("archive"),crate::WindowRole::Main,cx);
        cx.spawn(async move|weak,cx|{
            if let Err(e)=task.await{let _=weak.update(cx,|s,cx|s.notice(format!("Couldn’t open a window. {e}"),cx));}
        }).detach();
    }
}
