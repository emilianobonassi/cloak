use crate::{Workspace,profile::*,project::{Project,hash},ui::*};
use anyhow::{Context as _,Result,bail};
use gpui_kit::component::checkbox::Checkbox;
use onefold::{config::{CURRENT_MANIFEST_SCHEMA,OnefoldManifest,OverlaySpec},frontmatter::parse_module_markdown,render::normalize_markdown};
use serde_json::{Value,json};
use std::{cell::{Cell,RefCell},collections::{BTreeMap,BTreeSet},path::{Path,PathBuf},rc::Rc};

struct Preview {
    candidates:Vec<Item>,
    notes:Vec<String>,
    stamp:String,
}

fn load(path:&Path,directory:bool)->Result<Preview>{
    if directory {onefold_folder(path)} else {portable(path)}
}

fn portable(path:&Path)->Result<Preview>{
    let file=crate::chat_view::read_source(path)?;
    let data=serde_json::from_str::<Value>(&file.text)?;
    let mut result=Preview{candidates:vec![],notes:vec![],stamp:hash(&file.text)};
    let native=data["format"]=="sh.regents.cloak.ai-profile" && data["version"]==1;
    let rows=if native{&data["items"]}else if data["schema"]=="regents-cloak.portable-ai-profile.v1"{&data["entries"]}
        else{bail!("Choose a Cloak AI Profile export.")};
    let categories=data[if native{"categories"}else{"enabledCategories"}].as_array();
    let rows=rows.as_array().context("Missing profile items.")?;
    for row in rows {
        let Ok(category)=serde_json::from_value::<Category>(row["category"].clone()) else{continue;};
        if (!native && row["status"]!="approved") || categories.is_some_and(|list|!list.contains(&row["category"])) {continue;}
        let Some(text)=row["text"].as_str().filter(|v|!v.trim().is_empty() && (v.chars().count()<=SHORT || (native && short_text(v)))) else{continue;};
        let source=row["source"].as_str().map_or_else(||file.name.clone(),|s|format!("{} · {}",file.name,brief(s,80)));
        result.candidates.push(Item::new(text.to_owned(),category,source));
    }
    if rows.len()>result.candidates.len(){
        result.notes.push(format!("{} skipped. Only approved, enabled preferences up to 1,200 characters can be imported.",rows.len()-result.candidates.len()));
    }
    Ok(result)
}

fn onefold_folder(path:&Path)->Result<Preview>{
    let root=Project::open(path.to_owned())?;
    let files=root.files()?;
    let mut observed=vec![root.identity.clone()];
    let mut layers=vec![(String::new(),false)];
    let mut notes=vec![];
    if let Some(f)=root.read("onefold.toml")? {
        observed.push(hash(&f.text));
        let manifest:OnefoldManifest=toml::from_str(&f.text)?;
        if manifest.schema!=CURRENT_MANIFEST_SCHEMA {bail!("Unknown Onefold version.");}
        for layer in manifest.overlays {
            let (name,can_replace)=match layer {OverlaySpec::Path(p)=>(p,false),OverlaySpec::Detailed(t)=>(t.path,t.allow_override)};
            let base=name.trim_start_matches("./").trim_end_matches('/');
            if name.starts_with('/')||base.is_empty()||base.split('/').any(|p|p.is_empty()||p.starts_with(['.','~','$'])||p.contains([':', '\\'])) {
                notes.push(format!("Skipped layer outside this folder · {}",brief(&name,64)));
                continue;
            }
            layers.push((format!("{base}/"),can_replace));
        }
    }
    let mut found=BTreeMap::<String,Item>::new();
    let mut conflicts=BTreeSet::<String>::new();
    for (prefix,replace) in layers {
        let mod_root=format!("{prefix}modules/");
        let core=format!("{prefix}core.md");
        let label=if prefix.is_empty(){"Base"}else{prefix.trim_end_matches('/')};
        let mut seen=BTreeSet::new();
        for name in &files {
            let module=if *name==core {None}
                else if let Some(relative)=name.strip_prefix(&mod_root) {
                    let Some(stem)=relative.strip_suffix("/module.md").or_else(||relative.strip_suffix(".md"))
                        .filter(|stem|!stem.is_empty()&&!stem.contains('/')) else{continue;};
                    Some(stem)
                } else {continue;};
            let key=module.map_or_else(||"core.md".into(),|name|format!("modules/{}",name.to_lowercase()));
            let Some(raw)=root.read_listed(name)? else{bail!("A source file disappeared.");};
            let checksum=hash(&raw.text);
            observed.extend([name.clone(),checksum.clone()]);
            let mut item=Item::new(String::new(),Category::HowIWork,format!("{} · {name}",root.name));
            item.source_key=Some(hash(format!("{}|{key}",root.identity)));
            item.source_hash=Some(checksum);
            if raw.text.lines().any(|s|s.starts_with("<<<<<<< ") || s.starts_with(">>>>>>> ")) {
                notes.push(format!("Unresolved changes · {name}"));
                continue;
            }
            if let Some(stem)=module {
                let Ok(parsed)=parse_module_markdown(&raw.text,Path::new(name)) else{
                    notes.push(format!("Check guide format · {name}"));continue;
                };
                if parsed.frontmatter.runtimes.is_some() {
                    notes.push(format!("For external apps only · {name}"));continue;
                }
                if !parsed.warnings.is_empty(){notes.push(format!("Review guide metadata · {name}"));}
                item.guide=Some(Guide::new(stem.replace(['-','_']," "),parsed.frontmatter.when,parsed.frontmatter.inline,&parsed.body));
            }else {
                let text=normalize_markdown(&raw.text);
                let text=text.trim_end_matches('\n');
                if text.chars().count()>SHORT {
                    item.guide=Some(Guide::new(format!("{} · {label}",root.name),"Choose this guide in chat.".into(),None,text));
                } else {item.text=text.into();}
            }
            if item.body().trim().is_empty(){notes.push(format!("Empty file · {name}"));continue;}
            let duplicate=!seen.insert(key.clone());
            if let Some(previous)=found.get(&key){
                if duplicate||!replace {
                    notes.push(format!("Conflict · {} and {name} skipped",previous.source));
                    found.remove(&key);conflicts.insert(key);continue;
                }
                notes.push(format!("{name} replaces {}",previous.source));
            }
            if !conflicts.contains(&key){found.insert(key,item);}
        }
        notes.push(format!("{label} · {}",count(seen.len(),"readable item","readable items")));
    }
    notes.push("References, host settings and external app instructions stay in the folder. Original files won’t change.".into());
    Ok(Preview{candidates:found.into_values().collect(),notes,stamp:hash(serde_json::to_vec(&observed)?)})
}

