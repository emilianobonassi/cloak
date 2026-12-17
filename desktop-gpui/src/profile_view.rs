use crate::{Area,Workspace,chat::{Conversation,Turn},profile::*,ui::*};
use gpui_kit::component::{input::{Textarea,TextareaState},switch::Switch};
use std::{cell::{Cell,RefCell},rc::Rc};

pub struct ProfileView {
    pub category:Category,
    filter:Entity<InputState>,
    page:usize,
}

impl ProfileView {
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self {
        let filter=cx.new(|cx|InputState::new(w,cx).placeholder("Search profile"));
        cx.subscribe_in(&filter,w,|s,_,ev,_,cx|if matches!(ev,InputEvent::Change){
            s.profile_view.page=0;
            cx.notify();
        }).detach();
        Self{category:Category::HowIWork,filter,page:0}
    }
}

fn category_picker(selected:Category,select:impl Fn(Category,&mut Window,&mut App)+'static)->Div {
    let select=Rc::new(select);
    h_flex().flex_wrap().gap_1().children(CATEGORIES.into_iter().enumerate().map(|(ix,c)|{
        let action=select.clone();
        button(("category",ix),category_title(c)).ghost().selected(selected==c)
            .on_click(move|_,w,cx|action(c,w,cx))
    }))
}

