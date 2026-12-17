use crate::{Desk,Workspace,chat::{Conversation,Mode,Outcome,Turn},profile::Profile,ui::*};
use serde::{Deserialize,Serialize};
use std::{collections::BTreeSet,cell::Cell,rc::Rc};

#[derive(Clone,Default,Deserialize,Serialize)]
#[serde(default)]
pub struct History{
    last:Option<usize>,
    keep:BTreeSet<String>,
    omit:BTreeSet<String>,
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum Pick{Included,Pinned,Older,Hidden,Unavailable(&'static str)}
impl Pick{
    fn uses(self)->bool{matches!(self,Self::Included|Self::Pinned)}
    fn label(self)->&'static str{
        match self{
            Self::Included=>"Included",
            Self::Pinned=>"Pinned",
            Self::Hidden=>"Left out by you",
            Self::Older=>"Outside the range",
            Self::Unavailable(reason)=>reason,
        }
    }
}

impl History{
    pub fn customized(&self)->bool{self.last.is_some()||!self.keep.is_empty()||!self.omit.is_empty()}
    pub fn copy_pin(&mut self,from:&Self,prior:&str,new:&str){
        self.last=from.last;
        if from.keep.contains(prior){self.keep.insert(new.into());}
        if from.omit.contains(prior){self.omit.insert(new.into());}
    }
}

impl Conversation{
    fn reason(&self,t:&Turn,profile:Option<&Profile>)->Option<&'static str>{
        if !matches!(t.outcome,Outcome::Complete|Outcome::Limited){return Some("Incomplete reply");}
        let prior=&t.preferences;
        if prior.imported&&(t.question.trim().is_empty()||t.answer.trim().is_empty()){return Some("Incomplete imported pair");}
        if prior.withdrawn{return Some("Source withdrawn");}
        if prior.revoked(){return Some("Preference withdrawn");}
        if prior.imported&&(self.mode==Mode::Agent||self.route.is_some()){return Some("Imported chat · Local Ask only");}
        if let Some(route)=self.route{
            if self.mode==Mode::Agent{return Some("Cloud Agent starts each request separately");}
            if t.mode==Mode::Agent{return Some("Project conversation");}
            if t.outcome!=Outcome::Complete||!t.remote.as_ref().is_some_and(|a|a.route==route){return Some("Separate provider or incomplete reply");}
            return None;
        }
        if prior.isolated!=self.preferences.separate{return Some("Separate profile");}
        if profile.is_none_or(|p|!p.state.available())&&(prior.count()>0||!prior.history.is_empty()){
            return Some("Profile unavailable");
        }
        if prior.folder.is_some()||t.mode==Mode::Agent{
            let Some(project)=self.project.as_ref().filter(|p|self.mode==Mode::Agent&&p.attached())else{return Some("Project access paused")};
            if prior.folder.as_ref()!=Some(&project.identity)||prior.project_revision.as_ref()!=Some(&project.generation){return Some("Project access changed");}
        }
        None
    }

    fn picks(&self,profile:Option<&Profile>)->Vec<Pick>{
        let mut remaining=self.history.last.unwrap_or(usize::MAX);
        let mut rows=self.turns.iter().rev().map(|turn|{
            if let Some(reason)=self.reason(turn,profile){return Pick::Unavailable(reason);}
            let within=remaining>0;
            remaining=remaining.saturating_sub(1);
            if self.history.keep.contains(&turn.id){Pick::Pinned}
            else if self.history.omit.contains(&turn.id){Pick::Hidden}
            else if within{Pick::Included}
            else{Pick::Older}
        }).collect::<Vec<_>>();
        rows.reverse();
        rows
    }
    pub fn selected_history(&self,profile:Option<&Profile>)->Vec<&Turn>{
        self.turns.iter().zip(self.picks(profile)).filter_map(|(t,p)|p.uses().then_some(t)).collect()
    }
}

impl Turn{
    pub fn context_reply(&self)->String{
        if self.review.is_none(){return self.answer.clone();}
        format!("Past project actions. Read current files to verify their contents.\n{}",self.project_summary())
    }

