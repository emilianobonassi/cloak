use crate::{Area,Workspace,chat::{ChatIssue,Conversation,Mode,Origin,Outcome,Source,Turn},ui::*};
use gpui_kit::{base::SelectableText,component::{
    input::Textarea, message_scroller::MessageScroller, Collapsible,sidebar::{Sidebar,SidebarItem,SidebarMenu,SidebarMenuItem},
}};
use std::cell::Cell;

#[derive(Clone, Copy, PartialEq)]
enum Branch { Through, AskAgain, Review }

impl Conversation {
    fn retry(&self, turn: &Turn) -> Option<Branch> {
        if self.running() || self.mode != Mode::Ask || turn.mode != Mode::Ask
            || turn.question.trim().is_empty() || turn.preferences.revoked() || turn.preferences.withdrawn
            || turn.preferences.imported && self.route.is_some() { return None; }
        let review = self.route.is_some() || turn.remote.is_some() || !turn.sources.is_empty()
            || turn.preferences.imported || !self.preferences.personal.is_empty()
            || !self.preferences.selected_guides.is_empty();
        Some(if review { Branch::Review } else { Branch::AskAgain })
    }
}

// The Kit sidebar creates only visible rows. Delay title formatting and
// action handlers until the item is on screen, including during streaming.
#[derive(Clone)]
struct ChatItem{view:WeakEntity<Workspace>,key:String}
impl Collapsible for ChatItem{
    fn is_collapsed(&self)->bool{false}
    fn collapsed(self,_:bool)->Self{self}
}
impl SidebarItem for ChatItem{
    fn render(self,id:impl Into<ElementId>,w:&mut Window,cx:&mut App)->impl IntoElement{
        let Self{view,key}=self;
        let Some(app)=view.upgrade()else{return div().into_any_element()};
        let workspace=app.read(cx);
        let d=workspace.desk.read(cx);
        let Some(c)=d.chats.items.get(&key)else{return div().into_any_element()};
        let detail=if c.save_issue.is_some(){c.storage()}else if d.cloud.waiting.contains_key(&key){"Review step"}else if c.running() {"Replying"} else if c.committing() {"Saving files"} else {c.storage()};
        let label=c.title();
        let glyph=if c.pinned {Glyph::Pin} else if c.running(){Glyph::LoaderCircle}
            else if c.project.is_some() {Glyph::FolderOpen} else if !c.saved {Glyph::Clock}
            else if c.route.is_some(){Glyph::Cloud}else{Glyph::MessageSquare};
        let status=if c.save_issue.is_some(){Some(Glyph::CircleAlert)}
            else if d.cloud.waiting.contains_key(&key){Some(Glyph::Eye)}
            else if !c.draft.trim().is_empty(){Some(Glyph::Pencil)}
            else if c.pinned&&!c.saved{Some(Glyph::Clock)}else{None};
        let route=c.route;
        let destination=route.map_or_else(||d.models.label(&c.model),|r|crate::cloud::title(r).to_owned());
        let mut info=format!("{label}\n{destination} · {detail}");
        if let Some(p)=&c.project{info.push_str(&format!(" · {}",p.name));}
        if !c.draft.trim().is_empty(){info.push_str(" · Draft");}
        let item=SidebarMenuItem::new(label).id(format!("thread.{key}"))
            .accessibility_label(info.clone()).active(workspace.route.key==key)
            .icon(glyph)
            .when(status.is_some()||route.is_some(),|v|v.suffix(move|_,cx|{
                h_flex().gap_1().flex_shrink_0()
                    .when_some(status,|v,g|v.child(icon(g).size(px(12.)).text_color(cx.theme().muted_foreground)))
                    .when_some(route,|v,r|v.child(brand(crate::cloud::mark(r),15.,cx)))
            }))
            .on_click(move |_,w,cx|{let _=view.update(cx,|s,cx|s.go(Area::Chat.at(&key),w,cx));});
        div().id(format!("chat-info.{}",c.id)).tooltip(move|w,cx|gpui_kit::component::tooltip::Tooltip::new(info.clone()).build(w,cx))
            .child(SidebarMenu::new().pb_1().child(item).render(id,w,cx)).into_any_element()
    }
}

impl Workspace {
    fn reopen_chats(&self,key:&'static str,cx:&Context<Self>)->Button{
        button(key,if self.narrow{"Retry"}else{"Retry opening"}).icon(Glyph::RefreshCw).tooltip("Try opening saved chats again").on_click(cx.listener(|s,_,_,cx|{
            s.desk.update(cx,|d,cx|{d.open_history(cx);cx.notify();});
        }))
    }

    pub fn chat_sidebar(&self,width:Pixels, mut header:Div,cx:&mut Context<Self>) -> AnyElement {
        let desk=self.desk.clone();
        let book=&desk.read(cx).chats;
        let query=self.chat.query.read(cx).value();
        let matching=book.sorted(&query);
        let total=matching.len();
        let weak=cx.weak_entity();
        let menus=matching.into_iter().map(|c|ChatItem{view:weak.clone(),key:c.id.clone()});
        header=header
            .child(button("new-chat","New chat").icon(Glyph::SquarePen).w_full()
                .on_click(cx.listener(|s,_,w,cx|s.start_chat(w,cx))))
            .child(search("chat-query",&self.chat.query,"Search chats"))
            .when_some(book.advice(),|v,why|v.child(caption(why,cx))
                .child(self.reopen_chats("retry-chats",cx)))
            .child(caption(if book.loading() {"Opening chats…"} else if total==0 && !query.is_empty() {"No matching chats"}
                else if total==0&&book.failed()>0 {"History unavailable"} else if total==0 {"Chats you start appear here."} else if query.is_empty(){"Recent"}else{"Results"},cx).pt_2());
        Sidebar::new("sidebar.chat").w(width).collapsible(false).header(header).children(menus)
            .footer(v_flex().w_full().pb_2().gap_1()
                .child(self.link("browse-models","Models",Area::Local.at("models"),cx).icon(Glyph::Cpu).ghost()))
            .into_any_element()
    }