impl Workspace {
    pub fn profile_page(&self,cx:&mut Context<Self>)->AnyElement {
        let profile=&self.desk.read(cx).profile;
        let category=self.profile_view.category;
        let query=self.profile_view.filter.read(cx).value().trim().to_lowercase();
        let weak=cx.weak_entity();
        let disabled=profile.disabled.contains(&category);
        let view=page_scroll("profile",&self.scroll,self.narrow,cx);
        let mut body=self.library_header("AI Profile",profile.state,cx,
            |d,cx|{d.profile.state=SaveState::Loading;crate::Desk::load_profile(&d.archive,cx);},
            crate::Desk::persist_profile);
        if !profile.state.available(){
            return view.child(body.child(caption("You can still chat without your profile.",cx))).into_any_element();
        }
        let mut items=profile.items.iter().filter(|i|if query.is_empty(){i.category==category}
            else{i.label().to_lowercase().contains(&query)||i.origin().to_lowercase().contains(&query)||i.body().to_lowercase().contains(&query)}).collect::<Vec<_>>();
        items.sort_by_key(|i|(i.guide.is_some(),std::cmp::Reverse(i.updated)));
        let total=items.len();
        let pages=total.div_ceil(24);
        let page=self.profile_view.page.min(pages.saturating_sub(1));
        body=body.gap_3()
            .child(caption("Choose what Cloak remembers for local chats. You decide which optional guides to use each time.",cx))
            .child(h_flex().flex_wrap().gap_2()
                .child(button("profile-add","Add preference").primary().icon(Glyph::Plus)
                    .on_click(cx.listener(|s,_,w,cx|s.edit_preference(None,false,w,cx))))
                .child(button("add-guide","Add guide").on_click(cx.listener(|s,_,w,cx|s.edit_preference(None,true,w,cx))))
                .child(button("profile-import","Import…").on_click(cx.listener(|s,_,w,cx|s.choose_import(w,cx))))
                .child(button("profile-export","Export…").disabled(profile.items.is_empty()).on_click(cx.listener(|s,_,w,cx|s.export_preferences(w,cx))))
            )
            .child(search("profile-search",&self.profile_view.filter,"Search all categories"))
            .when(query.is_empty(),|v|v.child(category_picker(category,move|c,_,cx|{let _=weak.update(cx,|s,cx|{
                s.profile_view.category=c;s.profile_view.page=0;cx.notify();
            });})));
        let mut group=panel(cx);
        if query.is_empty(){
            let toggle=Switch::new("enable-category").small().accessibility_label(format!("Use {}",category_title(category))).checked(!disabled)
                .on_change(cx.listener(move|s,&on,_,cx|s.desk.update(cx,|d,cx|d.change_profile(cx,|p|{
                    if on {p.disabled.remove(&category);} else {p.disabled.insert(category);
                        for i in p.items.iter_mut().filter(|i|i.category==category){i.change();}
                    }
                }))));
            group=group.child(row(category_title(category),if disabled{"Off for all chats".to_string()}else{count(total,"item","items")},toggle,false,cx));
        } else {group=group.child(section(format!("{} across all categories",count(total,"result","results"))).p_4());}
        if total==0 {
            let (head,example)=if !query.is_empty(){("No matches","Try a different word or clear the search.")}
                else{match category {
                    Category::HowIWork=>("How should Cloak answer?","“Start with the change, then tell me what’s left.”"),
                    Category::AboutMe=>("What would help Cloak understand you?","“I’m learning to read musical notation.”"),
                    Category::MyProjects=>("What are you working on?","“We’re updating a workshop calendar for a pottery studio.”"),
                    Category::WhatIveLearned=>("What should you keep in mind?","“Students find examples more helpful than long definitions.”"),
                    Category::MyInstructions=>("What should Cloak do consistently?","“Show measurements in both inches and centimetres.”"),
                }};
            group=group.child(divider(cx)).child(v_flex().p_5().gap_2().child(section(head)).child(caption(example,cx)));
        }
        let mut guides=false;
        for item in items.iter().skip(page*24).take(24) {
            let id=item.id.clone();
            let toggle_id=id.clone();
            let remove=id.clone();
            if !guides && item.guide.is_some(){
                guides=true;
                group=group.child(divider(cx)).child(section("Optional guides").px_4().pt_3());
            }
            let mut info=item.origin();
            if !query.is_empty() {info=format!("{} · {info}",category_title(item.category));}
            if let Some(g)=&item.guide && !g.when.is_empty(){info=format!("{}\n{info}",brief(&g.when,110));}
            let controls=h_flex().gap_1().child(Switch::new(format!("use.{id}")).small()
                .accessibility_label(format!("Use {}",brief(item.label(),64))).checked(item.enabled)
                .on_change(cx.listener(move|s,&on,_,cx|s.desk.update(cx,|d,cx|d.change_profile(cx,|p|{
                    if let Some(i)=p.items.iter_mut().find(|i|i.id==toggle_id){i.enabled=on;i.change();}
                })))))
                .child(tool(format!("edit.{id}"),Glyph::Pencil,"Edit preference").on_click(cx.listener(move|s,_,w,cx|s.edit_preference(Some(&id),false,w,cx))))
                .child(tool(format!("remove.{remove}"),Glyph::X,"Remove preference").on_click(cx.listener(move|s,_,w,cx|s.remove_preference(&remove,w,cx))));
            group=group.child(divider(cx)).child(row(brief(item.label(),220),info,controls,self.narrow,cx));
        }
        body=body.child(group);
        if pages>1 {
            body=body.child(h_flex().gap_2().flex_wrap()
                .child(button("profile-prev","Previous").disabled(page==0).on_click(cx.listener(move|s,_,_,cx|{
                    s.profile_view.page=page.saturating_sub(1);s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
                })))
                .child(caption(format!("{} of {pages}",page+1),cx))
                .child(button("profile-next","Next").disabled(page+1>=pages).on_click(cx.listener(move|s,_,_,cx|{
                    s.profile_view.page=page+1;s.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
                }))));
        }
        view.child(body.child(caption("Turning an item off stops replies that use it. Existing messages stay visible.",cx))).into_any_element()
    }

