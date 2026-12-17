use crate::{Area,Workspace,taskmarket::{Brief,Deliverable,network},ui::*};
use chrono::{Local,Utc};
use cloak_core::{SecurityProfile,taskmarket::{self as tm,TaskCheckSpec as Rule,RichTaskSummary as Item}};
use gpui_kit::component::{input::{Textarea,TextareaState},switch::Switch};
use std::sync::Arc;

pub fn dollars(amount:u64)->String{
    let mut text=String::from("$");
    text.push_str(&number((amount/1_000_000) as usize));
    let cents=format!("{:06}",amount%1_000_000);
    let decimal=cents.trim_end_matches('0');
    if !decimal.is_empty(){text.push('.');text.push_str(decimal);if decimal.len()==1{text.push('0');}}
    text
}
pub fn reference(t:&Item)->String{
    t.reference_code.as_deref().filter(|s|!s.trim().is_empty()).map(|s|middle(s,16))
        .unwrap_or_else(||middle(&t.id,13))
}
pub fn task_name(t:&Item)->String{
    if t.title.trim().is_empty()||t.title==t.id {reference(t)}else{t.title.clone()}
}
fn reward(t:&Item)->String{
    if t.net_reward_unknown{format!("{} gross · Net unknown",dollars(t.reward_micro_usd))}
    else{format!("{} net",dollars(t.net_reward_micro_usd))}
}
fn summary(t:&Item)->String{
    format!("{} · {} · {}",reward(t),t.mode.as_deref().unwrap_or("Task"),t.status.as_deref().unwrap_or("Status unavailable"))
}
fn check(rule:&Rule)->String{
    match rule{
        Rule::JsonValid=>"Valid JSON".into(),
        Rule::JsonRequiredKeys{keys}=>format!("Required keys · {}",keys.join(", ")),
        Rule::CsvNormalized{expected_headers,min_rows,max_rows}=>format!("CSV · {} · {} to {} rows",expected_headers.join(", "),min_rows.unwrap_or_default(),max_rows.map_or("any".into(),|v|v.to_string())),
        Rule::RowCountRange{min_rows,max_rows}=>format!("{min_rows} to {max_rows} rows"),
        Rule::FileSizeBounds{min_bytes,max_bytes}=>format!("{min_bytes} to {max_bytes} bytes"),
        Rule::NonEmptyText=>"Non-empty text".into(),
        Rule::CommandCheck{..}=>"An external command is requested. Cloak won’t run it.".into(),
    }
}

impl Workspace{
    pub fn task_link(&self,context:&Arc<Brief>,cx:&Context<Self>)->Div{
        let t=context.clone();
        let mut text=h_flex().flex_wrap().gap_2().items_center().justify_between().w_full()
            .child(section("Isolated local chat"))
            .child(button("back-to-task","Task brief").icon(chevron(false,cx))
                .on_click(cx.listener(move|s,_,w,cx|s.show_brief(t.clone(),w,cx))));
        if !self.short&&!self.narrow{text=text.child(caption(format!("{} · Profile, projects, memory and search are off.",brief(&task_name(&context.task.summary),38)),cx));}
        text
    }

