use super::*;
use crate::voice::Action as Suggestion;

impl Workspace{
    pub(super) fn voice_library(&self,notes:&[Note],cx:&Context<Self>)->Div{
        let v=&self.voice;
        let query=v.list.query(cx);
        let selected=|a:&Suggestion|{
            !query.is_empty()&&(a.text.to_lowercase().contains(&query)||a.quote.to_lowercase().contains(&query))
        };
        let tasks=notes.iter().flat_map(|n|n.summary.iter().flat_map(move|summary|summary.actions.iter().map(move|a|(n,a)))).collect::<Vec<_>>();
        let mut view=v_flex().w_full().min_w_0().gap_2().child(section("Saved transcripts"));
        if !tasks.is_empty()||v.group!=Group::All{
            let pending=tasks.iter().filter(|(_,a)|a.review==Decision::Pending).count();
            let kept=tasks.iter().filter(|(_,a)|a.review==Decision::Kept).count();
            let groups=[(Group::All,format!("Notes · {}",number(notes.len()))),(Group::Review,format!("Review · {}",number(pending))),
                (Group::Saved,format!("{} · {}",if self.narrow{"Saved"}else{"Saved tasks"},number(kept)))];
            view=view.child(h_flex().flex_row_dir(cx).flex_wrap().gap_1().children(groups.into_iter().enumerate().map(|(i,(group,label))|{
                button(("voice-group",i),label).ghost().selected(group==v.group).aria_selected(group==v.group)
                    .when(group==v.group,|b|b.icon(Glyph::Check).text_color(cx.theme().link))
                    .on_click(cx.listener(move|s,_,_,cx|{s.voice.group=group;s.voice.list.reset();cx.notify();}))
            })));
        }
        let mut list=panel(cx);
        if v.group!=Group::All{
            let decision=if v.group==Group::Review{Decision::Pending}else{Decision::Kept};
            let rows=tasks.into_iter().filter(|(n,a)|a.review==decision&&(query.is_empty()||selected(a)||n.title.to_lowercase().contains(&query))).collect::<Vec<_>>();
            if rows.is_empty()&&query.is_empty(){
                return view.child(caption(if decision==Decision::Pending{"No suggestions left to review."}else{"Save a suggested task to keep an Inbox copy."},cx))
                    .child(div().id("voice-search").anchor_scroll(self.reader_anchor()).child(search("record-filter",&v.list.field,"Filter results")));
            }
            let (tools,shown)=v.list.page(&rows,self.narrow,cx);
            view=view.child(tools.id("voice-search").anchor_scroll(self.reader_anchor()));
            for (i,(n,a)) in shown.iter().enumerate(){
                if i>0{list=list.child(divider(cx));}
                list=list.child(v_flex().min_w_0().p_3().gap_2()
                    .child(caption(brief(&n.title,if self.narrow{36}else{120}),cx)).child(self.voice_action(n,a,i,cx)));
            }
            return view.when(!shown.is_empty(),|v|v.child(list));
        }
        let all=notes.iter().filter(|n|n.matches(&query)).collect::<Vec<_>>();
        let (tools,shown)=v.list.page(&all,self.narrow,cx);
        for (i,n) in shown.iter().enumerate(){
            if i>0{list=list.child(divider(cx));}
            let excerpt=if !query.is_empty()&&n.transcript.to_lowercase().contains(&query){
                crate::file_view::excerpt(&n.transcript,&query,112)
            }else{brief(n.summary.as_ref().map_or(&n.transcript,|s|&s.text),112)};
            list=list.child(row(brief(&n.title,88),format!("{} · {excerpt}",n.when.with_timezone(&chrono::Local).format("%b %-d, %H:%M")),
                self.link(("open-voice-note",i),"Open",Area::Local.at("voice").detail(n.id.clone()),cx)
                    .accessibility_label(format!("Open {}",n.title)),self.narrow,cx));
        }
        view.child(tools.id("voice-search").anchor_scroll(self.reader_anchor())).when(!shown.is_empty(),|v|v.child(list))
    }