    pub fn chat_view(&self,cx:&mut Context<Self>) -> AnyElement {
        let desk=self.desk.clone();
        let Some(chat)=desk.read(cx).chats.items.get(&self.chat.id) else {
            let loading=desk.read(cx).chats.loading();
            let issue=desk.read(cx).chats.advice();
            let message=v_flex().w_full().max_w(px(520.)).p_3().flex_shrink_0().gap_3().items_center()
                .when(!self.short||loading,|v|v.child(section(if loading{"Opening conversation…"}else{"Conversation unavailable"})))
                .when_some(issue,|v,why|v.child(caption(why,cx).text_center())
                    .child(self.reopen_chats("retry-conversation",cx).primary()))
                .when(!loading&&issue.is_none(),|v|v.child(caption("Check that you opened the link in the same Cloak workspace. The chat may also have been deleted.",cx))
                    .child(button("chat-recover","New chat").primary().on_click(cx.listener(|s,_,w,cx|s.start_chat(w,cx)))));
            return v_flex().id("history-unavailable").size_full().overflow_y_scroll().items_center()
                .child(div().flex_1()).child(message).child(div().flex_1()).into_any_element();
        };
        let empty=chat.turns.is_empty();
        let narrow=self.narrow;
        let intro=!self.bar_open()&&!self.short && empty&&chat.origin.is_none();
        let mut page=v_flex().size_full().min_h_0().min_w_0().items_center();
        if empty {
            page=page.child(div().flex_1())
                .when(intro,|p|p.child(v_flex().items_center().px(px(20.)).gap_4().pb_5()
                    .when_else(chat.route.is_some(),|v|v.child(brand(crate::cloud::mark(chat.route.unwrap()),46.,cx)),|v|v.child(crown(47.,cx)))
                    .child(div().text_size(rems(if narrow {1.36} else {1.72})).line_height(rems(2.14)).text_center().font_semibold()
                        .child(chat.route.map_or_else(||"What would you like to work on?".into(),|r|if chat.mode==Mode::Agent{format!("Work with {}",crate::cloud::title(r))}else{format!("Ask {}",crate::cloud::title(r))})))));
        } else {
            let view=cx.weak_entity();
            let list=MessageScroller::new("messages",self.chat.list.clone(),move |ix,_,cx|{
                view.update(cx,|s,cx|s.turn_view(ix,cx)).unwrap_or_else(|_|div().into_any_element())
            }).with_jump_button_label("Latest").jump_button(!self.short);
            page=page.child(div().w_full().min_h_0().flex_1().child(list));
        }
        if self.chat.folded&&!empty&&!chat.running()&&chat.save_issue.is_none(){
            return page.child(h_flex().w_full().max_w(px(780.)).justify_center().py_1()
                .child(button("show-composer",if chat.draft.trim().is_empty(){"Reply"}else{"Resume draft"})
                    .icon(Glyph::PanelBottomOpen).ghost().on_click(cx.listener(|s,_,w,cx|s.toggle_composer(w,cx)))))
                .into_any_element();
        }
        let composer=self.composer(chat,cx);
        let tray=v_flex().w_full().max_w(px(816.)).min_w_0().flex_shrink_0()
            .px(px(if narrow{10.}else{26.})).py(px(if self.short{6.}else{12.})).gap(px(10.))
            .when_some(chat.save_issue,|v,issue|{
                let (summary,action)=match issue{ChatIssue::Write(_)=>("Not saved","Retry"),ChatIssue::Delete=>("Delete failed","Review")};
                v.child(h_flex().flex_row_dir(cx).w_full().gap_2()
                    .child(caption(if narrow||self.short{summary}else{issue.description()},cx).flex_1().min_w_0().text_color(cx.theme().danger))
                    .child(button("chat-storage",action).tooltip(issue.description()).on_click(cx.listener(move|s,_,w,cx|match issue{
                        ChatIssue::Write(_)=>s.desk.update(cx,|d,cx|d.write_chat(&s.chat.id,cx)),
                        ChatIssue::Delete=>s.chat_options(w,cx),
                    }))))
            })
            .child(composer)
            .when(!self.bar_open() && empty && chat.origin.is_none() && (chat.route.is_none()||chat.mode==Mode::Agent) && chat.project.is_none() && !self.short, |v|v.child(h_flex().justify_center().flex_wrap().gap_2()
                .child(button("try-sample","Try a sample").icon(Glyph::Sparkles).ghost()
                    .on_click(cx.listener(|s,_,w,cx|s.sample_project(w,cx))))
                .child(button("open-folder","Open folder").icon(Glyph::FolderOpen).ghost()
                    .on_click(cx.listener(|s,_,w,cx|s.pick_project(w,cx))))
                .when(chat.route.is_none(),|r|r.child(button("local-files","Search files").ghost().icon(Glyph::Files)
                    .on_click(cx.listener(|s,_,w,cx|s.attach_from_search(w,cx)))))))
            .when(chat.save_issue.is_none()&&(!self.short || self.bar_open()&&!self.narrow&&empty),|v|v.child(caption(
                if !chat.saved {"Temporary chat · Cleared when you quit"}
                else if chat.running() {"Cloak saves this reply as it arrives."}
                else if chat.written<chat.version {"Saving on this device…"}
                else {"Chat history stays on this device."},cx).text_center()));
        page=if self.short&&self.chat.mention.is_none(){
            page.child(v_flex().id("compose-scroll").w_full().flex_shrink_0().items_center().max_h(relative(if empty{1.}else{0.83})).overflow_y_scroll().child(tray))
        }else{page.child(tray)};
        page.when(empty,|p|p.child(div().flex_1()).when(intro,|p|p.child(div().h(px(54.)))))
            .into_any_element()
    }

