use crate::{Desk,Workspace,checks::{Event,Recipe,Plan,command_line,javascript},chat::{Conversation,Mode,Turn},project::{Review,ReviewState},ui::*};
use gpui_kit::component::checkbox::Checkbox;
use std::{cell::Cell,rc::Rc};

impl Desk {
    fn begin_check(&mut self,id:String,turn:String,plan:Plan,cx:&mut Context<Self>) {
        if self.check.is_some(){return;}
        let Some(chat)=self.chats.items.get(&id).filter(|c|c.mode==Mode::Agent && !c.running() && !c.committing() && !c.deleting) else {return;};
        let Some(project)=chat.project.as_ref().filter(|p|p.attached() && !p.read_only) else {return;};
        let Some(review)=chat.turns.iter().find(|t|t.id==turn).and_then(|t|t.review.as_ref()) else {return;};
        if review.state!=ReviewState::Proposed || review.digest(project,false)!=plan.binding {return;}
        let operation=review.operation.clone();
        let (active,events)=plan.start(turn.clone());
        self.check=Some(active);
        cx.notify();
        cx.spawn(async move |weak,cx| {
            while let Ok(event)=events.recv().await {
                let finished=matches!(event,Event::Finished(_));
                let _=weak.update(cx,|d,cx|{
                    let Some(active)=d.check.as_mut().filter(|c|c.turn==turn) else {return;};
                    match event {
                        Event::Activity(step)=>if !active.stopping {active.step=step;},
                        Event::Finished(mut report)=>{
                            if active.stopping {report.outcome=crate::checks::Outcome::Stopped;}
                            d.check=None;
                            d.edit_chat(&id,false,cx,|c|{
                                c.modified_turn=c.turns.iter().position(|t|t.id==turn);
                                if let Some(t)=c.turns.iter_mut().find(|t|t.id==turn) {
                                    if let Some(group)=t.reviews_mut().find(|r|r.operation==operation){group.report=Some(report);}
                                }
                            });
                        }
                    }
                    cx.notify();
                });
                if finished {return;}
            }
            let _=weak.update(cx,|d,cx|{
                if d.check.as_ref().is_some_and(|a|a.turn==turn){
                    d.check=None;
                    d.warning=Some("The Linux connection closed before a result arrived.".into());
                    cx.notify();
                }
            });
        }).detach();
    }

    pub fn stop_check(&mut self,cx:&mut Context<Self>) {
        if let Some(active)=&mut self.check {active.cancel();cx.notify();}
    }
}