impl Preview {
    fn compare(&mut self,p:&Profile) {
        let mut digests=p.items.iter().map(Item::digest).collect::<BTreeSet<_>>();
        let before=self.candidates.len();
        self.candidates.retain_mut(|item|{
            if item.source_key.is_some() && let Some(old)=p.items.iter().find(|i|i.source_key==item.source_key) {
                if old.source_hash==item.source_hash {return false;}
                item.id=old.id.clone();
                item.scope=old.scope.clone();
                item.enabled=old.enabled;
                item.category=old.category;
                return true;
            }
            digests.insert(item.digest())
        });
        let skipped=before-self.candidates.len();
        if skipped>0 {self.notes.push(format!("{} already in your profile.",count(skipped,"item","items")));}
    }
}

impl Workspace {
    pub fn choose_import(&self,w:&mut Window,cx:&mut Context<Self>){
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            let pick=|folder|{
                let weak=weak.clone();
                button(if folder{"import-folder"}else{"import-json"},if folder{"Onefold folder…"}else{"Profile file…"})
                    .on_click(move|_,w,cx|{
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|s.pick_profile(folder,w,cx));
                    })
            };
            dialog.title(dialog_heading(compact_label(w,"Import preferences","Import"))).w((w.viewport_size().width-px(22.)).min(px(480.))).p(px(14.))
                .child(sheet("import-options",w).child(v_flex().gap_3()
                    .child(caption("Review a Cloak profile in JSON or choose the folder containing core.md and your guides. Nothing is saved until you choose items.",cx))
                    .child(h_flex().flex_wrap().gap_2().child(pick(false)).child(pick(true)))))
        });
    }

    fn pick_profile(&self,folder:bool,w:&mut Window,cx:&mut Context<Self>) {
        let picker=cx.prompt_for_paths(PathPromptOptions{files:!folder,directories:folder,multiple:false,prompt:Some("Review".into())});
        cx.spawn_in(w,async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else{return;};
            let Some(path)=paths.pop() else{return;};
            let file=path.clone();
            let result=smol::unblock(move||load(&file,folder)).await;
            let _=weak.update_in(cx,|s,w,cx|match result {
                Ok(mut preview)=>{
                    preview.compare(&s.desk.read(cx).profile);
                    s.preview_import(preview,path,folder,w,cx);
                }
                Err(_)=>s.notice(if folder{"Couldn’t read this folder. Choose a Onefold folder with a valid manifest and no links."}
                    else{"Choose a visible Cloak JSON profile up to 1 MB."},cx),
            });
        }).detach();
    }

    fn preview_import(&self,preview:Preview,path:PathBuf,folder:bool,w:&mut Window,cx:&mut Context<Self>) {
        let weak=cx.weak_entity();
        let desk=self.desk.clone();
        let revision=desk.read(cx).profile.revision;
        let selected=Rc::new(RefCell::new(BTreeSet::<usize>::new()));
        let expanded=Rc::new(RefCell::new(BTreeSet::<usize>::new()));
        let page=Rc::new(Cell::new(0usize));
        let preview=Rc::new(preview);
        w.open_dialog(cx,move|dialog,w,cx|{
            let profile=&desk.read(cx).profile;
            let stale=profile.revision!=revision || !profile.state.available();
            let choices=preview.candidates.len();
            let header=if stale{"Your profile changed. Open the import again to compare the latest copy.".to_string()}
                else if choices==0{"No new preferences to add.".to_string()}
                else{format!("{} selected · Review the text before adding it to local chats.",selected.borrow().len())};
            let mut body=v_flex().w_full().min_w_0().gap_2().child(section(header))
                .children(preview.notes.iter().map(|s|caption(s.clone(),cx)));
            for (ix,item) in preview.candidates.iter().enumerate().skip(page.get()*20).take(20){
                let prior=profile.item(&item.id);
                let label=if prior.is_some(){"Replace existing item"}else if item.guide.is_some(){"Add optional guide"}else{"Add preference"};
                let (list,open)=(selected.clone(),expanded.clone());
                let checked=selected.borrow().contains(&ix);
                let show=expanded.borrow().contains(&ix);
                let mut details=v_flex().w_full().min_w_0().gap_1().p_3()
                    .child(Checkbox::new(("import",ix)).checked(checked).label(label)
                        .on_click(move|&on,w,_|{if on{list.borrow_mut().insert(ix);}else{list.borrow_mut().remove(&ix);}w.refresh();}))
                    .child(section(brief(item.label(),100)))
                    .child(caption(format!("{} · {}",category_title(item.category),item.origin()),cx));
                if let Some(g)=&item.guide {
                    details=details.child(caption(g.when.clone(),cx));
                    if let Some(hint)=&g.hint{details=details.child(caption(format!("Hint · {hint}"),cx));}
                }
                if show {
                    if let Some(old)=prior{details=details.child(section("Current")).child(div().text_sm().child(old.body().to_owned())).child(section("From file"));}
                    details=details.child(div().text_sm().child(item.body().to_owned()));
                }
                if prior.is_some() || item.guide.is_some() || item.text.chars().count()>100 || item.text.contains('\n') {
                    details=details.child(button(("review-import",ix),if show{"Hide text"}else{compact_label(w,"Review full text","Full text")})
                        .on_click(move|_,w,_|{if !open.borrow_mut().remove(&ix){open.borrow_mut().insert(ix);}w.refresh();}));
                }
                body=body.child(panel(cx).child(details));
            }
            let n=selected.borrow().len();
            let (view,file,data,rows,prev,next)=(weak.clone(),path.clone(),preview.clone(),selected.clone(),page.clone(),page.clone());
            if choices>20{
                body=body.child(h_flex().flex_wrap().gap_2().child(button("prev-import","Previous").disabled(page.get()==0).on_click(move|_,w,_|{prev.set(prev.get().saturating_sub(1));w.refresh();}))
                        .child(button("next-import","Next").disabled((page.get()+1)*20>=choices).on_click(move|_,w,_|{next.set(next.get()+1);w.refresh();})));
            }
            dialog.title(dialog_heading(compact_label(w,"Review import","Review"))).w((w.viewport_size().width-px(22.)).min(px(640.))).p(px(14.))
                .child(sheet("import-preview",w).child(body))
                .child(h_flex().gap_2().flex_wrap().justify_end()
                    .child(button("cancel-profile-import","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("add-selected",if w.viewport_size().width<w.rem_size()*20.{"Add".to_string()}else{format!("Import {n}")}).primary().disabled(stale||n==0).on_click(move|_,w,cx|{
                        let items=rows.borrow().iter().map(|i|data.candidates[*i].clone()).collect::<Vec<_>>();
                        w.close_dialog(cx);
                        let _=view.update(cx,|s,cx|s.approve_import(items,file.clone(),folder,data.stamp.clone(),revision,cx));
                    })))
        });
    }

    fn approve_import(&self,items:Vec<Item>,file:PathBuf,folder:bool,stamp:String,revision:u64,cx:&mut Context<Self>){
        cx.spawn(async move|weak,cx|{
            let unchanged=smol::unblock(move||load(&file,folder).is_ok_and(|p|p.stamp==stamp)).await;
            let _=weak.update(cx,|s,cx|{
                if !unchanged || s.desk.read(cx).profile.revision!=revision{
                    s.notice("The source or your profile changed. Please review it again.",cx);return;
                }
                let n=items.len();
                s.profile_view.category=items[0].category;
                s.desk.update(cx,|d,cx|d.change_profile(cx,|p|{
                    for item in items{
                        if let Some(previous)=p.items.iter_mut().find(|i|i.id==item.id){*previous=item;}else{p.items.push(item);}
                    }
                }));
                s.notice(format!("Imported {}.",count(n,"item","items")),cx);
            });
        }).detach();
    }