    fn composer(&self, chat:&Conversation,cx:&Context<Self>) -> Div {
        let narrow=self.narrow;
        let cloud=chat.route.is_some();
        let isolated=chat.origin.is_some();
        let agent=chat.route.is_some_and(|r|self.desk.read(cx).route_has_tools(r,&chat.model));
        let model=chat.route.map_or_else(||self.desk.read(cx).models.label(&chat.model),|r|crate::cloud::title(r).to_string());
        let active=chat.running();
        let compact=self.bar_open()&&self.narrow&&self.short&&!cloud&&chat.mode==Mode::Ask&&(!chat.turns.is_empty()||self.dictating_here(cx));
        let sendable=!chat.draft.trim().is_empty();
        let has_files=!chat.sources.is_empty();
        let total=count(chat.sources.len(),"file","files");
        let mut controls=Some(h_flex().flex_row_dir(cx).gap(px(4.)).flex_shrink_0()
            .when_else(has_files, |r| r.child(button("show-files",if narrow {chat.sources.len().to_string()}else{total.clone()})
                .icon(Glyph::Paperclip).px(px(5.)).tooltip("View attachments").accessibility_label(total)
                .on_click(cx.listener(|s,_,w,cx|s.attached_files(w,cx)))),
                |r| r.child(tool("attach",Glyph::Paperclip,"Attach a document").disabled(active||cloud&&chat.mode==Mode::Agent).on_click(cx.listener(|s,_,_,cx|s.pick_files(cx)))))
            .when(!self.bar_open()&&!isolated&&!cloud&&!narrow && !self.desk.read(cx).files.data.folders.is_empty(),|h|h.child(tool("attach-source",Glyph::FolderSearch,"Search local sources").disabled(active).on_click(cx.listener(|s,_,w,cx|s.attach_from_search(w,cx)))))
            .when((!narrow||self.bar_open())&&cfg!(target_os="macos"),|r|r.child(tool("dictate",Glyph::Mic,"Dictate into this draft").disabled(self.audio_busy(cx)||chat.deleting)
                .on_click(cx.listener(|s,_,_,cx|s.record_voice(true,cx)))))
            .when(self.bar_open(),|bar|{
                let note=if compact{tool("quick-note",Glyph::Inbox,"Review draft for Private Inbox")}
                    else{button("quick-note","Note").ghost().icon(Glyph::Inbox).px(px(5.)).tooltip("Review draft for Private Inbox").accessibility_label("Review draft for Private Inbox")};
                bar.child(note.disabled(self.dictating_here(cx)||chat.deleting).on_click(cx.listener(|s,_,w,cx|s.quick_note(w,cx))))
            })
            .when(!self.bar_open()&&!isolated&&!cloud,|bar|bar.child(tool("chat-preferences",Glyph::SlidersHorizontal,"Chat preferences").on_click(cx.listener(|s,_,w,cx|s.chat_preferences(w,cx)))))
            .when((!self.bar_open()||chat.mode==Mode::Agent)&&!isolated&&(!cloud||agent||chat.mode==Mode::Agent),|bar|bar.child(h_flex().rounded(px(9.)).p(px(2.)).bg(cx.theme().sidebar)
                .children([Mode::Ask,Mode::Agent].map(|mode| {
                    let selected=mode==chat.mode;
                    button(mode.name(),mode.name()).ghost().aria_selected(selected)
                        .px(px(8.)).when(selected,|b|b.bg(cx.theme().background).shadow_xs())
                        .disabled(active || chat.committing()).on_click(cx.listener(move |s,_,w,cx| {
                            s.edit_current(false,cx,|c|c.mode=mode);
                            s.chat.input.update(cx,|i,cx|i.focus(w,cx));
                        }))
                }))))
            .when(cloud&&!narrow,|v|v.child(icon(Glyph::Cloud).text_color(cx.theme().link))));
        if !chat.turns.is_empty(){
            let selected=chat.history.customized();
            let label=if selected{"Review selected context"}else{"Conversation context"};
            let history=tool("context",Glyph::Layers,label).when(selected,|v|v.text_color(cx.theme().link).selected(true))
                .on_click(cx.listener(|s,_,w,cx|s.history_sheet(false,w,cx)));
            controls=controls.map(|r|r.flex_wrap().child(history));
        }
        let model_choice=if compact{tool("chat-model",Glyph::Cpu,format!("Switch model · {model}"))}
            else{button("chat-model",model.clone()).ghost().px(px(6.)).tooltip(model)
                .icon(Glyph::ChevronDown).max_w(px(if narrow {208.} else {246.}))}
            .on_click(cx.listener(|s,_,w,cx|s.pick_model(w,cx)));
        let submit=Button::new("send").primary().size(px(34.)).p_0().rounded(px(17.))
            .accessibility_label(if cloud{"Review before sending"}else if active {"Queue follow-up"} else {"Send"})
            .tooltip(if cloud{"Review before sending"}else if active {"Queue follow-up"} else if cfg!(target_os="macos") {"Send  ⌘↩"} else {"Send  Ctrl+Enter"})
            .child(icon(if cloud{Glyph::Eye}else if active {Glyph::Plus} else {Glyph::ArrowUp})).disabled(cloud&&(active||self.chat.reviewing)||!sendable || chat.deleting || chat.committing() || (active && chat.queued.is_some()))
            .on_click(cx.listener(|s,_,w,cx|s.send_chat(w,cx)));
        let mut body=v_flex().gap(px(6.)).w_full().min_w_0();
        if let Some(p)=&chat.model_profile{
            body=body.child(h_flex().flex_row_dir(cx).flex_wrap().gap_2().child(caption(if self.narrow{"Pinned settings".to_owned()}else{p.summary()},cx))
                .child(button("clear-model-settings","Use defaults").ghost().disabled(active)
                    .on_click(cx.listener(|s,_,_,cx|s.edit_current(false,cx,|c|c.model_profile=None)))));
        }
        match &chat.origin{
            Some(Origin::Task(task))=>body=body.child(self.task_link(task,cx)),
            Some(Origin::Page{source,..})=>{
                let name=source.tab().map_or_else(||source.area.label(),|t|t.title);
                body=body.child(h_flex().justify_between().flex_wrap().gap_1().child(section("Isolated local chat"))
                    .child(self.link("back-to-source",name,source.clone(),cx).icon(Glyph::ArrowLeft)));
            }
            None=>{}
        }
        if let Some(r)=chat.route&&!active{
            let desk=self.desk.read(cx);
            let issue=desk.connection_issue(r).or_else(||(!desk.prefs.available_models(r).any(|m|m.upstream_model_id==chat.model&&m.pricing.is_some())).then_some("Refresh models in provider settings."));
            let info=if self.chat.reviewing{"Preparing a private preview…".into()}else{issue.map_or_else(||format!("{} · {}",middle(&chat.model,38),if chat.mode==Mode::Agent{"Review each step before sharing files"}else{"Review before sending"}),str::to_owned)};
            body=body.child(caption(if self.short&&issue.is_some(){"Setup required".into()}else if self.short{"Review before sending".into()}else{info},cx));
        }
        if chat.project.is_some() || (chat.mode==Mode::Agent && (!chat.turns.is_empty() || self.short)) {
            body=body.child(self.project_bar(chat,cx));
        }
        if let Some(t)=chat.turns.last().filter(|_|active) {
            let waiting=self.desk.read(cx).cloud.waiting.contains_key(&chat.id);
            let active_turn=t.id.clone();
            let step=if t.answer.is_empty(){t.steps.last().cloned().unwrap_or_default()}else{"Writing a reply".into()};
            body=body.child(h_flex().gap(px(8.)).px(px(4.))
                .when_else(waiting&&narrow,|r|r.child(div().flex_1()),|r|r.child(LiveRegion::new("activity",step).text_sm().min_w_0().flex_1().truncate()))
                .when(waiting,|r|r.child(button("approve-step",if narrow{"Review"}else{"Review step"}).primary().on_click(cx.listener(|s,_,w,cx|s.cloud_review(w,cx)))))
                .child(button("stop","Stop").icon(Glyph::Square).on_click(cx.listener(move|s,_,_,cx|{
                    s.desk.update(cx,|d,cx|{
                        if d.chats.items.get(&s.chat.id).and_then(|c|c.turns.last()).is_some_and(|t|t.id==active_turn){
                            d.stop_chat(&s.chat.id,cx);
                        }
                    });
                }))));
        }
        if let Some(key)=&chat.scope {
            let label=self.desk.read(cx).files.data.projects.iter().find(|p|p.id.to_string()==*key)
                .map(|p|format!("Search within {}",brief(&p.name,48))).unwrap_or_else(||"Project removed · Search paused".to_string());
            if !self.short {body=body.child(caption(label,cx));}
        }
        if let Some(queued)=&chat.queued {
            body=body.child(h_flex().w_full().gap_1().child(caption(format!("Waiting · {queued}"),cx).min_w_0().flex_1().truncate())
                .when(!active && !sendable,|h|h.child(button("send-queued","Send").primary().on_click(cx.listener(|s,_,w,cx|{
                    s.edit_current(false,cx,|c|c.draft=c.queued.take().unwrap_or_default());
                    s.send_chat(w,cx);
                }))))
                .child(button("restore-prompt","Edit").ghost().on_click(cx.listener(|s,_,_,cx|{
                    s.edit_current(false,cx,|c| {
                        if let Some(value)=c.queued.take() {c.draft=[value,std::mem::take(&mut c.draft)].join("\n").trim().to_owned();}
                    });
                })))
                .child(tool("cancel-prompt",Glyph::X,"Remove follow-up").on_click(cx.listener(|s,_,_,cx|s.edit_current(false,cx,|c|c.queued=None)))));
        }
        if has_files && !self.short && !narrow {
            body=body.child(h_flex().flex_row_dir(cx).gap_1().min_w_0().children((0..chat.sources.len().min(2)).map(|i|
                Self::attachment_row(chat,i,false,cx.weak_entity(),cx).max_w(relative(0.48)))));
        }
        body.child(v_flex().w_full().min_w_0().gap(px(if self.short{3.}else{6.})).px(px(11.)).py(px(if self.short{6.}else{10.})).rounded(px(18.)).border_1()
            .border_color(cx.theme().border).bg(cx.theme().background).shadow_sm()
            .child(div().w_full().min_w_0().relative().px(px(6.)).py(px(3.)).child(Textarea::new(&self.chat.input)
                .accessibility_id("compose").aria_label("Message").appearance(false).bordered(false).disabled(chat.deleting))
                .children(self.mention_panel(cx)))
            .when(narrow&&!compact,|v|v.child(controls.take().unwrap()))
            .child(h_flex().w_full().flex_row_dir(cx).gap_1()
                .when(!narrow||compact,|h|h.child(controls.take().unwrap()))
                .child(div().flex_1())
                .child(model_choice)
                .child(submit)))
    }