    fn remove_preference(&self,id:&str,w:&mut Window,cx:&mut Context<Self>) {
        let Some(item)=self.desk.read(cx).profile.item(id) else{return;};
        let label=brief(item.label(),100);
        let revision=item.revision.clone();
        let desk=self.desk.clone();
        w.open_dialog(cx,move|dialog,w,cx|{
            let desk=desk.clone();
            let rev=revision.clone();
            let stale=!desk.read(cx).profile.items.iter().any(|i|i.revision==rev);
            dialog.w((w.viewport_size().width-px(22.)).min(px(440.))).p(px(14.)).close_button(false).title("Remove item?")
                .child(v_flex().gap_3().flex_shrink_0()
                    .child(div().text_sm().child(label.clone()))
                    .child(caption(if stale{"This item has already changed."}else{"Cloak will stop using it immediately. Your original files stay unchanged."},cx)))
                .footer(h_flex().flex_row_dir(cx).flex_wrap().justify_end().gap_2().child(button("cancel-remove","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                        .child(button("confirm-remove","Remove").danger().disabled(stale).on_click(move|_,w,cx|{
                            desk.update(cx,|d,cx|d.change_profile(cx,|p|p.items.retain(|i|i.revision!=rev)));
                            w.close_dialog(cx);
                        })))
        });
    }

    fn edit_preference(&self,id:Option<&str>,new_guide:bool,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let old=id.and_then(|id|desk.read(cx).profile.item(id)).cloned();
        let is_guide=new_guide || old.as_ref().is_some_and(|i|i.guide.is_some());
        let category=Rc::new(Cell::new(old.as_ref().map_or(self.profile_view.category,|i|i.category)));
        let scope=Rc::new(RefCell::new(old.as_ref().and_then(|i|i.scope.clone())));
        let guide=old.as_ref().and_then(|i|i.guide.as_ref());
        let name=cx.new(|cx|InputState::new(w,cx).placeholder("Guide name").default_value(guide.map_or("",|g|g.title.as_str()).to_string()));
        let when=cx.new(|cx|InputState::new(w,cx).placeholder("When to use").default_value(guide.map_or("",|g|g.when.as_str()).to_string()));
        let text=cx.new(|cx|TextareaState::new(w,cx).auto_grow(3,8).placeholder(if is_guide{"Guide text"}else{"Preference"})
            .default_value(old.as_ref().map_or("",Item::body).to_string()));
        let first=Cell::new(true);
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){if is_guide{name.update(cx,|i,cx|i.focus(w,cx));}else{text.update(cx,|i,cx|i.focus(w,cx));}}
            let d=desk.read(cx);
            let stale=old.as_ref().is_some_and(|o|d.profile.item(&o.id).is_none_or(|i|i.revision!=o.revision));
            let data=text.read(cx).value();
            let size=data.chars().count();
            let too_long=if is_guide {data.len()>1<<20} else {!short_text(&data)};
            let invalid=stale||too_long||data.trim().is_empty()||(is_guide&&name.read(cx).value().trim().is_empty());
            let mut content=v_flex().gap_2().w_full().min_w_0();
            if is_guide {
                content=content.child(Input::new(&name).aria_label("Guide name")).child(Input::new(&when).aria_label("When to use this guide"));
            }
            content=content.child(Textarea::new(&text).aria_label(if is_guide{"Guide text"}else{"Preference"}))
                .child(caption(if is_guide{format!("{} bytes of 1 MB · Choose this guide in a chat to use it.",data.len())}
                    else if size>SHORT && !too_long {format!("{} characters · Mac profile",unicode_segmentation::UnicodeSegmentation::graphemes(data.as_ref(),true).count())}
                    else{format!("{size} of {SHORT} characters")},cx).when(too_long,|v|v.text_color(cx.theme().danger)));
            if let Some(old)=&old{
                content=content.child(caption(old.origin(),cx));
                if let Some(hint)=old.guide.as_ref().and_then(|g|g.hint.as_ref()){content=content.child(caption(format!("Hint · {hint}"),cx));}
            }
            let cat=category.clone();
            content=content.child(section("Category")).child(category_picker(cat.get(),move|c,w,_|{cat.set(c);w.refresh();}));
            let mut projects=d.chats.items.values().filter_map(|c|c.project.as_ref().map(|p|crate::profile::Scope{folder:p.identity.clone(),name:p.name.clone()})).collect::<Vec<_>>();
            if let Some(s)=scope.borrow().as_ref(){projects.push(s.clone());}
            projects.sort_by(|a,b|a.folder.cmp(&b.folder));
            projects.dedup_by(|a,b|a.folder==b.folder);
            projects.sort_by(|a,b|a.name.cmp(&b.name));
            let all=scope.clone();
            let unrestricted=all.borrow().is_none();
            let mut choices=h_flex().gap_1().flex_wrap().child(button("all-projects","All local chats").ghost().selected(unrestricted)
                .on_click(move |_,w,_|{all.replace(None);w.refresh();}));
            for (ix,p) in projects.iter().cloned().enumerate() {
                let current=scope.clone();
                let duplicate=projects.iter().filter(|other|other.name==p.name).count()>1;
                let label=if duplicate{format!("{} · {}",middle(&p.name,12),&crate::project::hash(&p.folder)[..5])}else{middle(&p.name,20)};
                let selected=current.borrow().as_ref().is_some_and(|q|q.folder==p.folder);
                choices=choices.child(button(("scope",ix),label).ghost().selected(selected)
                    .on_click(move|_,w,_|{current.replace(Some(p.clone()));w.refresh();}));
            }
            content=content.child(section("Use in")).child(choices);
            if projects.is_empty(){content=content.child(caption("Open a project in Agent to make this specific to a folder.",cx));}
            if stale {content=content.child(caption("This item changed in another window. Reopen it to see the latest version.",cx));}
            let title=match (old.is_some(),is_guide) {(true,true)=>"Edit guide",(true,false)=>"Edit preference",(false,true)=>"New guide",_=>"New preference"};
            let (desk,category,scope,old,text,name,when,weak)=(desk.clone(),category.clone(),scope.clone(),old.clone(),text.clone(),name.clone(),when.clone(),weak.clone());
            dialog.title(dialog_heading(compact_label(w,title,if is_guide{"Guide"}else{"Preference"}))).w((w.viewport_size().width-px(22.)).min(px(620.))).p(px(14.))
                .child(sheet("preference-editor",w).child(content))
                .child(h_flex().gap_2().flex_wrap().justify_end().child(button("cancel-edit","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("save-preference","Save").primary().disabled(invalid).on_click(move|_,w,cx|{
                        let mut item=old.clone().unwrap_or_else(||Item::new(String::new(),category.get(),"Written here"));
                        let content=text.read(cx).value().to_string();
                        item.category=category.get();
                        item.scope=scope.borrow().clone();
                        if is_guide {
                            item.guide=Some(Guide::new(name.read(cx).value().trim().into(),when.read(cx).value().trim().into(),
                                item.guide.and_then(|g|g.hint),&content));
                        } else {item.text=content;}
                        item.change();
                        desk.update(cx,|d,cx|d.change_profile(cx,|p|{
                            if let Some(prev)=p.items.iter_mut().find(|i|i.id==item.id){*prev=item;}else{p.items.push(item);}
                        }));
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|{
                            s.profile_view.category=category.get();s.profile_view.page=0;
                            s.profile_view.filter.update(cx,|i,cx|i.set_value("",w,cx));cx.notify();
                        });
                    })))
        });
    }