    pub fn project_summary(&self)->String{
        let mut result=String::new();
        for group in self.reviews(){
            result.push_str(group.description(!self.receipts.is_empty(),false));
            for c in &group.changes{
                result.push_str(&format!("\n- {} · {}",c.verb(),c.label()));
            }
            result.push_str("\n\n");
        }
        result
    }
}

impl Workspace{
    pub fn history_sheet(&self,find:bool,w:&mut Window,cx:&mut Context<Self>){
        let id=self.chat.id.clone();
        if !self.desk.read(cx).chats.items.contains_key(&id){return}
        let desk=self.desk.clone();
        let view=cx.weak_entity();
        let filter=cx.new(|cx|InputState::new(w,cx).placeholder("Find a message"));
        let first=Cell::new(find);
        let page=Rc::new(Cell::new(0usize));
        let selected=Rc::new(Cell::new(false));
        let scroll=ScrollHandle::new();
        let (reset,top)=(page.clone(),scroll.clone());
        let closest=Rc::new(Cell::new(None));
        let (dest,target)=(closest.clone(),id.clone());
        let subscription=cx.subscribe_in(&filter,w,move|s,_,e,w,cx|{
            if matches!(e,InputEvent::Change){reset.set(0);top.set_offset(point(px(0.),px(0.)));w.refresh();}
            if matches!(e,InputEvent::PressEnter{..})&&s.chat.id==target&&let Some(index)=dest.get(){
                w.close_dialog(cx);
                s.chat.list.update(cx,|l,cx|l.scroll_to_item(index,cx));
                cx.notify();
            }
        });
        w.open_dialog(cx,move|dialog,w,cx|{
            let _=&subscription;
            if first.replace(false){filter.update(cx,|i,cx|i.focus(w,cx));}
            let d=desk.read(cx);
            let Some(chat)=d.chats.items.get(&id)else{return dialog.title(dialog_heading("Conversation closed"))};
            let compact=w.viewport_size().width<w.rem_size()*36.;
            let choices=chat.picks(Some(&d.profile));
            let count_used=choices.iter().filter(|p|p.uses()).count();
            let unavailable=choices.iter().filter(|p|matches!(p,Pick::Unavailable(_))).count();
            let project_only=chat.route.is_some()&&chat.mode==Mode::Agent;
            let terms=filter.read(cx).value().trim().to_lowercase();
            let shown=chat.turns.iter().enumerate().rev()
                .filter(|(i,t)|(!selected.get()||choices[*i].uses())&&(terms.is_empty()||t.question.to_lowercase().contains(&terms)||t.answer.to_lowercase().contains(&terms)))
                .collect::<Vec<_>>();
            closest.set(shown.first().map(|(i,_)|*i));
            let summary=if project_only{"Cloud Agent starts each task separately. You review each message before sending.".to_string()}
                else if compact{format!("{} / {} selected",number(count_used),number(choices.len()))}
                else{format!("{} of {} selected for the next message. Your conversation stays intact.",number(count_used),count(choices.len(),"earlier reply","earlier replies"))};
            let mut body=stack().gap_2()
                .child(search("history-filter",&filter,"Find in this conversation"))
                .child(caption(summary,cx));
            if !project_only{
                let mut options=h_flex().w_full().gap_1().flex_wrap();
                for (index,(label,last)) in [("All",None),("Last 10",Some(10)),("Last 4",Some(4)),("Pins only",Some(0))].into_iter().enumerate(){
                    let (desk,key,home)=(desk.clone(),id.clone(),page.clone());
                    options=options.child(button(("range",index),label).when_else(chat.history.last==last,|b|b.primary(),|b|b.ghost()).aria_selected(chat.history.last==last)
                        .on_click(move|_,_,cx|{
                            home.set(0);
                            desk.update(cx,|d,cx|d.edit_chat(&key,false,cx,|c|c.history.last=last));
                        }));
                }
                body=body.child(options);
                if !chat.history.keep.is_empty()||!chat.history.omit.is_empty(){
                    let (desk,key)=(desk.clone(),id.clone());
                    body=body.child(h_flex().gap_2().flex_wrap()
                        .child(caption(format!("{} pinned · {} left out manually",chat.history.keep.len(),chat.history.omit.len()),cx))
                        .child(button("reset-range","Reset choices").ghost().on_click(move|_,_,cx|{
                            desk.update(cx,|d,cx|d.edit_chat(&key,false,cx,|c|c.history=History::default()));
                        })));
                }
                body=body.child(caption(if compact{"Pins stay in range."}else if chat.route.is_some(){"Only selected replies go into your cloud preview. Review the masked message before sending."}
                    else{"Pins stay in range. Later replies may repeat earlier mistakes. Use Pins only to focus on the messages you trust."},cx));
                if unavailable>0{body=body.child(caption(format!("{} unavailable. Access and privacy choices still apply.",count(unavailable,"reply","replies")),cx));}
            }
            let (only,home)=(selected.clone(),page.clone());
            body=body.when(!project_only,|v|v.child(h_flex().gap_2().flex_wrap()
                    .child(button("history-selected",if selected.get(){"Show all"}else{"Show selected"}).ghost().selected(selected.get()).on_click(move|_,w,_|{
                        only.set(!only.get());home.set(0);w.refresh();
                    }))
                    .child(caption(count(shown.len(),"result","results"),cx))));
            const SIZE:usize=8;
            let pages=shown.len().div_ceil(SIZE);
            let index=page.get().min(pages.saturating_sub(1));
            if pages>1{
                let goto=|n:usize|{
                    let (page,scroll)=(page.clone(),scroll.clone());
                    move|_:&ClickEvent,w:&mut Window,_:&mut App|{page.set(n);scroll.set_offset(point(px(0.),px(0.)));w.refresh();}
                };
                body=body.child(h_flex().gap_2().flex_wrap()
                    .child(tool("history-prev",Glyph::ChevronLeft,"Previous page").disabled(index==0).on_click(goto(index.saturating_sub(1))))
                    .child(caption(format!("{} / {}",index+1,pages),cx))
                    .child(tool("history-next",Glyph::ChevronRight,"Next page").disabled(index+1>=pages).on_click(goto(index+1))));
            }
            if shown.is_empty(){body=body.child(section(if selected.get()&&terms.is_empty(){"No replies selected"}else{"No matches"}));}
            let mut list=panel(cx);
            for &(i,t) in shown.iter().skip(index*SIZE).take(SIZE){
                let pick=choices[i];
                let mut tools=h_flex().flex_wrap().gap_1();
                let weak=view.clone();
                let target=id.clone();
                tools=tools.child(button(("context-open",i),"Go to").ghost().on_click(move|_,w,cx|{
                    w.close_dialog(cx);
                    let _=weak.update(cx,|s,cx|if s.chat.id==target{
                        s.chat.list.update(cx,|l,cx|{l.scroll_to_item(i,cx);});
                        cx.notify();
                    });
                }));
                if !project_only&&!matches!(pick,Pick::Unavailable(_)){
                    tools=tools.child(history_action(&desk,chat,t,i,pick,true)).child(history_action(&desk,chat,t,i,pick,false));
                }
                let reply=t.context_reply();
                let excerpt=if terms.is_empty(){brief(&t.question,110)}else{
                    let found=if t.question.to_lowercase().contains(&terms){&t.question}else{&t.answer};
                    let start=found.to_lowercase().find(&terms).unwrap_or(0).saturating_sub(40);
                    brief(&found[found.floor_char_boundary(start.min(found.len()))..],116)
                };
                list=list.child(v_flex().min_w_0().w_full().p_3().gap_1()
                    .child(caption(format!("{} · {}",i+1,pick.label()),cx).when(pick.uses(),|v|v.text_color(cx.theme().link)))
                    .child(div().text_sm().child(excerpt))
                    .when(terms.is_empty()&&!reply.is_empty(),|v|v.child(caption(brief(&reply,110),cx)))
                    .child(tools)).child(divider(cx));
            }
            if !shown.is_empty(){body=body.child(list);}
            let more=view.clone();
            let chat_id=id.clone();
            let preview=chat.route.is_none()&&count_used>0;
            dialog.w((w.viewport_size().width-px(24.)).min(px(620.))).p_4()
                .title(dialog_heading(if compact{"Context"}else{"Conversation context"}))
                .child(div().id("history-list").max_h((w.viewport_size().height*0.65).min((w.viewport_size().height-w.rem_size()*6.-px(65.)).max(px(84.))))
                    .overflow_y_scroll().track_scroll(&scroll).child(body))
                .child(h_flex().justify_end().gap_2().flex_wrap()
                    .when(preview,|row|{
                        let preview=if compact{tool("preview-history",Glyph::Eye,"Preview earlier messages")}else{button("preview-history","Preview earlier messages").ghost()};
                        row.child(preview.on_click(move|_,w,cx|{
                            w.close_dialog(cx);
                            let _=more.update(cx,|s,cx|s.preview_history(&chat_id,w,cx));
                        }))})
                    .child(button("history-done","Done").primary().on_click(|_,w,cx|w.close_dialog(cx))))
        });
    }