    pub(super) fn voice_action(&self,n:&Note,a:&Suggestion,i:usize,cx:&Context<Self>)->Div{
        let id=n.id.clone();
        let action=a.clone();
        let decision=if a.review==Decision::Hidden{Decision::Pending}else{Decision::Hidden};
        let decide=cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.change_files(cx,|data|data.review_voice(&id,&action,decision,None))));
        let mut row=h_flex().flex_row_dir(cx).gap_2().flex_wrap();
        let mut body=v_flex().min_w_0().w_full().gap_1().child(section(a.text.clone()));
        if a.review==Decision::Hidden{
            return body.child(caption("Dismissed",cx)).child(row.child(button(("show-action",i),"Restore").ghost().on_click(decide)));
        }
        let quoted=!a.quote.is_empty()&&n.transcript.contains(&a.quote);
        if quoted{
            body=body.child(caption(format!("“{}”",brief(&a.quote,if self.narrow{96}else{400})),cx));
        }else{body=body.child(caption("This quote is unavailable.",cx));}
        if a.review==Decision::Pending{
            let (id,action)=(n.id.clone(),a.clone());
            row=row.child(button(("keep-action",i),"Review task").disabled(!quoted)
                .on_click(cx.listener(move|s,_,w,cx|s.keep_task(&id,&action,w,cx))))
                .child(button(("hide-action",i),"Dismiss").ghost().on_click(decide));
        }else if let Some(key)=a.inbox{
            if self.desk.read(cx).files.data.inbox.iter().any(|n|n.id==key){
                row=row.child(self.link(("kept-action",i),"Open in Inbox",Area::Local.at("inbox").detail(key.to_string()),cx));
            }else{body=body.child(caption("The separate Inbox copy was removed.",cx));}
        }else{row=row.child(self.link(("kept-action",i),"Open Inbox",Area::Local.at("inbox"),cx));}
        if quoted{
            let (id,quote)=(n.id.clone(),a.quote.clone());
            row=row.child(button(("quote-action",i),"Find quote").ghost()
                .on_click(cx.listener(move|s,_,w,cx|s.quote_in_voice(&id,&quote,w,cx))));
        }
        body.child(row)
    }

    fn keep_task(&self,id:&str,action:&Suggestion,w:&mut Window,cx:&mut Context<Self>){
        let (id,action)=(id.to_string(),action.clone());
        let desk=self.desk.clone();
        let input=cx.new(|cx|TextareaState::new(w,cx).default_value(action.text.clone()));
        let first=Cell::new(true);
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){input.update(cx,|f,cx|f.focus(w,cx));}
            let stale=desk.read(cx).files.data.voice_note(&id).and_then(|n|n.summary.as_ref())
                .is_none_or(|summary|!summary.actions.contains(&action));
            let text=input.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" ");
            let long=text.chars().count()>200||action.quote.chars().count()>64_000;
            let hint=if stale{"This task changed. Reopen it to review."}
                else if long{"Use a title up to 200 characters and a quote up to 64,000."}
                else if w.viewport_size().height<w.rem_size()*23.{"Copies to Inbox. No reminder."}
                else{"Saves a separate copy of the task and its source quote. Nothing is sent or scheduled."};
            let (id,desk,action)=(id.clone(),desk.clone(),action.clone());
            let room=editor::editor_room(w);
            let title=(w.rem_size()*4.6).min(room*0.45);
            dialog.title(dialog_heading(compact_label(w,"Review suggested task","Task"))).p(px(14.)).w((w.viewport_size().width-px(22.)).min(px(600.)))
                .child(v_flex().w_full().min_w_0().gap_1()
                    .child(Textarea::new(&input).h(title).accessibility_id("voice-task-title").text_align(TextAlign::Left).aria_label("Task title"))
                    .child(sheet("voice-task",w).max_h(room-title-w.rem_size()*0.5).child(v_flex().w_full().min_w_0().gap_2()
                        .child(caption(hint,cx)).child(divider(cx))
                        .child(div().text_sm().child(gpui_kit::base::SelectableText::new("task-source",action.quote.clone()))))))
                .child(h_flex().flex_row_dir(cx).flex_wrap().gap_2()
                    .child(button("back-action","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("save-action",compact_label(w,"Save to Inbox","Save")).primary().disabled(stale||long||text.is_empty())
                        .on_click(move|_,w,cx|{
                            desk.update(cx,|d,cx|d.change_files(cx,|data|data.review_voice(&id,&action,Decision::Kept,Some(text.clone()))));
                            w.close_dialog(cx);
                        })))
        });
    }
}
