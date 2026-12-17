use super::*;
use gpui_kit::component::{checkbox::Checkbox,progress::Progress};

fn line()->Div{h_flex().flex_wrap().items_center().min_w_0().gap_2()}
fn card(cx:&App)->Div{panel(cx).p_3().gap_2()}
fn on(v:bool)->&'static str{if v{"On"}else{"Off"}}
fn source(c:&Conversation)->&Record{c.legacy.as_deref().unwrap()}
fn draft(c:&Conversation)->bool{!c.draft.trim().is_empty()||!source(c).draft_files.is_empty()}
fn turn_matches(t:&Turn,r:&Record,query:&str)->bool{
    t.question.to_lowercase().contains(query)||t.answer.to_lowercase().contains(query)||
    r.notes.get(&t.id).is_some_and(|pair|pair.user.iter().chain(pair.assistant.iter()).any(|n|{
        n.rewritten.to_lowercase().contains(query)||n.model.to_lowercase().contains(query)
            ||n.files.iter().any(|f|f.name.to_lowercase().contains(query))
    }))
}
fn matches(c:&Conversation,query:&str)->bool{
    if query.is_empty(){return true;}
    let meta=source(c);
    c.title.to_lowercase().contains(query)||c.draft.to_lowercase().contains(query)||meta.original.to_lowercase().contains(query)
        ||meta.format.label().to_lowercase().contains(query)||meta.summary.to_lowercase().contains(query)
        ||meta.model.to_lowercase().contains(query)||meta.draft_files.iter().any(|f|f.name.to_lowercase().contains(query))
        ||c.turns.iter().any(|t|turn_matches(t,meta,query))
}
fn summary(c:&Conversation)->String{
    let meta=source(c);
    let date=if meta.format==Format::Recipe{"No source date".into()}else{when(meta.created)};
    let mut label=format!("{} · {} · {}",meta.format.label(),date,count(meta.messages(),"message","messages"));
    if draft(c){label.push_str(" · Draft");}
    if meta.continued.is_some(){label.push_str(" · Continuation");}
    label
}
fn short_size(n:u64)->String{
    if n>=1<<20{format!("{:.1} MiB",n as f64/1048576.)}
    else if n>=1024{format!("{:.1} KiB",n as f64/1024.)}
    else{format!("{n} bytes")}
}
fn toggle(c:&Conversation,status:Match,batch:&Batch,local:&LocalCopies,cx:&Context<Workspace>)->Checkbox{
    let id=c.id.clone();
    let selected=batch.selected.get(&id)==Some(&status);
    let text=if batch.occupied.contains(&c.id){"Save copy"}
        else if status==Match::Changed&&local.originals.contains_key(source(c).original.as_str()){"Keep both"}else{"Include"};
    Checkbox::new(format!("legacy-include-{id}")).checked(selected).label(text)
        .accessibility_label(format!("{text} · {}",brief(&c.title,48)))
        .on_click(cx.listener(move|s,checked:&bool,_,cx|{
            if let Some(b)=&mut s.legacy.batch{
                if *checked{b.selected.insert(id.clone(),status);}else{b.selected.remove(&id);}
            }
            cx.notify();
        }))
}
fn opener(s:&Workspace,id:impl Into<ElementId>,c:&Conversation,cx:&Context<Workspace>)->Button{
    s.link(id,"Open chat",Area::Chat.at(c.id.clone()),cx)
}