    fn turn_view(&self, ix:usize,cx:&mut Context<Self>)->AnyElement {
        let desk=self.desk.clone();
        let Some(chat)=desk.read(cx).chats.items.get(&self.chat.id) else {return div().into_any_element()};
        let Some(t)=chat.turns.get(ix) else {return div().into_any_element()};
        let id=t.id.clone();
        let expanded=self.chat.details.contains(&id);
        let mine=SelectableText::new(format!("prompt.{id}"), t.question.clone());
        let mut turn=v_flex().w_full().max_w(px(824.)).mx_auto().min_w_0().gap_3().pt_5().pb_2()
            .px(px(if self.narrow {14.}else{30.}))
            .when(!t.question.is_empty(),|v|v.child(v_flex().w_full().items_end().child(
                div().max_w(relative(0.9)).px(px(15.)).py(px(10.)).bg(cx.theme().sidebar)
                    .rounded(px(15.)).text_base().line_height(rems(1.48)).child(mine))))
            .when(t.from_export(),|v|v.child(caption("Imported reply · Local Ask only",cx)));
        if !t.answer.is_empty() && t.review.is_none() {
            turn=turn.child(div().w_full().text_base().line_height(rems(1.55)).child(
                self.rich(TextView::markdown(format!("reply.{id}"),t.answer.clone()),cx)));
        }
        if t.mode==Mode::Agent && chat.project.is_none(){
            turn=turn.child(caption("From the original project · Excluded from new messages",cx));
        }else if t.mode==Mode::Agent && t.outcome==Outcome::Complete && t.review.is_none() {
            turn=turn.child(caption("No file changes proposed this turn",cx).font_semibold());
        }
        if t.review.is_some() || !t.sources.is_empty() {turn=turn.child(self.evidence(chat,t,cx));}
        if t.preferences.withdrawn {turn=turn.child(caption("Source withdrawn · Excluded from future replies",cx));}
        let status=match &t.outcome {
            Outcome::Working | Outcome::Complete=>None,
            Outcome::Failed(msg)=>Some(msg.as_str()),
            Outcome::Limited=>Some("The model reached its answer limit."),
            Outcome::Stopped if t.mode==Mode::Agent&&t.remote.as_ref().is_some_and(|r|r.cost.is_some())=>Some("Stopped before the next step. Completed steps are in Usage."),
            Outcome::Stopped if t.remote.is_some()=>Some("Cloud request stopped. Check Usage before you try again."),
            Outcome::Stopped if t.preferences.withdrawn=>Some("Cloak stopped because source access changed."),
            Outcome::Stopped if t.preferences.revoked()=>Some("Cloak stopped because a preference changed."),
            Outcome::Stopped=>Some("You stopped this reply."),
            Outcome::Interrupted if t.remote.is_some()=>Some("The cloud reply was interrupted. Check Usage before you send again."),
            Outcome::Interrupted if !t.answer.is_empty()=>Some("Recovered part of this reply. Review it before asking again."),
            Outcome::Interrupted=>Some("This reply was interrupted. Review it before sending again."),
        };
        if let Some(status)=status {turn=turn.child(caption(status.to_string(),cx));}
        let reply=if t.review.is_some() {t.reviews().flat_map(|r|&r.changes).map(|c|c.diff()).collect::<Vec<_>>().join("\n")}else{t.answer.clone()};
        let spoken=t.answer.clone();
        let prompt=t.question.clone();
        let details=id.clone();
        let fork=id.clone();
        turn=turn.child(h_flex().flex_wrap().gap_1()
            .when(!reply.is_empty(),|r|r.child(tool(("copy",ix),Glyph::Copy,if t.review.is_some(){"Copy changes"}else{"Copy answer"})
                .on_click(cx.listener(move |s,_,_,cx|{copy(reply.clone(),cx);s.notice("Copied",cx);}))))
            .when(cfg!(target_os="macos")&&!spoken.is_empty()&&t.outcome==Outcome::Complete,|r|r.child(tool(("speak",ix),Glyph::Volume2,"Read aloud")
                .disabled(self.audio_busy(cx)).on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.speak(spoken.clone(),cx))))))
            .when(!chat.running()&&!prompt.is_empty()&&(!t.preferences.imported||chat.mode==Mode::Ask&&chat.route.is_none()),|r|r.child(tool(("reuse",ix),Glyph::Pencil,"Reuse question")
                .on_click(cx.listener(move |s,_,w,cx|{
                    s.chat.folded=false;
                    s.edit_current(false,cx,|c|{if !c.draft.is_empty(){c.draft.push('\n');}c.draft.push_str(&prompt);});
                    s.chat.input.update(cx,|i,cx|i.focus(w,cx));
                }))))
            .when_some(chat.retry(t),|r,action|{
                let (label,help)=if action==Branch::Review{("Review again","Open the question in a new draft. Reattach any files before sending.")}
                    else{(if t.outcome==Outcome::Complete{"Ask again"}else{"Try again"},"Ask the current local model in a new branch. Keep this chat and draft.")};
                r.child(button(("again",ix),label).ghost().tooltip(help)
                    .on_click(cx.listener(move|s,_,w,cx|s.fork(&id,action,w,cx))))
            })
            .when(matches!(t.outcome,Outcome::Complete|Outcome::Limited)&&!t.preferences.withdrawn&&!t.preferences.revoked(),|r|r.child(tool(("fork",ix),Glyph::GitFork,"Fork from here")
                .on_click(cx.listener(move |s,_,w,cx|s.fork(&fork,Branch::Through,w,cx)))))
            .child(button(("detail",ix),if expanded{"Hide details"}else{"Details"}).ghost()
                .on_click(cx.listener(move |s,_,_,cx| {
                    if !s.chat.details.remove(&details) {s.chat.details.insert(details.clone());}
                    s.chat.list.update(cx,|l,cx|{l.remeasure_items(ix..ix+1,cx);});
                    cx.notify();
                }))));
        if let Some(Origin::Task(task))=chat.origin.clone()&&t.outcome==Outcome::Complete&&!t.answer.is_empty(){
            let reply=t.answer.clone();
            let open=self.work.tasks.writing.contains_key(&task.key);
            turn=turn.child(h_flex().child(button(("to-draft",ix),if open{"Open existing draft"}else{"Check as draft"}).icon(Glyph::ClipboardList)
                .on_click(cx.listener(move|s,_,w,cx|{
                    s.show_brief(task.clone(),w,cx);
                    s.edit_delivery(&task.key,reply.clone(),w,cx);
                }))));
        }
        if expanded {turn=turn.child(self.turn_details(chat,t,cx));}
        turn.into_any_element()
    }

    fn turn_details(&self,chat:&Conversation,t:&Turn,cx:&App)->Div {
        if t.from_export(){return chat.imported_details(t,cx);}
        if let Some(record)=&t.remote{return record.details(t,cx);}
        if let Some(route)=chat.route{return v_flex().gap_1().child(section(crate::cloud::title(route))).child(caption("No cloud message sent.",cx)).children(t.steps.iter().map(|step|caption(step.clone(),cx)));}
        let requested=t.performance.as_ref().map(|p|p.requested.as_str()).filter(|id|!id.is_empty()).unwrap_or(&chat.model);
        let label=self.desk.read(cx).models.label(requested);
        v_flex().gap_1().w_full().pb_2()
            .child(section(format!("{} · {} · On this device",t.mode.name(),label)))
            .child(caption(format!("{} in · {} out",count(t.usage.prompt_tokens as usize,"token","tokens"),
                count(t.usage.completion_tokens as usize,"token","tokens")),cx))
            .when_some(t.performance.as_ref().and_then(|info|info.model_profile.as_ref()),|v,p|v.child(caption(p.summary(),cx)))
            .when_some(t.performance.as_ref(),|v,info|v.child(caption(format!("Answered by {}{} · {:.1} s including wait",
                self.desk.read(cx).models.answer_label(&info.reported),
                match info.adapter{Some(true)=>" with adapter",Some(false)=>"",None=>" · Adapter unrecorded"},info.elapsed_ms as f64/1000.),cx)))
            .when_some(t.preferences.previous,|v,n|v.child(caption(format!("Conversation context · {}",count(n,"earlier reply","earlier replies")),cx)))
            .when(t.preferences.imported,|v|v.child(caption("Used imported conversation history · Local Ask only",cx)))
            .child(self.preference_details(chat,t,cx))
            .when(t.review.is_some() && !t.answer.is_empty(),|v|v.child(caption("Model explanation · Check the file status above",cx)).child(div().text_sm().child(t.answer.clone())))
            .children(t.operations.iter().map(|op|caption(format!("{} · {} · {}",op.name,if op.ok {"Done"}else{"Declined"},op.call_id),cx)))
            .children(t.steps.iter().map(|step|caption(step.clone(),cx)))
    }
}
impl Workspace {
    pub fn chat_options(&self,w:&mut Window,cx:&mut Context<Self>) {
        let Some(chat)=self.desk.read(cx).chats.items.get(&self.chat.id) else {return;};
        let title=chat.title();
        let field=cx.new(|cx|InputState::new(w,cx).default_value(title));
        let desk=self.desk.clone();
        let id=self.chat.id.clone();
        let first=Cell::new(true);
        let weak=cx.weak_entity();
        let main=self.surface==crate::WindowRole::Main;
        w.open_dialog(cx,move |dialog,w,cx| {
            if first.replace(false) {field.update(cx,|i,cx|{i.focus(w,cx);i.select_all(w,cx);});}
            let Some(chat)=desk.read(cx).chats.items.get(&id) else {return dialog.title(dialog_heading("Conversation closed"));};
            let view=weak.clone();
            let name=field.clone();
            let confirm=desk.clone();
            let target=id.clone();
            let make=|key:&'static str,label:&'static str,act:fn(&mut Conversation)|{
                let desk=desk.clone(); let target=id.clone();
                button(key,label).on_click(move |_,w,cx| {
                    desk.update(cx,|d,cx|d.edit_chat(&target,false,cx,act));
                    w.close_dialog(cx);
                })
            };
            let context=weak.clone();
            let drop_view=weak.clone();
            let drop_id=id.clone();
            let export_id=id.clone();
            let retry=(desk.clone(),id.clone());
            let link=format!("cloak-dev-t://chat/{id}");
            let copied=weak.clone();
            let pop=weak.clone();
            let pop_label=if main{compact_label(w,"Pop out conversation","Pop out")}else{compact_label(w,"Return to Chat","Return")};
            dialog.w((w.viewport_size().width-px(24.)).min(px(470.))).p(px(14.)).close_button(false).title("Conversation")
                .footer(h_flex().flex_row_dir(cx).justify_end().child(button("close","Close").on_click(|_,w,cx|w.close_dialog(cx))))
                .child(v_flex().w_full().gap_3().flex_shrink_0()
                    .child(Input::new(&field).aria_label("Conversation name").text_align(TextAlign::Left))
                    .child(h_flex().flex_wrap().gap_2()
                        .child(button("rename","Rename").primary().on_click(move |_,w,cx| {
                            let text=name.read(cx).value().trim().to_owned();
                            confirm.update(cx,|d,cx|d.edit_chat(&target,false,cx,|c|c.title=text));
                            w.close_dialog(cx);
                        }))
                        .child(button("pop-option",pop_label).on_click(move|_,w,cx|{
                            w.close_dialog(cx);let _=pop.update(cx,|s,cx|s.pop_out(w,cx));
                        }))
                        .child(make("pin",if chat.pinned{"Unpin"}else{"Pin"},|c|c.pinned=!c.pinned))
                        .when(!chat.turns.is_empty(),|h|h.child(button("chat-history","Context").on_click(move|_,w,cx|{
                            w.close_dialog(cx);let _=context.update(cx,|s,cx|s.history_sheet(false,w,cx));
                        })))
                        .child(button("export","Export…").disabled(chat.turns.is_empty()).on_click(move |_,w,cx| {
                            w.close_dialog(cx);let _=view.update(cx,|s,cx|s.export_chat(&export_id,cx));
                        })))
                    .child(caption(if let Some(issue)=chat.save_issue {issue.description()}
                        else if chat.saved&&chat.version>chat.written {"Saving this conversation and draft…"}
                        else if chat.saved {"Cloak encrypts this conversation and draft on this device."}
                        else {"Temporary conversations disappear when you quit. You can save this one now."},cx))
                    .child(h_flex().flex_wrap().gap_2()
                        .when(matches!(chat.save_issue,Some(ChatIssue::Write(_))),|r|r.child(button("save-chat","Retry save")
                            .on_click(move|_,w,cx|{retry.0.update(cx,|d,cx|d.write_chat(&retry.1,cx));w.close_dialog(cx);})))
                        .when(!chat.saved&&chat.save_issue.is_none(),|r|r.child(make("save-chat","Save chat",|c|c.saved=true)))
                        .when(chat.saved&&chat.started()&&chat.written==chat.version&&chat.save_issue.is_none()&&desk.read(cx).copies.parent.is_none(),|h|h.child(button("copy-chat-link",compact_label(w,"Copy local link","Copy link"))
                            .tooltip("This link only opens in this workspace. It contains no messages.")
                            .on_click(move|_,w,cx|{
                                copy(link.clone(),cx);
                                w.close_dialog(cx);
                                let _=copied.update(cx,|s,cx|s.notice("Local link copied. It opens in this workspace.",cx));
                            })))
                        .child(button("remove-chat","Delete…").danger().disabled(chat.committing()).on_click(move |_,w,cx| {
                            w.close_dialog(cx);
                            let _=drop_view.update(cx,|s,cx|s.confirm_delete(&drop_id,w,cx));
                        }))))
        });
    }

