use super::*;
use crate::catalog;
use cloak_core::models::InstalledModelStatus;
use gpui_kit::component::progress::Progress as Meter;

fn budget(d:&Desk)->Option<f64>{
    d.engine.memory.snapshot().memory_budget_bytes.filter(|b|*b>0).map(|b|b as f64/1073741824.)
}

fn fits(model:&InstalledModelStatus,limit:Option<f64>)->bool{
    limit.is_none_or(|cap|model.spec.memory_gib<=cap)
}

pub(super) fn ready(d:&Desk)->Option<&InstalledModelStatus>{
    d.models.get(&d.local_default()).filter(|m|d.models.runnable(m)&&fits(m,budget(d))).map(|m|m.as_ref())
}

pub(super) fn name(model:&InstalledModelStatus)->&str{
    let spec=&model.spec;
    [spec.display_name.as_str(),&spec.manifest_name,&spec.id].into_iter().map(str::trim)
        .find(|s|!s.is_empty()).unwrap_or("Local model")
}

fn suggested(d:&Desk,limit:Option<f64>)->Option<&InstalledModelStatus>{
    // Keep an unavailable default visible rather than replacing it on launch.
    let chosen=d.local_default();
    if !chosen.is_empty(){return d.models.get(&chosen).map(|m|m.as_ref());}
    let available=|m:&InstalledModelStatus|d.models.has_engine(&m.spec.id)
        &&fits(m,limit)&&!d.models.failed.contains(&m.spec.id);
    d.models.items.iter().filter(|m|available(m))
        .min_by_key(|m|(!m.has_partials,!d.models.suggested.contains(&m.spec.id),m.spec.total_bytes))
        .map(|item|item.as_ref())
}

impl Workspace{
    pub(super) fn local_start(&self,expanded:bool,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let limit=budget(d);
        let selected=suggested(d,limit);
        let ready=selected.is_some_and(|m|d.models.runnable(m)&&fits(m,limit));
        let (label,name,note)=if let Some(model)=selected{
            let spec=&model.spec;
            let name=name(model).to_owned();
            let label=if d.models.failed.contains(&spec.id){"Verification failed"}
                else if !d.models.has_engine(&spec.id){"Runtime needed"}
                else if d.models.folder_issue(&spec.id).is_some(){"Custom folder"}
                else if d.catalog.verified.contains_key(&spec.id){"Files verified"}
                else if model.installed{"Installed on this computer"}
                else if model.has_partials{"Partly downloaded"}
                else{"Suggested for this computer"};
            let size=catalog::size(spec.total_bytes);
            let note=if ready{
                let origin=if d.models.location(&spec.id)==d.models.root{"This workspace"}else{"Shared library"};
                if expanded&&limit.is_some(){format!("{origin} · {size} on disk")}
                else{format!("{origin} · {size} on disk · {} GiB estimated memory",spec.memory_gib)}
            }else if d.models.failed.contains(&spec.id){
                "Review the files and verify them again before using this model.".into()
            }else if !d.models.has_engine(&spec.id){
                "Review the required runtime or choose a different model.".into()
            }else if let Some(issue)=d.models.folder_issue(&spec.id){issue.into()}
            else if limit.is_some_and(|cap|spec.memory_gib>cap){
                "This model exceeds the current memory budget. Choose a smaller one in Models.".into()
            }else if catalog::downloads(&d.prefs){
                format!("{size} of files. Review the source and space needed before installing.")
            }else{
                format!("{size} of files. Import a local copy or review download settings.")
            };
            (label,name,note)
        }else if !d.prefs.default_model.is_empty(){
            ("Local model","Your chosen model is missing".into(),"Open the library to review the available models.".into())
        }else{
            ("Local models","Choose a model".into(),"Review the library and its system requirements. You can explore files without a model.".into())
        };
        let mut card=panel(cx).gap(px(12.)).p(px(16.))
            .child(line(cx).child(icon(Glyph::Cpu).flex_shrink_0().text_color(cx.theme().link))
                .child(caption(label,cx).text_color(cx.theme().link).flex_1().min_w_0()))
            .child(v_flex().gap_1().w_full().min_w_0()
                .child(div().text_size(rems(if self.narrow{1.05}else{1.2})).font_semibold().line_height(rems(1.45)).child(name))
                .child(caption(note,cx)));
        if expanded&&let (Some(model),Some(cap))=(selected,limit){
            let need=model.spec.memory_gib;
            card=card.child(v_flex().w_full().gap_1()
                .child(Meter::new("welcome-memory").accessibility_label("Estimated share of available model memory")
                    .color(if need>cap{cx.theme().danger}else{cx.theme().link})
                    .value(((need/cap)*100.).min(100.) as f32))
                .child(caption(format!("{need} GiB estimated · {cap:.1} GiB available to models"),cx)));
        }
        let models=Area::Local.at("models");
        let mut actions=line(cx);
        if ready{
            actions=actions.child(self.link("welcome-chat","New local chat",Area::Chat.home(),cx)
                .when(!expanded,|b|b.primary()));
        }
        if let Some(model)=selected{
            let route=models.clone().detail(model.spec.id.clone());
            actions=actions.child(self.link("welcome-review",if ready{"Model details"}else{"Review model"},route,cx)
                .when(!ready&&!expanded,|b|b.primary()));
            if expanded&&model.installed&&!d.catalog.verified.contains_key(&model.spec.id){
                let id=model.spec.id.clone();
                actions=actions.child(button("welcome-verify","Verify files").disabled(d.catalog.active.is_some())
                    .tooltip("Check every file against the catalog without changing it")
                    .on_click(cx.listener(move|s,_,_,cx|{
                        s.desk.update(cx,|d,cx|d.model_task(&id,false,catalog::Action::Verify,cx));
                    })));
            }
        }
        if expanded||selected.is_none()||!ready{
            actions=actions.child(self.link("welcome-models","All models",models,cx)
                .when(!expanded&&selected.is_none(),|b|b.primary()));
        }
        if !d.models.items.is_empty(){
            actions=actions.child(button("welcome-inspect","Inspect files…").ghost()
                .tooltip("Choose a model file or folder to check against the catalog")
                .on_click(cx.listener(|s,_,w,cx|{
                    s.go(Area::Local.at("models"),w,cx);
                    s.inspect_model(None,None,cx);
                })));
        }
        let mut body=v_flex().w_full().min_w_0().gap_3().child(card.child(actions));
        if let Some(job)=self.model_job(cx){body=body.child(job);}
        if expanded{
            let note=if catalog::downloads(&d.prefs){
                "Opening a model shows the source, license and files. Nothing downloads until you choose it."
            }else{
                "Downloads are paused. You can inspect a local model before importing it. The original files stay in place."
            };
            body=body.child(caption(note,cx))
                .child(line(cx)
                    .child(self.link("tour-connections","Connections",Area::Settings.home(),cx).ghost().icon(Glyph::Settings))
                    .when(cfg!(target_os="macos"),|v|v.child(button("welcome-apple","Apple Intelligence")
                        .ghost().on_click(cx.listener(|s,_,w,cx|s.open_apple(w,cx))))));
        }
        body
    }