impl Workspace{
    pub fn legacy_page(&self,cx:&Context<Self>)->Div{
        let state=&self.legacy;
        let d=self.desk.read(cx);
        let mut header=line().justify_between().child(title("Import chats"));
        if let Some(op)=&state.operation{
            let stopping=op.cancel().load(Ordering::Acquire);
            let label=if stopping{"Stopping…"}else if matches!(op,Operation::Reading{..}){"Cancel"}else{"Pause"};
            header=header.child(button("legacy-stop",label).disabled(stopping).on_click(cx.listener(|s,_,_,cx|{
                if let Some(op)=&s.legacy.operation{op.cancel().store(true,Ordering::Release);}
                cx.notify();
            })));
            return stack().child(header).child(self.legacy_progress(op,cx));
        }
        if state.detail.is_none(){
            let mut tools=line();
            if state.batch.is_some(){
                tools=tools.child(button("legacy-home","Done").on_click(cx.listener(|s,_,w,cx|{
                    s.legacy.batch=None;s.legacy.reset(w,cx);s.legacy_top();cx.notify();
                })));
            }
            header=header.child(tools.child(self.link("legacy-help","Guide",self.route.guide(),cx).icon(Glyph::BookOpen).ghost()));
        }
        let mut body=stack().child(header);
        if state.waiting||d.chats.loading(){return body.child(caption("Opening saved chats…",cx));}
        let local=LocalCopies::new(d);
        if let Some(detail)=&state.detail{return self.legacy_detail(body,detail,&local,cx);}
        if let Some(note)=&state.note{body=body.child(section(note.clone()));}
        if let Some(why)=d.chats.advice(){
            body=body.child(caption(format!("{why} Retry opening history in Chat."),cx).text_color(cx.theme().danger));
        }
        if let Some(batch)=&state.batch{self.legacy_review(body,batch,&local,cx)}
        else{self.legacy_history(body,&local,cx)}
    }

    fn legacy_progress(&self,op:&Operation,cx:&Context<Self>)->Div{
        match op{
            Operation::Reading{..}=>card(cx).child(section("Reading your selection"))
                .child(caption("The source stays unchanged. Nothing is saved while you review.",cx)),
            Operation::Writing{done,total,..}=>card(cx).child(section(format!("Saving {} of {} chats",number(*done),number(*total))))
                .child(Progress::new("legacy-progress").accessibility_label("Chats checked").value(*done as f32*100. / *total as f32))
                .child(caption("Cloak reopens each encrypted copy to check it. Pause here or choose the same export later to resume.",cx)),
        }
    }

    fn legacy_picker(&self,cx:&Context<Self>)->Div{
        line().child(button("legacy-file","Choose file…").primary().on_click(cx.listener(|s,_,w,cx|s.choose_legacy(false,w,cx))))
            .child(button("legacy-folder","Choose folder…").on_click(cx.listener(|s,_,w,cx|s.choose_legacy(true,w,cx))))
    }

    fn legacy_history(&self,mut body:Div,local:&LocalCopies,cx:&Context<Self>)->Div{
        let state=&self.legacy;
        if !state.pending.is_empty(){
            let mut paused=card(cx).child(section("Pick up where you left off"))
                .child(caption("Choose the same export again. Cloak remembers progress without its location. Clearing progress keeps every imported chat.",cx));
            let mut entries=state.pending.iter().collect::<Vec<_>>();
            entries.sort_unstable_by_key(|(_,p)|std::cmp::Reverse(p.when));
            for (i,(key,p)) in entries.into_iter().enumerate(){
                let key=key.clone();
                paused=paused.child(line().justify_between().child(caption(p.label(),cx).min_w_0().max_w_full())
                    .child(button(("legacy-forget",i),"Clear progress").ghost()
                        .on_click(cx.listener(move|s,_,_,cx|s.forget_legacy(key.clone(),cx)))));
            }
            body=body.child(paused);
        }
        body=body.child(card(cx).child(section("Bring earlier conversations into Chat"))
            .child(caption("Choose a conversation folder, Cloak JSON or a ChatML or ShareGPT training export. Review chats and drafts before saving. The originals stay untouched.",cx))
            .child(self.legacy_picker(cx))
            .child(caption("Locked stores show counts only. Cloak never requests keys or account access to the original app.",cx)))
            .child(panel(cx).child(row("Saving for new chats",format!("{} · Imports are encrypted on this device. This setting won’t change.",on(self.desk.read(cx).prefs.save_chats)),
                self.link("legacy-general","General",Area::Settings.home(),cx),self.narrow,cx)));
        if local.versions.is_empty(){return body;}
        let query=state.browse.query(cx);
        let mut rows=local.versions.values().copied().filter(|c|matches(c,&query)).collect::<Vec<_>>();
        rows.sort_unstable_by(|a,b|source(b).imported.cmp(&source(a).imported).then_with(||b.updated.cmp(&a.updated)).then_with(||a.id.cmp(&b.id)));
        let (tools,page)=state.browse.page(&rows,self.narrow,cx);
        body=body.child(section(format!("Imported here · {}",number(local.versions.len())))).child(tools);
        let mut list=panel(cx);
        for (i,c)in page.iter().enumerate(){
            if i>0{list=list.child(divider(cx));}
            let id=c.id.clone();
            let buttons=line().child(button(("legacy-history",i),"Details").on_click(cx.listener(move|s,_,w,cx|s.inspect_legacy(Pick::Saved(id.clone()),None,w,cx))))
                .child(opener(self,("legacy-open",i),c,cx));
            let mut note=summary(c);
            if let Some(versions)=local.originals.get(source(c).original.as_str()).filter(|v|v.len()>1)
                &&let Some(n)=versions.iter().position(|v|v.id==c.id){
                note.push_str(&format!(" · Local {} of {}",n+1,versions.len()));
            }
            list=list.child(row(brief(&c.title(),if self.narrow{38}else{84}),note,buttons,self.narrow,cx));
        }
        body.when(!page.is_empty(),|v|v.child(list))
    }