    fn confirm_delete(&self,id:&str,w:&mut Window,cx:&mut Context<Self>) {
        let Some(chat)=self.desk.read(cx).chats.items.get(id) else {return;};
        let title=chat.title();
        let desk=self.desk.clone();
        let id=id.to_owned();
        w.open_dialog(cx,move |dialog,w,cx| {
            let target=id.clone();
            let desk=desk.clone();
            dialog.title(dialog_heading("Delete conversation?")).w((w.viewport_size().width-px(24.)).min(px(430.)))
                .child(section(brief(&title,86)))
                .child(caption("This stops the current reply and removes the chat and draft from this device. Project files and exported copies stay where they are.",cx))
                .child(h_flex().justify_end().gap_2().flex_wrap()
                    .child(button("cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("delete","Delete").danger().on_click(move |_,w,cx| {
                        desk.update(cx,|d,cx|d.delete_chat(&target,cx));
                        w.close_dialog(cx);
                    })))
        });
    }

    fn export_chat(&self,id:&str,cx:&mut Context<Self>) {
        let Some(chat)=self.desk.read(cx).chats.items.get(id) else {return;};
        let text=chat.markdown();
        let Some(dirs)=directories::UserDirs::new() else {return;};
        let picker=cx.prompt_for_new_path(dirs.document_dir().unwrap_or(dirs.home_dir()),Some("Cloak conversation.md"));
        cx.spawn(async move |weak,cx|{
            let Ok(Ok(Some(path)))=picker.await else {return;};
            let result=smol::unblock(move ||crate::library::save_copy(&path,text.as_bytes())).await;
            let _=weak.update(cx,|s,cx|s.notice(if result.is_ok() {"Conversation exported as Markdown."} else {"Couldn’t export. Choose a new filename in a writable folder."},cx));
        }).detach();
    }

    fn fork(&mut self,id:&str,action:Branch,w:&mut Window,cx:&mut Context<Self>) {
        let Some(chat)=self.desk.read(cx).chats.items.get(&self.chat.id) else {return;};
        let Some((ix,turn))=chat.turns.iter().enumerate().find(|(_,t)|t.id==id) else{return;};
        let through=action==Branch::Through;
        if !through && chat.retry(turn)!=Some(action){return;}
        let draft=if through{String::new()}else{turn.question.clone()};
        let has_files=!turn.sources.is_empty();
        let prefix=if through{"Fork"}else{"Retry"};
        let topic=if turn.question.is_empty(){chat.title()}else{brief(&turn.question,65)};
        let titles=self.desk.read(cx).chats.items.values().map(|c|c.title.as_str()).collect::<std::collections::HashSet<_>>();
        let mut number=1;
        let title=loop{
            let candidate=format!("{prefix} {number} · {topic}");
            if !titles.contains(candidate.as_str()){break candidate;}
            number+=1;
        };
        let model=chat.model.clone();
        let route=chat.route;
        let adapter=chat.adapter;
        let profile=chat.model_profile.clone();
        let origin=chat.origin.clone();
        let saved=chat.saved;
        let mut preferences=chat.preferences.clone();
        preferences.personal.clear();
        preferences.selected_guides.clear();
        let scope=chat.scope.clone();
        let mut history=crate::context::History::default();
        let mut turns=chat.turns.iter().take(ix+usize::from(through)).filter(|t|!t.preferences.revoked()&&!t.preferences.withdrawn).cloned().collect::<Vec<_>>();
        for t in &mut turns {
            let new_id=crate::chat::fresh();
            history.copy_pin(&chat.history,&t.id,&new_id);
            t.id=new_id;
            if t.review.is_some(){
                t.answer.push_str("\n\n");
                t.answer.push_str(&t.project_summary());
            }
            if let Some(info)=&mut t.performance{info.copied=true;}
            t.sources.clear();t.review=None;t.receipts.clear();t.operations.clear();
        }
        self.start_chat(w,cx);
        self.edit_current(false,cx,|c|{c.title=title;c.turns=turns;c.history=history;c.model=model;c.route=route;c.adapter=adapter;c.model_profile=profile;c.preferences=preferences;c.draft=draft;c.origin=origin;c.scope=scope;c.saved=saved;});
        self.desk.update(cx,|d,cx|d.revoke_preferences(cx));
        match action{
            Branch::Through=>self.notice("Forked the conversation. File access and project actions stay in the original.",cx),
            Branch::AskAgain=>self.send_chat(w,cx),
            Branch::Review=>self.notice(if has_files{"Review the question and reattach any files. Nothing sent."}
                else{"Review the question and current settings. Nothing sent."},cx),
        }
    }

    fn attachment_row(chat:&Conversation,ix:usize,sheet:bool,view:WeakEntity<Self>,cx:&App)->Div{
        let (id,version,f)=(chat.id.clone(),chat.version,&chat.sources[ix]);
        let (target,reader)=(id.clone(),view.clone());
        let mut line=h_flex().min_w_0().gap_1().flex_row_dir(cx);
        let preview=if sheet{
            line=line.w_full().items_start().child(v_flex().min_w_0().flex_1().child(section(f.name.clone()))
                .child(caption(count(f.text.len(),"byte","bytes"),cx)));
            tool(("inspect-attachment",ix),Glyph::Eye,format!("Read {}",f.name))
        }else{
            button(("read-file",ix),middle(&f.name,22)).min_w_0().tooltip(f.name.clone())
                .accessibility_label(format!("Read {}",f.name))
        };
        line.child(preview.on_click(move|_,w,cx|{
            let _=reader.update(cx,|s,cx|{
                let Some(source)=s.desk.read(cx).chats.items.get(&target).filter(|c|c.version==version)
                    .and_then(|c|c.sources.get(ix)).cloned()else{return;};
                if sheet{w.close_dialog(cx);}
                s.read_material(source.name,source.text,source.origin.map(|o|o.id),w,cx);
            });
        })).child(tool((if sheet{"detach"}else{"remove-file"},ix),Glyph::X,format!("Remove {}",f.name))
            .on_click(move|_,w,cx|{
                let _=view.update(cx,|s,cx|s.desk.update(cx,|d,cx|{
                    if d.chats.items.get(&id).is_some_and(|c|c.version==version&&ix<c.sources.len()){
                        d.edit_chat(&id,false,cx,|c|{c.sources.remove(ix);});
                    }
                }));
                if sheet{w.close_dialog(cx);}
            }))
    }

    fn attached_files(&self,w:&mut Window,cx:&mut Context<Self>) {
        let desk=self.desk.clone();
        let view=cx.weak_entity();
        let target=self.chat.id.clone();
        w.open_dialog(cx,move |dialog,w,cx|{
            let Some(chat)=desk.read(cx).chats.items.get(&target) else {return dialog.title(dialog_heading("Conversation closed"));};
            let files=(0..chat.sources.len()).map(|i|Self::attachment_row(chat,i,true,view.clone(),cx)).collect::<Vec<_>>();
            let weak=view.clone();
            dialog.title(dialog_heading("Attachments")).w((w.viewport_size().width-px(22.)).min(px(540.))).p(px(14.))
                .child(sheet("file-list",w).child(v_flex().gap_3().children(files)
                    .when(chat.sources.is_empty(),|v|v.child(caption("No attachments in this draft.",cx)))))
                .child(button("add-file","Add a file").icon(Glyph::Plus).on_click(move|_,w,cx|{
                    w.close_dialog(cx);
                    let _=weak.update(cx,|s,cx|s.pick_files(cx));
                }))
        });
    }

    fn pick_files(&self,cx:&mut Context<Self>) {
        let task=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:true,prompt:Some("Attach".into())});
        let target=self.chat.id.clone();
        cx.spawn(async move |weak,cx|{
            let Ok(Ok(Some(paths)))=task.await else {return;};
            let result=smol::unblock(move ||paths.iter().map(|path|read_source(path)).collect::<anyhow::Result<Vec<_>>>()).await;
            let _=weak.update(cx,|s,cx|match result {
                Ok(data)=>s.desk.update(cx,|d,cx|d.edit_chat(&target,false,cx,|c|c.sources.extend(data))),
                Err(_)=>s.notice("Choose a readable document or an image with text, up to 8 MB each.",cx),
            });
        }).detach();
    }
}