    pub(super) fn sample_button(&self,cx:&Context<Self>)->Button{
        button("welcome-sample","Sample project").icon(Glyph::FolderOpen)
            .tooltip("Create three example files and open a temporary chat with an unsent draft")
            .on_click(cx.listener(|s,_,w,cx|{
                s.start_chat(w,cx);
                s.edit_current(false,cx,|c|{c.saved=false;c.preferences.separate=true;});
                s.sample_project(w,cx);
            }))
    }

    pub(super) fn welcome_privacy(&self,cx:&Context<Self>)->Div{
        let p=&self.desk.read(cx).prefs;
        let network=if p.offline{
            let mut resumed=p.clone();
            resumed.offline=false;
            resumed.network()
        }else{p.network()};
        let note=if p.offline{
            format!("Turning this off restores “{network}” in every window.")
        }else{"Pause online features and downloads in every window. Local files and installed models remain available.".into()};
        let detail=if p.offline{"Strict offline is overriding this preference."}
            else if catalog::downloads(p){"Review provider access and downloads before starting a cloud chat."}
            else{"Review which services Cloak can contact. Switching pages leaves this choice unchanged."};
        panel(cx)
            .child(row(format!("Connection preference · {network}"),detail,self.link("tour-network","Connections",Area::Settings.home(),cx),self.narrow,cx))
            .child(divider(cx))
            .child(self.toggle("tour-offline","Strict offline",note,|p|&mut p.offline,cx))
            .child(divider(cx))
            .child(self.toggle("tour-history","Save new chats",
                "Store new chats and drafts on this device. Existing chats keep their current settings.",|p|&mut p.save_chats,cx))
    }

    pub(super) fn welcome_projects(&self,cx:&Context<Self>)->Div{
        let model=if ready(self.desk.read(cx)).is_some(){"Review the draft before sending it."}
            else{"Open the example now and add a local model before sending."};
        let shortcut=if cfg!(target_os="macos"){"⌘ ⇧ K"}else{"Ctrl + Shift + K"};
        panel(cx)
            .child(row("Juniper Pottery",format!("Create three workshop files in a new folder and open a temporary project chat. {model}"),
                self.sample_button(cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Your files","Choose the folders Cloak can search. Review a passage before adding it to a chat.",
                self.link("tour-files","Open files",Area::Local.at("files"),cx),self.narrow,cx))
            .child(divider(cx))
            .child(row("Quick Bar",format!("Open a separate temporary chat with {shortcut} while using Cloak."),
                button("tour-quick","Try Quick Bar").on_click(cx.listener(|s,_,_,cx|s.desk.read(cx).launch(crate::Intent::Bar))),
                self.narrow,cx))
            .child(divider(cx))
            .child(row("Move around","Use the shortcuts for Chat, Local, Cloud, Apps, Private Funds, Work and Regents.",
                self.link("tour-shortcuts","Shortcuts",Area::Settings.at("shortcuts"),cx),self.narrow,cx))
    }
}