    fn legacy_review(&self,mut body:Div,b:&Batch,local:&LocalCopies,cx:&Context<Self>)->Div{
        let state=&self.legacy;
        let batch=&b.inventory;
        let kinds=batch.kinds.iter().map(|k|k.label()).collect::<Vec<_>>().join(" · ");
        let mut info=card(cx).child(line().justify_between()
            .child(section(format!("{} · {}",count(batch.rows.len(),"readable chat","readable chats"),count(batch.messages,"message","messages"))).min_w_0().max_w_full())
            .child(caption(format!("{} · {}",count(batch.files,"file","files"),short_size(batch.bytes)),cx).min_w_0().max_w_full()));
        if !batch.rows.is_empty(){
            info=info.child(caption(format!("{kinds} · {} · {} · {}",count(batch.drafts,"draft","drafts"),
                count(batch.attachments,"attachment description","attachment descriptions"),count(batch.links,"continuation","continuations")),cx));
        }
        if batch.kinds.contains(&Format::Recipe){
            info=info.child(caption("Training rows can include other material. Each row becomes one chat, dated when imported. Review before saving.",cx));
        }
        if batch.duplicates>0{
            info=info.child(caption(format!("{} in this selection counted once.",count(batch.duplicates,"repeat","repeats")),cx));
        }
        if batch.locked_mac>0{
            info=info.child(caption(format!("{} · Encryption may prevent reading. Choose an export to recover the text.",
                count(batch.locked_mac,"unreadable Mac file","unreadable Mac files")),cx));
        }
        if let Some(database)=&batch.database{
            info=info.child(caption(format!("Locked Windows / Linux history · {}, {}, {}. Only counts and the saving preference are available.",
                count(database.chats,"chat","chats"),count(database.messages,"message","messages"),count(database.links,"link","links")),cx));
        }
        info=info.child(caption(format!("Source saving · {}     New chats here · {}     Settings stay unchanged.",
            batch.preference(),on(self.desk.read(cx).prefs.save_chats)),cx));
        if batch.files==0{info=info.child(caption("No supported files here. Try a conversation export or the original Conversations folder.",cx));}
        if batch.rows.is_empty(){
            if batch.files>0&&batch.issues.is_empty()&&batch.database.is_none()&&batch.locked_mac==0{
                info=info.child(section("This export is empty. Choose another conversation or folder."));
            }
            info=info.child(self.legacy_picker(cx));
        }
        body=body.child(info);
        let query=state.browse.query(cx);
        let mut fresh=0;
        let mut changed=0;
        let mut selected=0;
        let mut known=0;
        let mut drafts=0;
        let mut visible=Vec::new();
        for (i,c)in batch.rows.iter().enumerate(){
            let status=local.classify(c,b);
            match status{Match::New=>fresh+=1,Match::Changed=>changed+=1,Match::Known=>known+=1}
            if draft(c){drafts+=1;}
            if b.selected.get(&c.id)==Some(&status){selected+=1;}
            let include=match state.filter{
                Filter::All=>true,Filter::New=>status==Match::New,
                Filter::Changed=>status==Match::Changed,Filter::Known=>status==Match::Known,
                Filter::Drafts=>draft(c),Filter::Issues=>false,
            };
            if include&&matches(c,&query){visible.push((i,status,c));}
        }
        if let Some(resume)=state.pending.get(&b.key){
            body=body.child(caption(format!("Paused import · {}. Resuming saves only the selection below.",resume.label()),cx));
        }
        if fresh+changed>0{
            let import=if state.pending.contains_key(&b.key){"Resume"}else{"Import"};
            let selected_here=visible.iter().filter(|(_,status,c)|b.selected.get(&c.id)==Some(status)).count();
            let visible_new=visible.iter().filter(|(_,status,_)|*status==Match::New).map(|(i,_,_)|*i).collect::<Vec<_>>();
            let filtered=state.filter!=Filter::All||!query.is_empty();
            let label=if filtered{format!("Only {} new here",number(visible_new.len()))}else{"New only".into()};
            let all_here=selected==visible_new.len()&&visible_new.iter().all(|i|b.selected.get(&batch.rows[*i].id)==Some(&Match::New));
            let import=if selected==0{import.to_owned()}else{format!("{import} {}",number(selected))};
            let controls=line().child(button("legacy-import",import).primary()
                .disabled(selected==0).on_click(cx.listener(|s,_,_,cx|s.import_selected(cx))))
                .when(!visible_new.is_empty()&&!all_here,
                    |line|line.child(button("legacy-select",label).on_click(cx.listener(move|s,_,_,cx|{
                    if let Some(b)=&mut s.legacy.batch{
                        b.selected=visible_new.iter().map(|&i|(b.inventory.rows[i].id.clone(),Match::New)).collect();
                    }
                    cx.notify();
                }))))
                .when(selected>0,|line|line.child(button("legacy-none","Clear selection").on_click(cx.listener(|s,_,_,cx|{
                    if let Some(b)=&mut s.legacy.batch{b.selected.clear();}
                    cx.notify();
                }))));
            let mut group=v_flex().gap_2();
            if filtered{
                group=group.child(section(format!("{} selected here · {} outside these results",number(selected_here),number(selected-selected_here))));
            }
            let hint=if selected==0{"Choose chats below to import them. Tools, cloud connections and file access stay inactive."}
                else{"Imported chats use local Ask. Earlier tools, cloud connections and file access stay inactive."};
            body=body.child(group.child(controls).child(caption(hint,cx)));
            if changed>0{body=body.child(caption("Changed chats share an ID with another version. Compare in Preview. Each version you select becomes a separate copy.",cx));}
            if batch.rows.iter().any(|c|b.occupied.contains(&c.id)&&!local.versions.contains_key(source(c).digest.as_str())){
                body=body.child(caption("If a matching local file is unreadable, choose Save copy to recover its chat separately.",cx));
            }
        }else if known>0{body=body.child(section("These chats are already here"));}
        let mut filters=line();
        for (i,(filter,label,n))in [
            (Filter::All,"All",batch.rows.len()),(Filter::New,"New",fresh),(Filter::Changed,"Changed",changed),
            (Filter::Known,"Saved",known),(Filter::Drafts,"Drafts",drafts),(Filter::Issues,"Skipped",batch.issues.len()),
        ].into_iter().enumerate(){
            if n>0||state.filter==filter{
                filters=filters.child(button(("legacy-filter",i),format!("{label} {}",number(n)))
                    .when_else(state.filter==filter,|x|x.primary(),|x|x.ghost()).aria_selected(state.filter==filter)
                    .on_click(cx.listener(move|s,_,_,cx|{
                        s.legacy.filter=filter;s.legacy.browse.reset();cx.notify();
                    })));
            }
        }
        if batch.rows.is_empty()&&batch.issues.is_empty(){return body;}
        if batch.rows.is_empty(){body=body.child(section(format!("Skipped {}",number(batch.issues.len()))));}
        else{body=body.child(filters);}
        let mut list=panel(cx);
        if state.filter==Filter::Issues||batch.rows.is_empty(){
            let issues=batch.issues.iter().filter(|item|item.source.to_lowercase().contains(&query)||item.detail.to_lowercase().contains(&query)).collect::<Vec<_>>();
            let (tools,page)=state.browse.page(&issues,self.narrow,cx);
            body=body.child(tools);
            for (n,item)in page.iter().enumerate(){
                if n>0{list=list.child(divider(cx));}
                list=list.child(v_flex().p_3().gap_1().child(section(item.source.clone())).child(caption(item.detail,cx)));
            }
            return body.when(!page.is_empty(),|v|v.child(list));
        }
        let (tools,page)=state.browse.page(&visible,self.narrow,cx);
        body=body.child(tools);
        for (n,&(i,status,c))in page.iter().enumerate(){
            if n>0{list=list.child(divider(cx));}
            let mut controls=line();
            if status==Match::Known{
                controls=controls.child(caption("Already here",cx));
            }else{controls=controls.child(toggle(c,status,b,local,cx));}
            controls=controls.child(button(("legacy-preview",i),"Preview").on_click(cx.listener(move|s,_,w,cx|s.inspect_legacy(Pick::Incoming(i),None,w,cx))));
            let name=middle(&c.title().replace(['\n','\r']," "),if self.narrow{36}else{76});
            let mut note=summary(c);
            let indices=&b.copies[&source(c).original];
            if indices.len()>1&&let Some(n)=indices.iter().position(|index|*index==i){
                note.push_str(&format!(" · Source {} of {}",n+1,indices.len()));
            }else if status==Match::Changed{note.push_str(if b.occupied.contains(&c.id){" · Unreadable local file"}else{" · Changed"});}
            list=list.child(row(name,note,controls,self.narrow,cx));
        }
        body.when(!page.is_empty(),|v|v.child(list))
    }
}