impl Workspace {
    pub fn check_panel(&self,chat:&Conversation,t:&Turn,r:&Review,ready:bool,files_changed:bool,cx:&Context<Self>)->Div {
        let mut panel=v_flex().w_full().gap_2();
        let line=||if self.narrow {v_flex().w_full().items_start().gap_1()}else{h_flex().w_full().gap_2()};
        let detail=|value:String|caption(value,cx).min_w_0().when_else(self.narrow,|c|c.w_full(),|c|c.flex_1());
        let active=self.desk.read(cx).check.as_ref();
        let current=t.review.as_ref().is_some_and(|last|last.operation==r.operation);
        if let Some(job)=active.filter(|a|a.turn==t.id&&current) {
            return panel.child(line()
                .child(LiveRegion::new(format!("checking.{}",t.id),job.step.clone()).text_sm().min_w_0().when_else(self.narrow,|c|c.w_full(),|c|c.flex_1()))
                .child(button(format!("stop-check.{}",t.id),"Stop check").disabled(job.stopping)
                    .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.stop_check(cx))))));
        }
        let proposed=r.state==ReviewState::Proposed;
        if let Some(report)=&r.report {
            let stale=files_changed||report.sources_changed || chat.project.as_ref().is_none_or(|p|!p.attached() || r.digest(p,false)!=report.binding)
                || !matches!(r.state,ReviewState::Proposed|ReviewState::Saved);
            let label=if stale {"Previous check · Selection, files or access changed".into()}else{report.label()};
            let target=r.operation.clone();
            let key=if current{&t.id}else{&target};
            panel=panel.child(line()
                .child(detail(label))
                .child(button(format!("check-details.{key}"),"Report").icon(Glyph::FileText).ghost()
                    .on_click(cx.listener(move|s,_,w,cx|{
                        let Some(report)=s.desk.read(cx).chats.items.get(&s.chat.id).and_then(|c|c.turns.iter().flat_map(Turn::reviews).find(|r|r.operation==target))
                            .and_then(|r|r.report.as_ref()) else {return;};
                        s.read_text(if stale{"Previous Linux check"}else{"Linux check"}.into(),report.text(),w,cx);
                    }))));
        }
        if proposed && r.changes.iter().any(|c|c.selected && c.after.is_some()) {
            let turn=t.id.clone();
            panel=panel.child(line()
                .child(button(format!("checks.{turn}"),if r.report.is_some(){"Run again"}else{"Run checks"}).icon(Glyph::Terminal)
                    .disabled(!ready || active.is_some()).on_click(cx.listener(move|s,_,w,cx|s.check_dialog(&turn,w,cx))))
                .child(detail(if active.is_some(){"Another check is running"}else if r.report.is_none(){"Not run · Optional, isolated Linux"}else{"Runs in isolated Linux"}.into())));
        }
        panel
    }

    fn check_dialog(&self,turn:&str,w:&mut Window,cx:&mut Context<Self>) {
        let desk=self.desk.clone();
        let id=self.chat.id.clone();
        let target=turn.to_owned();
        let Some(chat)=desk.read(cx).chats.items.get(&id) else {return;};
        let Some(review)=chat.turns.iter().find(|t|t.id==target).and_then(|t|t.review.as_ref()) else{return;};
        let Some(project)=chat.project.as_ref() else{return;};
        let binding=review.digest(project,false);
        let scripts=review.changes.iter().any(|c|c.selected && c.after.is_some() && javascript(c.destination.as_ref().unwrap_or(&c.path)));
        let compare=Rc::new(Cell::new(review.changes.iter().any(|c|c.selected && c.before.is_some())));
        let last=review.report.as_ref().filter(|r|r.binding==binding);
        let initial=last.map(|r|r.recipe).unwrap_or(if scripts {Recipe::Javascript}else{Recipe::Find});
        let recipe=Rc::new(Cell::new(initial));
        let term=last.filter(|r|r.recipe==Recipe::Find).and_then(|r|r.argv.get(3)).cloned().unwrap_or_default();
        let field=cx.new(|cx|InputState::new(w,cx).placeholder("Text to look for").default_value(term));
        w.open_dialog(cx,move |dialog,w,cx|{
            let Some(chat)=desk.read(cx).chats.items.get(&id) else {return dialog.title(dialog_heading("Conversation closed"));};
            let Some(project)=chat.project.as_ref() else {return dialog.title(dialog_heading("Folder disconnected"));};
            let Some(review)=chat.turns.iter().find(|t|t.id==target).and_then(|t|t.review.as_ref()) else{return dialog.title(dialog_heading("Review closed"));};
            if review.state!=ReviewState::Proposed || review.digest(project,false)!=binding || chat.mode!=Mode::Agent || !project.attached() {
                return dialog.title(dialog_heading("Review changed")).child(caption("Reopen Run checks to confirm your new selection.",cx));
            }
            let term=field.read(cx).value().to_string();
            let choice=recipe.get();
            let plan=Plan::new(review,project,choice,&term,compare.get());
            let mut content=v_flex().w_full().gap_2()
                .child(caption("Temporary copies on this device. No network. Nothing is written back.",cx))
                .child(h_flex().flex_wrap().gap_1().children([Recipe::Find,Recipe::Words,Recipe::Hashes,Recipe::Javascript,Recipe::Script].into_iter().filter(|c|scripts || !c.node()).map(|item|{
                    let menu=recipe.clone();
                    button(item.label(),item.label()).when(choice==item,|b|b.primary()).on_click(move|_,w,_|{menu.set(item);w.refresh();})
                })))
                .when(choice==Recipe::Find,|v|v.child(Input::new(&field).aria_label("Find text").cleanable(true)))
                .when(choice==Recipe::Script,|v|v.child(caption("This runs the selected script with Node.js for up to 20 seconds. Review the code first.",cx)))
                ;
            let enabled=compare.clone();
            if review.changes.iter().any(|c|c.selected && c.before.is_some() && (!choice.node() || javascript(&c.path))) {
                content=content.child(Checkbox::new("compare-original").label("Also check the original files").checked(plan.compare)
                    .on_click(move|value,w,_|{enabled.set(*value);w.refresh();}));
            }
            if plan.compare && plan.original!=plan.candidate {
                content=content.child(section("Original command")).child(div().text_sm().child(command_line(&plan.original)));
            }
            content=content.child(section(if plan.compare && plan.original==plan.candidate {"Command for both versions"}else{"Proposed command"}))
                .child(div().text_sm().p_2().bg(cx.theme().sidebar).rounded(px(6.)).child(command_line(&plan.candidate)))
                .child(section("Files to copy"))
                .children(plan.names().into_iter().map(|name|caption(name,cx)))
                .child(caption("Up to 768 MB of memory and two CPU cores per run. Each machine is discarded after use.",cx));
            let can_run=(choice!=Recipe::Find || !term.is_empty()) && desk.read(cx).check.is_none() && !chat.running() && !chat.committing();
            let submit=desk.clone();
            let key=id.clone();
            let turn=target.clone();
            let job=std::cell::RefCell::new(Some(plan));
            dialog.title(dialog_heading(if w.viewport_size().width<w.rem_size()*18. {"Run in Linux?"}else{"Run in isolated Linux?"})).w((w.viewport_size().width-px(22.)).min(px(535.))).p(px(15.))
                .child(div().id("check-review").max_h((w.viewport_size().height*0.58).min((w.viewport_size().height-w.rem_size()*7.4).max(px(100.)))).overflow_y_scroll().child(content))
                .child(h_flex().justify_end().flex_wrap().gap_2()
                    .child(button("cancel-check","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("approve-check","Run").primary().disabled(!can_run).on_click(move|_,w,cx|{
                        let Some(plan)=job.take() else{return;};
                        w.close_dialog(cx);
                        submit.update(cx,|d,cx|d.begin_check(key.clone(),turn.clone(),plan,cx));
                    })))
        });
    }
}