pub fn export_preferences(&self,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let weak=cx.weak_entity();
        let chosen=Rc::new(RefCell::new(BTreeSet::<Category>::new()));
        let include=Rc::new(Cell::new(false));
        w.open_dialog(cx,move|dialog,w,cx|{
            let p=&desk.read(cx).profile;
            let eligible=p.items.iter().filter(|i|p.active(i)&&i.scope.is_none()&&i.guide.is_none()).collect::<Vec<_>>();
            let mut body=v_flex().gap_3().w_full()
                .child(caption("Choose categories to save in a readable file. Guides, project items and disabled preferences stay private.",cx));
            for cat in CATEGORIES {
                let total=eligible.iter().filter(|i|i.category==cat).count();
                let list=chosen.clone();
                body=body.child(Checkbox::new(cat.as_str()).label(format!("{} ({total})",category_title(cat)))
                    .checked(chosen.borrow().contains(&cat)).disabled(total==0)
                    .on_click(move|&on,w,_|{if on{list.borrow_mut().insert(cat);}else{list.borrow_mut().remove(&cat);}w.refresh();}));
            }
            let items=eligible.into_iter().filter(|i|chosen.borrow().contains(&i.category)).cloned().collect::<Vec<_>>();
            let source=include.clone();
            let revision=p.revision;
            let many=items.len();
            let export=|markdown:bool|{
                let items=items.clone();
                let weak=weak.clone();
                let include=include.get();
                button(if markdown{"export-markdown"}else{"export-json"},if markdown{"Markdown…"}else{"JSON…"})
                    .disabled(items.is_empty()).on_click(move|_,w,cx|{
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|s.write_export(items.clone(),markdown,include,revision,cx));
                    })
            };
            body=body.child(divider(cx)).child(Checkbox::new("include-source").checked(include.get()).label("Include source names")
                .on_click(move|&on,w,_|{source.set(on);w.refresh();}))
                .child(caption(format!("{} selected",count(many,"preference","preferences")),cx))
                .child(h_flex().gap_2().flex_wrap().child(export(false)).child(export(true)));
            dialog.title(dialog_heading(compact_label(w,"Export profile","Export"))).w((w.viewport_size().width-px(22.)).min(px(500.))).p(px(14.))
                .child(sheet("profile-export-options",w).child(body))
        });
    }

    fn write_export(&self,items:Vec<Item>,markdown:bool,include:bool,revision:u64,cx:&mut Context<Self>){
        let Some(dirs)=directories::UserDirs::new() else{return;};
        let name=if markdown{"AI Profile.md"}else{"AI Profile.json"};
        let picker=cx.prompt_for_new_path(dirs.document_dir().unwrap_or(dirs.home_dir()),Some(name));
        cx.spawn(async move |weak,cx|{
            let Ok(Ok(Some(path)))=picker.await else{return;};
            if weak.update(cx,|s,cx|{
                let fresh=s.desk.read(cx).profile.revision==revision;
                if !fresh {s.notice("Your profile changed. Choose what to export again.",cx);}
                fresh
            }).ok()!=Some(true){return;}
            let saved=smol::unblock(move||{
                let categories=items.iter().map(|i|i.category).collect::<BTreeSet<_>>();
                let bytes=if markdown{
                    let mut out=String::from("# AI Profile\n");
                    for cat in categories {
                        out.push_str(&format!("\n## {}\n",category_title(cat)));
                        for i in items.iter().filter(|i|i.category==cat) {
                            out.push_str(&format!("\n{}\n",i.text));
                            if include{out.push_str(&format!("\nSource · {}\n",i.source));}
                        }
                    }
                    out.into_bytes()
                }else{
                    let entries=items.iter().map(|i|{
                        let mut entry=json!({"category":i.category,"text":i.text});
                        if include{entry["source"]=json!(i.source);}
                        entry
                    }).collect::<Vec<_>>();
                    serde_json::to_vec_pretty(&json!({"format":"sh.regents.cloak.ai-profile","version":1,
                        "exportedAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs,true),
                        "items":entries,"categories":categories}))?
                };
                crate::library::save_copy(&path,&bytes)
            }).await;
            let _=weak.update(cx,|s,cx|s.notice(if saved.is_ok(){"Profile exported."}else{"Couldn’t export. Choose a new filename in a writable folder."},cx));
        }).detach();
    }
}