    pub fn task_market(&self,cx:&Context<Self>)->Div{
        let state=&self.work.tasks;
        let online=self.desk.read(cx).prefs.effective()==SecurityProfile::PrivateCloud;
        let busy=self.work.busy();
        let mut body=stack().child(h_flex().items_center().gap_2().child(brand("taskmarket",26.,cx)).child(title("Taskmarket")));
        let saved=matches!(self.route.detail.as_deref(),Some("saved"));
        let working=matches!(self.route.detail.as_deref(),Some("open"));
        let request=self.route.detail.as_ref().is_some_and(|s|s.starts_with("request-"));
        let home=Area::Work.at("taskmarket");
        let selected=|b:Button,current|if current{b.primary()}else{b.ghost()};
        let tabs=h_flex().gap_2().flex_wrap()
            .child(selected(self.link("market-browse","Earn",home.clone(),cx),!saved&&!request&&!working))
            .child(selected(button("market-request","Request").on_click(cx.listener(|s,_,w,cx|{
                if let Some(key)=s.work.requests.recent.clone(){s.go(Area::Work.at("taskmarket").detail(key),w,cx);}
                else{s.open_request(None,w,cx);}
            })),request))
            .child(selected(self.link("market-saved","Saved",home.clone().detail("saved"),cx),saved))
            .when(working||!self.work.requests.forms.is_empty()||!state.details.is_empty(),|v|v.child(selected(self.link("market-working","This window",home.detail("open"),cx),working)));
        body=body.child(tabs);
        if saved{return body.child(self.saved_market(cx));}
        if working{return body.child(self.open_market(cx));}
        if let Some(key)=&self.route.detail{
            if request{return body.child(self.request_view(key,cx));}
            body=body.child(h_flex().child(self.link("market-back","All tasks",Area::Work.at("taskmarket"),cx).ghost().icon(chevron(false,cx))));
            if let Some(item)=state.details.get(key){body=body.child(self.brief_detail(item,cx));}
            else{body=body.child(caption("This brief is no longer open. Choose the task again.",cx));}
            return body;
        }
        body=body.child(caption("Inspect public work without claiming it. A search sends your query and filters to Taskmarket.",cx));
        let mut networks=h_flex().flex_wrap().gap_2();
        for (i,n) in tm::TASKMARKET_NETWORKS.iter().enumerate(){
            networks=networks.child(button(("market-chain",i),n.display_name).when_else(n.chain_id==state.chain,|b|b.primary(),|b|b.ghost())
                .on_click(cx.listener(move|s,_,w,cx|{
                    if s.work.tasks.chain!=n.chain_id{
                        s.work.tasks.chain=n.chain_id;
                        s.market_filter(w,cx);
                    }
                })));
        }
        let mut controls=h_flex().gap_2().items_center().flex_wrap();
        for (i,(name,mode)) in [("All modes",None),("Claim",Some("claim")),("Bounty",Some("bounty")),("Pitch",Some("pitch")),("Auction",Some("auction"))].into_iter().enumerate(){
            controls=controls.child(button(("task-kind",i),name).when(state.mode==mode,|b|b.icon(Glyph::Check))
                .on_click(cx.listener(move|s,_,w,cx|{
                    if s.work.tasks.mode!=mode{s.work.tasks.mode=mode;s.market_filter(w,cx);}
                })));
        }
        controls=controls.child(h_flex().gap_2().child(Switch::new("tasks-open").small().checked(state.open).accessibility_label("Open only")
            .on_change(cx.listener(|s,&open,w,cx|{s.work.tasks.open=open;s.market_filter(w,cx);}))).child(caption("Open only",cx)));
        let actions=h_flex().gap_2().flex_wrap()
            .child(button("find-tasks",if state.last.is_none()&&state.search.read(cx).value().is_empty(){"Browse tasks"}else{"Search"}).primary().disabled(!online)
                .on_click(cx.listener(|s,_,w,cx|s.search_tasks(w,cx))))
            .when(online&&state.last.is_some(),|v|v.child(tool("repeat-tasks",Glyph::RefreshCw,"Refresh the last search")
                .on_click(cx.listener(|s,_,w,cx|if let Some(f)=s.work.tasks.last.clone(){s.load_tasks(f,w,cx);}))));
        let line=if self.narrow{v_flex()}else{h_flex()};
        body=body.child(panel(cx).p_4().gap_3().child(networks)
            .child(line.gap_2().min_w_0().child(div().min_w_0().when(!self.narrow,|v|v.flex_1()).child(self.page_search("task-query",&state.search,"Task or link"))).child(actions)).child(controls));
        if !online{
            body=body.child(panel(cx).child(row("Live search off","Allow cloud to contact the public market. Open briefs remain available locally.",
                self.link("market-profile","General",Area::Settings.home(),cx),self.narrow,cx)));
        }else if busy{
            body=body.child(h_flex().flex_wrap().gap_2().child(caption(state.fetching.as_deref().unwrap_or("Loading…").to_owned(),cx))
                .child(button("stop-search","Cancel").on_click(cx.listener(|s,_,_,cx|{s.work.stop();cx.notify();}))));
        }else if let Some(error)=&state.error{body=body.child(caption(error.clone(),cx).text_color(cx.theme().danger));}
        if let Some(dt)=state.loaded{
            let q=state.last.as_ref().and_then(|f|f.q.as_ref()).map_or(String::new(),|q|format!(" for “{}”",brief(q,42)));
            body=body.child(section(format!("{}{} · {}",count(state.rows.len(),"task","tasks"),q,dt.with_timezone(&Local).format("%H:%M"))));
            if state.rows.is_empty(){body=body.child(caption("No matching tasks. Try another mode or a shorter search.",cx));}
            else{body=body.child(self.task_list(cx));}
            if let Some(cursor)=&state.cursor&&let Some(mut filter)=state.last.clone()&&online{
                filter.cursor=Some(cursor.clone());
                body=body.child(h_flex().child(button("more-tasks","Load more").disabled(busy)
                    .on_click(cx.listener(move|s,_,w,cx|s.load_tasks(filter.clone(),w,cx)))));
            }
        }else if state.last.is_none()&&!busy&&online{
            body=body.child(panel(cx).child(row("Highlighted task","Open a public brief selected by Cloak.",
                button("highlighted-task","Inspect").on_click(cx.listener(|s,_,w,cx|{
                    if let Some((base,id))=tm::task_link_target(tm::HIGHLIGHTED_TASK_LINKS[0]){s.task_by_id(base,id,None,w,cx);}
                })),self.narrow,cx)));
        }
        body
    }
    fn market_filter(&mut self,w:&mut Window,cx:&mut Context<Self>){
        self.work.stop();
        let t=&mut self.work.tasks;
        let prior=t.last.take();
        t.loaded=None;t.rows=Arc::default();t.cursor=None;t.error=None;
        if let Some(last)=prior&&last.chain_id.is_some_and(|old|tm::canonical_base_url_for_chain(old)==tm::canonical_base_url_for_chain(t.chain))&&self.desk.read(cx).prefs.effective()==SecurityProfile::PrivateCloud{
            let mut next=t.filter(cx);
            next.q=last.q;
            self.load_tasks(next,w,cx);
        }
        cx.notify();
    }
fn task_list(&self,cx:&Context<Self>)->Div{
        let rows=self.work.tasks.rows.clone();
        let n=rows.len();
        let width=self.narrow;
        let h=if width{9.2}else{4.55};
        let weak=cx.weak_entity();
        let chain=self.work.tasks.chain;
        let identity=self.work.tasks.generation;
        let live=self.desk.read(cx).prefs.effective()==SecurityProfile::PrivateCloud;
        panel(cx).overflow_hidden().child(uniform_list(format!("tasks-{chain}-{identity}"),n,move|range,_,cx|{
            range.map(|i|{
                let t=&rows[i];
                let id=t.id.clone();
                let target=weak.clone();
                let title=task_name(t);
                let code=reference(t);
                let mut text=if width{code}else{format!("{code} · {}",summary(t))};
                if !t.eligibility.eligible{text.push_str(" · Restrictions");}
                if t.brief_safety.flagged{text.push_str(" · Review carefully");}
                let view=if width{v_flex().items_start()}else{h_flex().items_center()};
                view.w_full().min_w_0().h(rems(h)).overflow_hidden().gap_1().px_3().py_1().justify_center().border_b_1().border_color(cx.theme().border)
                    .child(v_flex().min_w_0().when_else(width,|v|v.w_full(),|v|v.flex_1()).gap_1()
                        .child(section(title.clone()).truncate())
                        .when(width,|v|v.child(caption(if t.net_reward_unknown{
                            format!("{}\nGross · Net unknown",dollars(t.reward_micro_usd))
                        }else{format!("{}\nNet reward",dollars(t.net_reward_micro_usd))},cx).text_color(cx.theme().foreground)))
                        .child(caption(text,cx).truncate()))
                    .child(button(("task-row",i),if t.brief_safety.flagged{"Review"}else{"Inspect"}).flex_shrink_0()
                        .tooltip(title).disabled(!live)
                        .on_click(move|_,w,cx|{let _=target.update(cx,|s,cx|s.task_by_id(tm::canonical_base_url_for_chain(chain),id.clone(),Some(chain),w,cx));}))
            }).collect()
        }).w_full().h(rems(h*n.min(7) as f32)).flex_shrink_0())
    }
fn brief_detail(&self,item:&Arc<Brief>,cx:&Context<Self>)->Div{
        let task=&item.task;
        let t=&task.summary;
        let link=t.settlement.web_url.clone();
        let chat=item.clone();
        let attach=item.clone();
        let keep=item.clone();
        let draft=self.desk.read(cx).chats.items.values().filter(|c|matches!(&c.origin,Some(crate::chat::Origin::Task(b)) if b.key==item.key)&&!c.deleting).max_by_key(|c|c.updated);
        let mut actions=h_flex().flex_wrap().gap_2();
        if let Some(draft)=draft{
            actions=actions.child(self.link("resume-inspection","Resume chat",Area::Chat.at(&draft.id),cx).primary());
        }
        actions=actions.child(button("inspect-task",if draft.is_some(){"New isolated chat"}else{"Inspect in local chat"})
            .when(draft.is_none(),|b|b.primary()).on_click(cx.listener(move|s,_,w,cx|s.task_chat(chat.clone(),w,cx))))
            .child(button("check-task","Check a draft").on_click(cx.listener(move|s,_,w,cx|s.edit_delivery(&attach.key,String::new(),w,cx))))
            .child(button("save-brief","Save copy").on_click(cx.listener(move|s,_,_,cx|{
                let text=s.work.tasks.writing.get(&keep.key).map(|e|e.field.read(cx).value().to_string()).unwrap_or_default();
                s.keep_work(crate::workbench::Document::Delivery(keep.clone(),text),cx);
            })))
            .child(button("task-link","Copy link").icon(Glyph::Copy).on_click(cx.listener(move|s,_,_,cx|{
                copy(link.clone(),cx);s.notice("Task link copied",cx);
            })));
        let mut body=stack().child(section(task_name(t))).child(caption(format!("{} · {} · {} · Read {}",network(item.chain),reference(t),summary(t),item.opened.with_timezone(&Local).format("%b %-d, %H:%M")),cx)).child(actions);
        if let Some(editor)=self.work.tasks.writing.get(&item.key){body=body.child(self.delivery_panel(item,editor,cx));}
        let mut info=panel(cx).p_4().gap_2().child(section("Task terms"))
            .child(caption(format!("ID · {}\nGross reward {} · {} · {}",t.id,dollars(t.reward_micro_usd),reward(t),count(t.submission_count as usize,"submission","submissions")),cx));
        if let Some(who)=t.settlement.requester_display_name.as_ref().or(t.settlement.requester.as_ref()){
            info=info.child(caption(format!("Requester · {who}"),cx));
        }
        if let Some(expiry)=t.expiry_remaining_secs.and_then(chrono::Duration::try_seconds).and_then(|delta|item.opened.checked_add_signed(delta)){
            let status=if expiry<=Utc::now(){"Expired"}else{"Deadline"};
            info=info.child(caption(format!("{status} · {}",expiry.with_timezone(&Local).format("%b %-d %Y, %H:%M %Z")),cx));
        }
        if let Some(terms)=t.settlement.review_window_secs{
            info=info.child(caption(format!("Review window · {} min",terms/60),cx));
        }
        if !t.tags.is_empty(){info=info.child(caption(t.tags.join(" · "),cx));}
        if !t.eligibility.reasons.is_empty(){info=info.child(section("Restrictions")).child(caption(t.eligibility.reasons.join("\n"),cx));}
        if t.brief_safety.flagged{info=info.child(section("Review the wording carefully")).child(caption(t.brief_safety.reasons.join("\n"),cx));}
        body=body.child(self.stage_actions(item,cx)).child(info).child(caption("Opening a task or starting a chat leaves it unclaimed. Your local draft stays on this device.",cx));
        if !task.checks.is_empty(){
            body=body.child(section("Requested checks")).child(caption(task.checks.iter().map(check).collect::<Vec<_>>().join("\n"),cx));
        }
        if let Some(metric)=&task.metric_description{body=body.child(section("Requested outcome")).child(caption(format!("{metric} {}",task.metric_target.as_deref().unwrap_or("")),cx));}
        body.child(section("Public brief")).child(panel(cx).p_4().child(self.text_sections(&item.key,&task.description,cx)))
    }