pub fn capture_preference(&self,w:&mut Window,cx:&mut Context<Self>)->bool {
        let Some(chat)=self.desk.read(cx).chats.items.get(&self.chat.id) else{return false;};
        if chat.preferences.separate {return false;}
        let raw=chat.draft.trim();
        let lower=raw.to_ascii_lowercase();
        let Some(prefix)=["remember that i ","remember my preference:","please remember that i ","remember my preference is ","please remember my preference:"]
            .into_iter().find(|p|lower.starts_with(*p)) else{return false;};
        let text=raw[if prefix.ends_with("i "){prefix.len()-2}else{prefix.len()}..].trim();
        if text.is_empty(){return false;}
        self.suggest_preference(Some(chat.draft.clone()),&text.to_owned(),w,cx);
        true
    }

    fn suggest_preference(&self,draft:Option<String>,text:&str,w:&mut Window,cx:&mut Context<Self>) {
        let desk=self.desk.clone();
        let target=self.chat.id.clone();
        let field=cx.new(|cx|TextareaState::new(w,cx).auto_grow(2,6).placeholder("Preference").default_value(text.to_owned()));
        let weak=cx.weak_entity();
        let first=Cell::new(true);
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){field.update(cx,|i,cx|i.focus(w,cx));}
            let d=desk.read(cx);
            let Some(chat)=d.chats.items.get(&target) else{return dialog.title(dialog_heading("Conversation closed"));};
            let value=field.read(cx).value();
            let stale=draft.as_ref().is_some_and(|raw|chat.draft!=*raw)||chat.preferences.separate;
            let bad=stale||value.trim().is_empty()||!short_text(&value);
            let action=|local:bool|{
                let (desk,weak,field,target,draft)=(desk.clone(),weak.clone(),field.clone(),target.clone(),draft.clone());
                button(if local{"just-chat"}else{"remember-profile"},if local{"Just this chat"}else{compact_label(w,"Save to profile","Save profile")})
                    .when(!local,|b|b.primary()).disabled(bad || (!local&&!d.profile.state.available()))
                    .on_click(move|_,w,cx|{
                        let item=Item::new(field.read(cx).value().trim().to_string(),Category::HowIWork,"From chat");
                        desk.update(cx,|d,cx|{
                            d.edit_chat(&target,false,cx,|c|{
                                if draft.is_some(){c.draft.clear();}
                                if local {c.preferences.personal.push(item.clone());}
                            });
                            if !local{d.change_profile(cx,|p|p.items.push(item));}
                        });
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|s.notice(if local{"Preference added to this chat."}else{"Added to How I work for new chats."},cx));
                    })
            };
            let (weak,target)=(weak.clone(),target.clone());
            dialog.title(dialog_heading(compact_label(w,"Remember this?","Remember?"))).w((w.viewport_size().width-px(22.)).min(px(510.))).p(px(14.))
                .child(sheet("remember-body",w).child(v_flex().w_full().min_w_0().gap_3()
                    .child(Textarea::new(&field).aria_label("Suggested preference"))
                    .child(caption(if stale{"The draft or chat preferences changed. Reopen to continue."}
                        else if !short_text(&value){"Shorten the preference to 1,200 characters."}
                        else{"Save to How I work for new local chats, or use it only in this conversation."},cx))
                    .child(h_flex().gap_2().flex_wrap().child(action(false)).child(action(true)))
                    .when(draft.is_some(),|v|v.child(button("send-original","Send as written").ghost().disabled(stale).on_click(move|_,w,cx|{
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|if s.chat.id==target{s.send_message(w,cx)});
                    })))))
        });
    }

    pub fn chat_preferences(&self,w:&mut Window,cx:&mut Context<Self>) {
        let weak=cx.weak_entity();
        let desk=self.desk.clone();
        let id=self.chat.id.clone();
        let shown=Rc::new(Cell::new(24));
        w.open_dialog(cx,move|dialog,w,cx|{
            let d=desk.read(cx);
            let Some(chat)=d.chats.items.get(&id) else{return dialog.title(dialog_heading("Conversation closed"));};
            let session=&chat.preferences;
            let narrow=w.viewport_size().width<w.rem_size()*32.;
            let (target,handle)=(id.clone(),desk.clone());
            let mut body=v_flex().gap_2().min_w_0().w_full().child(panel(cx)
                .child(row("Keep this chat separate","Leave out profile items and chat preferences.",
                    Switch::new("separate-chat").small().accessibility_label("Keep this chat separate").checked(session.separate).on_change(move|&on,_,cx|{
                        handle.update(cx,|d,cx|{
                            d.edit_chat(&target,false,cx,|c|c.preferences.separate=on);
                            d.revoke_preferences(cx);
                        });
                    }),narrow,cx)));
            if !session.separate {
                let new=weak.clone();
                let curr=weak.clone();
                if session.revision.is_some_and(|rev|rev!=d.profile.revision) {
                    body=body.child(caption("Your profile changed. This chat keeps its original preferences, except those removed or switched off.",cx))
                        .child(button("apply-updates",compact_label(w,"Use updates in a new chat","New chat")).on_click(move|_,w,cx|{
                            w.close_dialog(cx);let _=new.update(cx,|s,cx|s.start_chat(w,cx));
                        }));
                }
                body=body.child(h_flex().flex_wrap().gap_2().child(section("Just this chat"))
                    .child(button("personal-add","Add preference").on_click(move|_,w,cx|{
                        w.close_dialog(cx);let _=curr.update(cx,|s,cx|s.suggest_preference(None,"",w,cx));
                    })));
                for i in &session.personal {
                    let (handle,target,key)=(desk.clone(),id.clone(),i.id.clone());
                    body=body.child(row(brief(&i.text,150),"",tool(format!("forget.{key}"),Glyph::X,"Remove from this chat")
                        .on_click(move|_,_,cx|handle.update(cx,|d,cx|{
                            d.edit_chat(&target,false,cx,|c|c.preferences.personal.retain(|i|i.id!=key));
                            d.revoke_preferences(cx);
                        })),narrow,cx));
                }
                let mut available=d.profile.items.iter().filter(|i|d.profile.active(i)&&i.allowed_in(chat)
                    && (session.revision.is_none() || session.pinned.contains(&i.revision))).collect::<Vec<_>>();
                available.sort_by_key(|i|i.guide.is_none());
                body=body.child(section("Available from your profile")).child(caption("Select guides for this conversation. Check Details after sending to see what fit.",cx));
                if available.is_empty(){body=body.child(caption("No items available for this chat.",cx));}
                for i in available.iter().take(shown.get()) {
                    let (handle,target,key)=(desk.clone(),id.clone(),i.id.clone());
                    if let Some(guide)=&i.guide {
                        body=body.child(row(brief(&guide.title,80),brief(&guide.when,100),
                            Switch::new(format!("guide.{key}")).small().accessibility_label(brief(&guide.title,60)).checked(session.selected_guides.contains(&key))
                                .on_change(move|&on,_,cx|handle.update(cx,|d,cx|{
                                    d.edit_chat(&target,false,cx,|c|{
                                        if on{c.preferences.selected_guides.insert(key.clone());}else{c.preferences.selected_guides.remove(&key);}
                                    });
                                    d.revoke_preferences(cx);
                                })),narrow,cx));
                    }else {body=body.child(divider(cx)).child(div().text_sm().child(brief(&i.text,140))).child(caption(category_title(i.category),cx));}
                }
                if available.len()>shown.get(){
                    let shown=shown.clone();
                    body=body.child(button("more-profile","Show more").on_click(move|_,w,_|{shown.set(shown.get()+24);w.refresh();}));
                }
            }
            let view=weak.clone();
            dialog.title(dialog_heading(compact_label(w,"Chat preferences","Preferences"))).w((w.viewport_size().width-px(24.)).min(px(530.))).p(px(14.))
                .child(sheet("chat-prefs",w).child(body))
                .child(h_flex().flex_wrap().gap_2().child(button("open-profile","AI Profile").on_click(move|_,w,cx|{
                    w.close_dialog(cx);let _=view.update(cx,|s,cx|s.go(Area::Local.at("profile"),w,cx));
                })).child(button("finish-prefs","Done").primary().on_click(|_,w,cx|w.close_dialog(cx))))
        });
    }

    pub fn preference_details(&self,chat:&Conversation,t:&Turn,cx:&App)->Div {
        let snapshot=&t.preferences;
        let mut details=v_flex().gap_1().w_full().min_w_0().child(section("Preferences used"));
        if snapshot.isolated {return details.child(caption("Separate chat · No profile items sent.",cx));}
        if snapshot.history_blocked {details=details.child(caption("A preference used in the conversation changed. Cloak won’t reuse this reply.",cx));}
        if snapshot.items.is_empty() {return details.child(caption("No preferences included.",cx));}
        let profile=&self.desk.read(cx).profile;
        details=details.child(caption(format!("{} of {} included · Profile version {}",snapshot.count(),snapshot.items.len(),snapshot.revision),cx));
        let mut rest=std::collections::BTreeMap::new();
        let mut shown=0;
        let mut ordered=snapshot.items.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|r|!matches!(r.status,Use::Included|Use::Revoked));
        for r in ordered {
            if shown>=30 {
                *rest.entry(r.status.label()).or_insert(0)+=1;
                continue;
            }
            let label=profile.item(&r.id).or_else(||chat.preferences.personal.iter().find(|i|i.id==r.id))
                .filter(|i|i.revision==r.revision).map_or_else(||category_title(r.category).into(),|i|brief(i.label(),84));
            details=details.child(caption(format!("{} · {label}",r.status.label()),cx));
            shown+=1;
        }
        details.children(rest.into_iter().map(|(name,n)|caption(format!("{name} · {n} more"),cx)))
    }
}