fn files(files:&[Attachment],cx:&App)->Div{
    let mut view=v_flex().gap_1();
    for file in files{
        let mut fields=vec![file.name.clone()];
        if !file.kind.is_empty(){fields.push(file.kind.clone());}
        if !file.detail.is_empty(){fields.push(file.detail.clone());}
        if file.truncated{fields.push("Truncated in source".into());}
        view=view.child(caption(fields.join(" · "),cx));
    }
    view
}
fn context(note:&Note)->String{
    let mut tags=Vec::new();
    if let Some(at)=note.at{tags.push(when(at));}
    if !note.route.is_empty(){tags.push(note.route.clone());}
    if !note.model.is_empty(){tags.push(note.model.clone());}
    if note.agent{tags.push(format!("Agent · {}",count(note.steps,"recorded step","recorded steps")));}
    tags.join(" · ")
}

impl Detail{
    fn conversation<'a>(&self,w:&'a Workspace,cx:&'a App)->Option<&'a Conversation>{
        match &self.pick{
            Pick::Incoming(i)=>w.legacy.batch.as_ref()?.inventory.rows.get(*i).map(AsRef::as_ref),
            Pick::Saved(id)=>w.desk.read(cx).chats.items.get(id).filter(|c|c.legacy.is_some()&&!c.deleting),
        }
    }
}
fn historic(c:&Conversation)->impl Iterator<Item=&Turn>{
    c.turns.iter().filter(|t|source(c).contains(&t.id))
}
fn compare(a:&Conversation,b:&Conversation)->(String,Option<usize>){
    let mut diff=Vec::new();
    if a.title!=b.title{diff.push("title".into());}
    if a.draft!=b.draft{diff.push("draft".into());}
    if source(a).summary!=source(b).summary{diff.push("summary".into());}
    let here=historic(a).collect::<Vec<_>>();
    let other=historic(b).collect::<Vec<_>>();
    let position=here.iter().zip(&other).position(|(t,u)|t.question!=u.question||t.answer!=u.answer);
    if let Some(n)=position{diff.push(format!("text from turn {}",number(n+1)));}
    if here.len()!=other.len(){diff.push(format!("{} vs {} turns",number(here.len()),number(other.len())));}
    if diff.is_empty()&&source(a).digest!=source(b).digest{diff.push("message details".into());}
    (diff.join(" · "),position.or_else(||(here.len()>other.len()).then_some(other.len())))
}