    fn preview_history(&self,id:&str,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);
        let Some(chat)=d.chats.items.get(id)else{return};
        let mut text=String::new();
        for t in chat.selected_history(Some(&d.profile)){
            text.push_str(&format!("You\n{}\n\nCloak\n{}\n\n",t.question,t.context_reply()));
        }
        self.read_text("Earlier messages".into(),text,w,cx);
    }
}

fn history_action(desk:&Entity<Desk>,chat:&Conversation,t:&Turn,i:usize,pick:Pick,pin:bool)->Button{
    let (desk,key,id)=(desk.clone(),chat.id.clone(),t.id.clone());
    let pinned=pick==Pick::Pinned;
    let hidden=pick==Pick::Hidden;
    let label=if pin{if pinned{"Unpin"}else{"Pin"}}else if hidden{"Restore"}else{"Leave out"};
    button((if pin{"pin-reply"}else{"omit-reply"},i),label).ghost()
        .accessibility_label(format!("{label} reply {}",i+1))
        .on_click(move|_,_,cx|{
            desk.update(cx,|d,cx|d.edit_chat(&key,false,cx,|c|{
                let h=&mut c.history;
                if pin{
                    h.omit.remove(&id);
                    if pinned{h.keep.remove(&id);}else{h.keep.insert(id.clone());}
                }else{
                    h.keep.remove(&id);
                    if hidden{h.omit.remove(&id);}else{h.omit.insert(id.clone());}
                }
            }));
        })
}
