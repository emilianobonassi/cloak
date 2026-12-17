use super::*;
use crate::{files::Index,packs::PACKS};

impl Workspace {
    pub(super) fn ready_link(&self,key:&str,cx:&Context<Self>)->Button {
        self.link("model-ready","Offline readiness",Area::Local.at("models").detail(format!("readiness.{key}")),cx)
    }

    pub(super) fn verify_files(&self,key:&str,adapter:bool,cx:&Context<Self>)->Button {
        let model=key.to_owned();
        button(if adapter{"verify-adapter"}else{"verify-model"},"Verify files").on_click(cx.listener(move|s,_,_,cx|{
            s.scroll.set_offset(point(px(0.),px(0.)));
            s.desk.update(cx,|d,cx|d.model_task(&model,adapter,Action::Verify,cx));
        }))
    }

    pub(super) fn offline_readiness(&self,key:&str,cx:&Context<Self>)->AnyElement {
        let d=self.desk.read(cx);
        let fallback;
        let key=if key.is_empty(){fallback=d.local_default();&fallback}else{key};
        let package=d.models.package(key,false);
        let model=package.as_ref().map(|p|&p.model);
        let name=model.map_or_else(||"No local model selected".into(),|m|display(m));
        let proof=d.catalog.verified.get(key).filter(|_|model.is_some_and(|m|m.installed)&&!d.models.failed.contains(key));
        let folder=d.models.folder_issue(key);
        let runtime=d.models.has_engine(key)&&folder.is_none();
        let budget=d.engine.memory.snapshot().memory_budget_bytes.filter(|&b|b>0);
        let fits=budget.zip(model).map(|(b,m)|m.spec.memory_gib<=gib(b));
        let folders=d.files.data.folders.iter().filter(|p|matches!(d.files.indexes.get(&p.generation),
            Some(Index::Ready(info,_)) if info.chunk_count>0)).count();
        let packs=PACKS.iter().filter(|p|p.tiers.iter().any(|tier|{
            let mut parts=p.files.iter().filter(|a|a.min_level<=tier.level).peekable();
            parts.peek().is_some()&&parts.all(|a|d.packs.installed.contains_key(&a.id))
        })).count();
        let job=d.catalog.active.as_ref().filter(|job|job.id==key);
        let ready=proof.is_some()&&runtime&&fits!=Some(false);
        let status=if job.is_some(){"Checking model files"}else if ready{"Model and runtime available"}else{"Check the local setup"};
        let mut actions=actions(cx);
        if let Some(p)=&package {
            if p.model.installed {
                actions=actions.child(self.verify_files(key,false,cx).disabled(d.catalog.active.is_some()));
            }
            if d.models.runnable(&p.model) { actions=actions.child(self.chat_with_model(p,cx)); }
        }
        actions=actions.child(button("readiness-rescan","Refresh").disabled(d.catalog.active.is_some()||d.packs.active.is_some())
            .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{d.catalog.report=None;d.packs.refresh();d.rescan(cx);}))));
        let files=if let Some(active)=job {
            if active.stopping(){"Stopping…".into()}else{format!("{} · {:.0}%",active.status,active.percent)}
        }else if let Some(r)=proof {
            format!("{} checked · {} · {} UTC",count(r.files.len(),"file","files"),size(r.total_bytes),r.verified_at.format("%b %-d, %Y at %H:%M"))
        } else if d.models.failed.contains(key) {"Verification failed. Check the files before trying again.".into()}
        else if model.is_some_and(|m|m.installed) {"Installed. Verify the file contents before disconnecting.".into()}
        else {"Choose an installed model or finish its download.".into()};
        let engine=match model {
            Some(m) if runtime=>format!("{} available · {} context tokens by default",m.spec.engine,number(m.spec.context_tokens as usize)),
            Some(_) if let Some(issue)=folder=>issue.into(),
            Some(m)=>format!("The {} runtime is missing.",m.spec.engine),
            None=>"Select a model to identify its runtime.".into(),
        };
        let memory=match (model,budget) {
            (Some(m),Some(b))=>format!("{} GiB estimated · {:.1} GiB budget · {}",m.spec.memory_gib,gib(b),
                if fits==Some(false){"Choose a smaller model"}else{"Within budget"}),
            _=>"Memory fit is unknown.".into(),
        };
        let library=Area::Local.at("models");
        let mut text=format!("# Offline readiness · {name}\n{status} · {}\n",d.prefs.network());
        let mut group=panel(cx);
        let mut add=|title:&str,note:String,action:Button|{
            text+=&format!("\n{title} · {note}");
            row(title.to_owned(),note,action,self.narrow,cx)
        };
        if model.is_some() {
            let mut choices=self.model_view.compare.clone();
            if choices.len()<2&&!choices.iter().any(|v|v.id==key){choices.push(Variant::new(key,false));}
            let compare=if choices.iter().any(|v|v.id==key){
                button("ready-compare","Compare").on_click(cx.listener(move|s,_,w,cx|{
                    s.select_models(choices.clone(),choices.len()==2,w,cx);
                    if choices.len()==1{s.go(Area::Local.at("models"),w,cx);}
                }))
            }else{self.link("ready-selection","Models",library.clone(),cx)};
            group=group.child(add("Model files",files,self.link("ready-info","Details",library.clone().detail(key),cx)))
                .child(divider(cx)).child(add("Runtime",engine,self.link("ready-library","Models",library.clone(),cx)))
                .child(divider(cx)).child(add("Working memory",memory,compare));
        }else{
            group=group.child(add("Model and runtime",files,self.link("ready-choose","Choose model",library.clone(),cx)));
        }
        let search=if folders==0{"Index a folder with readable text to search it offline.".into()}
            else{format!("{} with searchable text",count(folders,"folder","folders"))};
        let library_note=if packs==0{"Download a complete pack tier to read it offline.".into()}
            else{format!("{} with a complete tier",count(packs,"pack","packs"))};
        group=group.child(divider(cx)).child(add("Search my files",search,self.link("ready-files","Files",Area::Local.at("files"),cx)))
            .child(divider(cx)).child(add("Reference library",library_note,self.link("ready-packs","Packs",Area::Local.at("offline"),cx)));
        let note="This inventory uses the last scan. Refresh to check for changes. Folders and packs are optional for chat.";
        text+=&format!("\n\n{note}");
        actions=actions.child(button("copy-readiness","Copy report").on_click(cx.listener(move|s,_,_,cx|{
            copy(text.clone(),cx);s.notice("Report copied.",cx);
        })));
        let body=stack().child(h_flex().flex_row_dir(cx).child(self.back_link("ready-back","All models",library,cx)))
            .child(title("Offline readiness")).child(section(name))
            .child(h_flex().flex_row_dir(cx).gap_2().w_full().min_w_0()
                .child(icon(if job.is_some(){Glyph::Clock}else if ready{Glyph::Check}else{Glyph::CircleAlert}).flex_shrink_0())
                .child(caption(status,cx).min_w_0()))
            .when_some(self.model_job_for(key,cx),|v,j|v.child(j)).child(actions).child(group).child(caption(note,cx));
        page_scroll("offline-readiness",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }
}