impl Workspace{
    fn jump_target(&self,cx:&App)->Option<usize>{
        self.legacy.jump.read(cx).value().trim().replace(',',"").parse::<usize>().ok()?.checked_sub(1)
    }
    pub(super) fn jump_legacy(&mut self,w:&mut Window,cx:&mut Context<Self>){
        if let Some(i)=self.jump_target(cx)
            &&let Some(c)=self.legacy.detail.as_ref().and_then(|d|d.conversation(self,cx))
            &&historic(c).nth(i).is_some(){
            self.set_legacy_turn(i,w,cx);
        }
    }
    fn set_legacy_turn(&mut self,i:usize,w:&mut Window,cx:&mut Context<Self>){
        if let Some(d)=&mut self.legacy.detail{d.turn=Some(i);}
        self.legacy.jump.update(cx,|v,cx|v.set_value("",w,cx));
        cx.notify();
    }

    fn leave_legacy_preview(&mut self,cx:&mut Context<Self>){
        if let Some(was)=self.legacy.detail.take(){self.scroll.set_offset(was.return_at);}
        cx.notify();
    }
    fn legacy_footer(&self,cx:&Context<Self>)->Div{
        line().child(button("legacy-back-end","Back to list").on_click(cx.listener(|s,_,_,cx|s.leave_legacy_preview(cx))))
            .child(button("legacy-top","Top").on_click(cx.listener(|s,_,_,cx|{s.legacy_top();cx.notify();})))
    }
    fn legacy_detail(&self,body:Div,detail:&Detail,local:&LocalCopies,cx:&Context<Self>)->Div{
        let back=button("legacy-back","Back").icon(Glyph::ArrowLeft).on_click(cx.listener(|s,_,_,cx|s.leave_legacy_preview(cx)));
        let batch=self.legacy.batch.as_ref();
        let mut actions=line().child(back);
        let Some(c)=detail.conversation(self,cx) else{return body.child(actions).child(caption("This chat is no longer available.",cx))};
        let record=source(c);
        let saved=local.versions.get(record.digest.as_str());
        if let Some(copy)=saved{actions=actions.child(opener(self,"legacy-go",copy,cx));}
        else if let Some(b)=batch{actions=actions.child(toggle(c,local.classify(c,b),b,local,cx));}
        let mut body=body.child(actions);
        let turns=historic(c).collect::<Vec<_>>();
        let query=self.legacy.browse.query(cx);
        let hits=if query.is_empty(){vec![]}else{
            turns.iter().enumerate().filter_map(|(i,t)|turn_matches(t,record,&query).then_some(i)).collect()
        };
        let index=detail.turn.or_else(||hits.first().copied()).unwrap_or_default().min(turns.len().saturating_sub(1));
        let mut variants=Vec::new();
        if let Some(b)=batch&&let Some(indices)=b.copies.get(&record.original){
            for (n,&i) in indices.iter().enumerate(){
                variants.push((("legacy-version",i),format!("Source {}",n+1),Pick::Incoming(i),b.inventory.rows[i].as_ref()));
            }
        }
        if let Some(others)=local.originals.get(record.original.as_str()){
            for (n,other)in others.iter().enumerate(){
                variants.push((("legacy-local",n),format!("Local {}",n+1),Pick::Saved(other.id.clone()),*other));
            }
        }
        if variants.len()>1{
            let mut versions=line();
            for (id,label,pick,_)in &variants{
                let active=detail.pick==*pick;
                let pick=pick.clone();
                versions=versions.child(button(*id,label.clone()).when_else(active,|v|v.primary(),|v|v.ghost()).aria_selected(active)
                    .on_click(cx.listener(move|s,_,w,cx|s.inspect_legacy(pick.clone(),Some(index),w,cx))));
            }
            body=body.child(versions);
            let peer=variants.iter().rev().filter(|(_,_,p,_)|*p!=detail.pick)
                .max_by_key(|(_,_,_,v)|(source(v).digest==record.digest,(source(v).imported==0)!=(record.imported==0)));
            if let Some((_,label,_,peer))=peer{
                let (difference,turn)=compare(c,peer);
                if !difference.is_empty(){
                    let mut note=line().child(caption(format!("Compared with {label} · {difference}"),cx).min_w_0().max_w_full());
                    if let Some(n)=turn.filter(|i|*i!=index){
                        note=note.child(button("legacy-difference","Show change").on_click(cx.listener(move|s,_,w,cx|{
                            s.set_legacy_turn(n,w,cx);
                            if let Some(d)=&mut s.legacy.detail{d.details=Some(false);}
                            s.legacy_top();
                        })));
                    }
                    body=body.child(note);
                }
            }
        }
        let prefix=format!("legacy-{}",c.id);
        let name=c.title();
        let heading=middle(&name.replace(['\r','\n']," "),if self.narrow{32}else{84});
        let expanded=detail.details.unwrap_or(!self.narrow&&hits.is_empty());
        let mut info=card(cx).child(section(heading.clone())).child(caption(summary(c),cx));
        let show=match (turns.is_empty(),expanded){
            (true,true)=>"Short title",(true,false)=>"Full title",(_,true)=>"Hide details",
            _ if draft(c)=>"Draft & details",_=>"Show details",
        };
        if !turns.is_empty()||heading!=name{
            info=info.child(line().child(button("legacy-more",show).on_click(cx.listener(move|s,_,_,cx|{
                if let Some(d)=&mut s.legacy.detail{d.details=Some(!expanded);}
                cx.notify();
            }))));
        }
        if expanded&&heading!=name{info=info.child(self.text_sections(&format!("{prefix}-name"),&name,cx));}
        if expanded||turns.is_empty(){
        let label=match record.format{Format::Recipe=>"Row reference",Format::Trace=>"Trace reference",_=>"Original ID"};
        let mut provenance=format!("{label} · {}",record.original);
        if !record.route.is_empty(){provenance.push_str(&format!(" · {}",record.route));}
        if !record.model.is_empty(){provenance.push_str(&format!(" · {}",record.model));}
        if let Some(v)=record.saving{provenance.push_str(&format!(" · Source saving {}",on(v)));}
        info=info.child(caption(provenance,cx));
        if record.imported!=0{
            info=info.child(caption(format!("Imported {}. Open Chat to see later replies.",when(record.imported)),cx));
        }
        if record.format==Format::Recipe{
            info=info.child(caption("Only exported question and answer pairs are available. The training export omits dates, chat IDs, attachments and drafts.",cx));
        }
        if record.format==Format::Trace{
            info=info.child(caption("Trace exports include the sent text and answer. Timestamps follow the export sequence.",cx));
        }
        if let Some(parent)=&record.continued{
            let linked=batch.and_then(|b|b.copies.get(&parent.id)).and_then(|v|v.first()).copied().map(Pick::Incoming)
                .or_else(||local.originals.get(parent.id.as_str())?.first().map(|c|Pick::Saved(c.id.clone())));
            info=info.child(caption(format!("Continued from {} · {}",parent.title,parent.id),cx));
            if let Some(pick)=linked{
                info=info.child(line().child(button("legacy-parent","View earlier chat")
                    .on_click(cx.listener(move|s,_,w,cx|s.inspect_legacy(pick.clone(),None,w,cx)))));
            }
        }
        if !record.summary.is_empty(){
            info=info.child(section("Earlier summary")).child(self.text_sections(&format!("{prefix}-summary"),&record.summary,cx));
            if let Some(n)=record.summarized{info=info.child(caption(format!("{} summarized in the original",count(n as usize,"turn","turns")),cx));}
        }
        if draft(c){
            info=info.child(divider(cx)).child(section(if record.imported==0{"Unsent draft"}else{"Current draft"}))
                .child(self.text_sections(&format!("{prefix}-draft"),&c.draft,cx))
                .child(files(&record.draft_files,cx));
        }
        if record.files()>0{info=info.child(caption("Only attachment descriptions are copied. Files stay in their original location.",cx));}
        }
        body=body.child(info);
        let long=self.narrow||c.draft.len()+record.summary.len()>1300;
        if turns.is_empty(){return body.when(long,|v|v.child(self.legacy_footer(cx)));}
        let t=turns[index];
        let choose=|n:usize|cx.listener(move|s,_,w,cx|s.set_legacy_turn(n,w,cx));
        let mut controls=line().child(section(format!("Turn {} of {}",number(index+1),number(turns.len()))).min_w_0().max_w_full());
        if turns.len()>1{
            controls=controls.child(button("legacy-first","First").disabled(index==0).on_click(choose(0)))
                .child(button("legacy-earlier","Earlier").disabled(index==0).on_click(choose(index.saturating_sub(1))))
                .child(button("legacy-later","Later").disabled(index+1>=turns.len()).on_click(choose(index+1)))
                .child(button("legacy-last","Last").disabled(index+1>=turns.len()).on_click(choose(turns.len()-1)));
        }
        let meta=&record.notes[&t.id];
        let mut turn=card(cx).child(controls);
        if turns.len()>8{
            let valid=self.jump_target(cx).is_some_and(|i|i<turns.len());
            let mut seek=line().child(Input::new(&self.legacy.jump).id("legacy-jump").text_align(TextAlign::Left)
                .aria_label("Turn number").small().w(rems(5.)))
                .child(button("legacy-jump-go","Go").disabled(!valid).on_click(cx.listener(|s,_,w,cx|s.jump_legacy(w,cx))));
            if !valid&&!self.legacy.jump.read(cx).value().is_empty(){
                seek=seek.child(caption(format!("Enter a number from 1 to {}.",number(turns.len())),cx).min_w_0().max_w_full());
            }
            turn=turn.child(seek);
        }
        if !hits.is_empty()&&turns.len()>1{
            let mut seek=line().child(caption(count(hits.len(),"matching turn","matching turns"),cx).min_w_0().max_w_full());
            if let Some(&n)=hits.iter().rev().find(|&&i|i<index){seek=seek.child(button("legacy-prev-hit","Previous match").on_click(choose(n)));}
            if let Some(&n)=hits.iter().find(|&&i|i>index){seek=seek.child(button("legacy-next-hit","Next match").on_click(choose(n)));}
            turn=turn.child(seek);
        }
        for (label,note,text)in [("You",&meta.user,&t.question),("Cloak",&meta.assistant,&t.answer)]{
            let Some(n)=note else{continue};
            let key=format!("legacy-{}-{label}",t.id);
            let tags=context(n);
            turn=turn.child(divider(cx)).child(section(label))
                .when(!tags.is_empty(),|v|v.child(caption(tags,cx)))
                .child(self.text_sections(&key,text,cx));
            if !n.rewritten.is_empty()&&n.rewritten!=*text{
                turn=turn.child(caption("Reworded in the original chat",cx))
                    .child(self.text_sections(&format!("{key}-rewrite"),&n.rewritten,cx));
            }
            if !n.files.is_empty(){turn=turn.child(files(&n.files,cx));}
        }
        if let Outcome::Failed(message)=&t.outcome{turn=turn.child(caption(message.clone(),cx));}
        if t.usage.prompt_tokens>0||t.usage.completion_tokens>0{
            let format_tokens=|n:u64|number(n as usize).replace(',',",\u{200b}");
            turn=turn.child(caption(format!("Reported tokens · {} in · {} out",format_tokens(t.usage.prompt_tokens),format_tokens(t.usage.completion_tokens)),cx));
        }
        body=body.child(turn);
        body.when(long||t.question.len()+t.answer.len()>1300,|v|v.child(self.legacy_footer(cx)))
    }
}
impl Turn{
    // New local replies can depend on imported text, but their own model
    // and timing are available. Only the original messages lack this data.
    pub fn from_export(&self)->bool{self.preferences.imported&&self.preferences.previous.is_none()}
}