    pub fn edit_delivery(&mut self,key:&str,initial:String,w:&mut Window,cx:&mut Context<Self>){
        let entry=self.work.tasks.writing.entry(key.to_string()).or_insert_with(||{
            let field=cx.new(|cx|TextareaState::new(w,cx).auto_grow(4,12).placeholder("Paste or write the deliverable here").default_value(initial));
            let id=key.to_owned();
            cx.subscribe(&field,move|s,_,event,cx|if matches!(event,InputEvent::Change){
                if let Some(entry)=s.work.tasks.writing.get_mut(&id){entry.report=None;entry.job=None;}
                cx.notify();
            }).detach();
            Deliverable{field,report:None,job:None}
        });
        entry.field.update(cx,|i,cx|i.focus(w,cx));
        self.scroll.set_offset(point(px(0.),px(0.)));
        cx.notify();
    }
    fn delivery_panel(&self,item:&Brief,editor:&Deliverable,cx:&Context<Self>)->Div{
        let key=item.key.clone();
        let field=editor.field.clone();
        let rules=item.task.checks.clone();
        let save=field.clone();
        let count=field.read(cx).value().len();
        let mut panel=panel(cx).p_4().gap_2().child(section("Local deliverable"))
            .child(caption("Compare your draft with the brief. Save a copy to keep it after you close this window. No commands or uploads run.",cx))
            .child(Textarea::new(&field).accessibility_id("deliverable").aria_label("Deliverable"))
            .child(h_flex().flex_wrap().gap_2().child(button("run-delivery",if editor.job.is_some(){"Checking…"}else{"Check text"}).primary().disabled(count==0||editor.job.is_some())
                .on_click(cx.listener(move|s,_,_,cx|{
                    if let Some(draft)=s.work.tasks.writing.get_mut(&key){
                        let text=draft.field.read(cx).value().to_string();
                        let key=key.clone();
                        let rules=rules.clone();
                        draft.job=Some(cx.spawn(async move|weak,cx|{
                            let check=smol::unblock(move||crate::staging::Inspection::new(text.as_bytes(),&rules)).await;
                            let _=weak.update(cx,|s,cx|if let Some(d)=s.work.tasks.writing.get_mut(&key){
                                d.job=None;d.report=Some(check);cx.notify();
                            });
                        }));
                        cx.notify();
                    }
                }))).child(button("copy-delivery","Copy draft").disabled(count==0).on_click(cx.listener(move|s,_,_,cx|{
                    copy(field.read(cx).value().to_string(),cx);s.notice("Draft copied",cx);
                }))).child(button("save-delivery","Export…").disabled(count==0).on_click(cx.listener(move|s,_,_,cx|{
                    s.export_work("Deliverable.txt".into(),Arc::new(save.read(cx).value().as_bytes().to_vec()),cx);
                }))).child(caption(format!("{} bytes",number(count)),cx)));
        if let Some(report)=&editor.report{panel=panel.child(divider(cx)).child(report.view(cx));}
        panel
    }
}