pub fn read_source(path:&std::path::Path)->anyhow::Result<Source> {
    use anyhow::Context;
    let name=path.file_name().and_then(|s|s.to_str()).filter(|s|!s.starts_with('.')).context("Choose a visible file.")?;
    use cloak_core::attachments::*;
    let ext=path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let rich=matches!(ext.as_str(),"pdf"|"docx"|"odt"|"rtf");
    if cloak_core::is_refused_secret_file(path) || (!rich && !crate::media::image(path) && !cloak_core::rag::is_allowed_rag_file(path) && !matches!(ext.as_str(),"log"|"tex"|"srt"|"vtt")) {anyhow::bail!("Unsupported document");}
    cloak_core::storage::reject_symlink_path(path)?;
    let bytes=cloak_core::storage::read_bounded_regular_file_if_present(path,8<<20,"attachment")?.context("Missing attachment.")?;
    let text=match ext.as_str(){
        _ if crate::media::image(path)=>return Ok(Source{origin:None,from_project:None,name:name.to_owned(),text:crate::media::selected_text(bytes)?}),
        "pdf"=>read_pdf_pages(&bytes,2_000_000).map(|doc|doc.join(&[],2_000_000)),
        "docx"=>extract_docx_text(&bytes),
        "rtf"=>extract_rtf_text(&bytes),
        "odt"=>extract_odt_text(&bytes),
        _=>Ok(String::from_utf8(bytes)?),
    }.map_err(anyhow::Error::msg)?;
    if text.contains('\0')||text.trim().is_empty(){anyhow::bail!("No readable text.");}
    Ok(Source{origin:None,from_project:None,name:name.to_owned(),text})
}