impl Conversation{
    pub fn imported_details(&self,t:&Turn,cx:&App)->Div{
        let body=v_flex().w_full().gap_1().pb_2();
        let Some((record,pair))=self.legacy.as_deref().and_then(|r|r.notes.get(&t.id).map(|p|(r,p)))else{
            return body.child(caption("From an imported conversation. See the original for source details.",cx));
        };
        let mut tags=vec![record.format.label().to_owned()];
        for text in [&record.route,&record.model]{
            if !text.is_empty(){tags.push(text.clone());}
        }
        let mut body=body.child(section(tags.join(" · ")));
        let mut attached=false;
        for (label,note) in [("Question",&pair.user),("Reply",&pair.assistant)]{
            if let Some(n)=note{
                let detail=context(n);
                if !detail.is_empty(){body=body.child(caption(format!("{label} · {detail}"),cx));}
                if !n.files.is_empty(){attached=true;body=body.child(files(&n.files,cx));}
            }
        }
        if attached{body=body.child(caption("The export included attachment descriptions only.",cx));}
        if t.usage.prompt_tokens>0||t.usage.completion_tokens>0{
            body=body.child(caption(format!("Source usage · {} tokens in · {} out",number(t.usage.prompt_tokens as usize),number(t.usage.completion_tokens as usize)),cx));
        }
        body.child(caption(format!("Imported {} · Local Ask only",when(record.imported)),cx))
    }
}
