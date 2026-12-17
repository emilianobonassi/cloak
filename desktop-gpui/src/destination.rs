//! A destination change never forwards a conversation. Deliberately selected
//! text starts as an editable Ask draft, even when the source was an Agent.
use crate::{Area,Desk,Workspace,chat::{Conversation,Mode},cloud::{self,Route},ui::*};
use gpui_kit::component::input::{Textarea,TextareaState};
use std::{cell::Cell,rc::Rc};

#[derive(Clone,Copy,PartialEq)]
enum Section{Device,Providers,Models(Route)}

#[derive(Clone)]
struct Choice{route:Option<Route>,model:String}

impl Choice{
    fn current(&self,chat:&Conversation)->bool{
        self.model==chat.model&&self.route==chat.route&&!chat.adapter
    }
    fn name(&self,d:&Desk)->String{
        self.route.map_or_else(||d.models.label(&self.model),|r|format!("{} · {}",cloud::title(r),self.model))
    }
    fn available(&self,d:&Desk)->bool{
        self.route.map_or_else(||d.models.ready().any(|m|m.spec.id==self.model),|r|
            d.prefs.available_models(r).any(|m|m.upstream_model_id==self.model&&m.pricing.is_some()))
    }
}

fn option(id:impl Into<ElementId>,glyph:Glyph,label:&str,detail:&str,cx:&App)->Button{
    Button::new(id).ghost().w_full().h_auto().p_0().accessibility_label(format!("{label} · {detail}"))
        .child(h_flex().w_full().min_w_0().px_2().py_2().gap_2()
            .child(icon(glyph).text_color(cx.theme().muted_foreground))
            .child(v_flex().flex_1().min_w_0().gap_0p5()
                .child(div().w_full().text_sm().whitespace_normal().child(label.to_string()))
                .child(caption(detail.to_string(),cx).w_full().whitespace_normal()))
            .child(icon(Glyph::ChevronRight).text_color(cx.theme().muted_foreground)))
}
impl Workspace{
    pub fn pick_model(&self,w:&mut Window,cx:&mut Context<Self>){
        self.select_destination(false,w,cx);
    }
    pub fn select_destination(&self,providers:bool,w:&mut Window,cx:&mut Context<Self>){
        let key=self.chat.id.clone();
        let desk=self.desk.clone();
        let Some(chat)=desk.read(cx).chats.items.get(&key)else{return};
        let tab=Rc::new(Cell::new(if providers{Section::Providers}else{chat.route.map_or(Section::Device,Section::Models)}));
        let weak=cx.weak_entity();
        let query=cx.new(|cx|InputState::new(w,cx).placeholder("Search"));
        let scroll=ScrollHandle::new();
        let page=Rc::new(Cell::new(0usize));
        let (top,reset)=(scroll.clone(),page.clone());
        let watch=cx.subscribe_in(&query,w,move|_,_,e,w,_|{
            if matches!(e,InputEvent::Change){reset.set(0);top.set_offset(point(px(0.),px(0.)));w.refresh();}
        });
        w.open_dialog(cx,move|dialog,w,cx|{
            let _=&watch;
            let d=desk.read(cx);
            let Some(chat)=d.chats.items.get(&key)else{return dialog.title(dialog_heading("Conversation closed"))};
            let small=w.viewport_size().width<w.rem_size()*27.;
            let jump=|dest:crate::Route|{
                let weak=weak.clone();
                move|_:&ClickEvent,w:&mut Window,cx:&mut App|{
                    w.close_dialog(cx);
                    let _=weak.update(cx,|s,cx|s.go(dest.clone(),w,cx));
                }
            };
            let show=|next|{
                let (tab,query,scroll,page)=(tab.clone(),query.clone(),scroll.clone(),page.clone());
                move|_:&ClickEvent,w:&mut Window,cx:&mut App|{
                    tab.set(next);page.set(0);
                    scroll.set_offset(point(px(0.),px(0.)));
                    query.update(cx,|q,cx|q.set_value("",w,cx));
                    w.refresh();
                }
            };
            let choose=|choice:Choice|{
                let (view,key)=(weak.clone(),key.clone());
                move|_:&ClickEvent,w:&mut Window,cx:&mut App|{
                    w.close_dialog(cx);
                    let _=view.update(cx,|s,cx|s.choose_destination(&key,choice.clone(),w,cx));
                }
            };
            let mut body=stack().gap_2();
            if chat.origin.is_none(){
                body=body.child(h_flex().gap_1().flex_wrap().children([
                    ("pick-device",if small{"Local"}else{"On this device"},Section::Device),
                    ("pick-cloud","Cloud",Section::Providers)
                ].into_iter().map(|(id,label,scope)|{
                    let active=(tab.get()==Section::Device)==(scope==Section::Device);
                    button(id,label).aria_selected(active).when_else(active,|b|b.primary(),|b|b.ghost()).on_click(show(scope))
                })));
            }
            let mut items=v_flex().w_full().min_w_0().gap_1();
            let terms=query.read(cx).value().trim().to_lowercase();
            let matches=|name:&str|terms.is_empty()||name.to_lowercase().contains(&terms);
            const PAGE:usize=12;
            let index=page.get();
            let mut n=0;
            let footer;
            let show_query;
            match tab.get(){
                Section::Device=>{
                    let ready=d.models.ready();
                    show_query=ready.count()>5||!terms.is_empty();
                    if d.models.ready().next().is_none(){
                        body=body.child(caption("Download or import a model in Local to start a conversation on this device.",cx));
                    }else if !chat.turns.is_empty()||chat.route.is_some(){
                        body=body.child(caption("Switching models starts a new chat. Choose what to take with you.",cx));
                    }
                    for model in d.models.ready(){
                        let spec=&model.spec;
                        if !matches(&spec.display_name)&&!matches(&spec.id){continue}
                        n+=1;if (n-1)/PAGE!=index{continue}
                        let choice=Choice{route:None,model:spec.id.clone()};
                        let current=choice.current(chat);
                        let info=if current{"Current model".to_string()}else{format!("On this device · {} GB memory",spec.memory_gib)};
                        items=items.child(option(format!("choose.{}",spec.id),if current{Glyph::Check}else{Glyph::Cpu},&spec.display_name,&info,cx)
                            .tooltip(spec.id.clone()).on_click(choose(choice)));
                    }
                    footer=button("manage",if small{"Library"}else{"Manage models"}).on_click(jump(Area::Local.at("models")));
                }
                Section::Providers=>{
                    show_query=true;
                    body=body.child(caption("Choose a provider to see its models and prices. No message will be sent.",cx));
                    for r in cloud::routes(){
                        if !matches(cloud::title(r))&&!matches(r.as_str()){continue}
                        let subtitle=d.connection_issue(r).unwrap_or_else(||cloud::who(r));
                        let label=cloud::title(r);
                        items=items.child(Button::new(format!("pick.{}",r.as_str())).ghost().h_auto().p_0().w_full()
                            .accessibility_label(format!("{label} · {subtitle}")).tooltip(subtitle)
                            .child(h_flex().w_full().gap_2().px_2().py_2()
                                .child(brand(cloud::mark(r),22.,cx))
                                .child(v_flex().flex_1().min_w_0().gap_0p5().child(div().w_full().text_sm().whitespace_normal().child(label))
                                    .child(caption(subtitle,cx).w_full().whitespace_normal()))
                                .child(icon(Glyph::ChevronRight))).on_click(show(Section::Models(r))));
                        n+=1;
                    }
                    footer=button("cloud-picker",if small{"Compare"}else{"Compare providers"}).on_click(jump(Area::Cloud.home()));
                }
                Section::Models(r)=>{
                    show_query=true;
                    body=body.child(h_flex().flex_wrap().gap_1()
                        .child(tool("pick-back",Glyph::ArrowLeft,"All providers").on_click(show(Section::Providers)))
                        .child(section(cloud::title(r))))
                        .child(caption(format!("{} · {}",d.prefs.destination(r),cloud::who(r)),cx));
                    if let Some(issue)=d.connection_issue(r){
                        body=body.child(caption(format!("{issue} You can prepare a draft."),cx));
                    }
                    for m in d.prefs.available_models(r){
                        if !matches(&m.display_name)&&!matches(&m.upstream_model_id){continue}
                        let choice=Choice{route:Some(r),model:m.upstream_model_id.clone()};
                        let current=choice.current(chat);
                        if n/PAGE==index{
                            let info=cloud::price(m);
                            items=items.child(option(("pick-model",n),if current{Glyph::Check}else{Glyph::Cloud},&m.display_name,&info,cx)
                                .tooltip(format!("{} · {info}",m.upstream_model_id))
                                .disabled(m.pricing.is_none()).on_click(choose(choice)));
                        }
                        n+=1;
                    }
                    if n==0&&terms.is_empty(){body=body.child(caption("Open provider settings for model availability.",cx));}
                    footer=button("pick-settings",if small{"Settings"}else{"Provider settings"}).on_click(jump(Area::Cloud.at(r.as_str())));
                }
            }
            if show_query{body=body.child(search("pick-filter",&query,"Search by name or ID"));}
            if tab.get()!=Section::Providers&&n>PAGE{
                let pages=n.div_ceil(PAGE);
                let go=|i:usize|{
                    let (page,scroll)=(page.clone(),scroll.clone());
                    move|_:&ClickEvent,w:&mut Window,_:&mut App|{
                        page.set(i);scroll.set_offset(point(px(0.),px(0.)));w.refresh();
                    }
                };
                body=body.child(h_flex().gap_2().flex_wrap()
                    .child(tool("models-prev",Glyph::ChevronLeft,"Previous models").disabled(index==0).on_click(go(index.saturating_sub(1))))
                    .child(caption(format!("{} / {pages}",index+1),cx))
                    .child(tool("models-next",Glyph::ChevronRight,"More models").disabled(index+1>=pages).on_click(go(index+1)))
                    .child(caption(count(n,"model","models"),cx)));
            }
            if index>0&&index*PAGE>=n{page.set(0);w.refresh();}
            if n==0&&!terms.is_empty(){body=body.child(caption("No matches. Try fewer words.",cx));}
            dialog.title(dialog_heading(if small{"Models"}else{"Choose a model"}))
                .w((w.viewport_size().width-px(24.)).min(px(540.))).p_4()
                .child(sheet("model-options",w).max_h((w.viewport_size().height*0.64).min((w.viewport_size().height-w.rem_size()*6.-px(64.)).max(px(80.)))).track_scroll(&scroll).child(body.child(items)))
                .child(h_flex().flex_wrap().justify_end().gap_1().child(footer)
                    .when(!small,|r|r.child(button("pick-close","Done").ghost().on_click(|_,w,cx|w.close_dialog(cx)))))
        });
    }
}
impl Workspace{
    fn choose_destination(&mut self,key:&str,choice:Choice,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let d=desk.read(cx);
        let Some(chat)=d.chats.items.get(key).filter(|c|self.chat.id==c.id&&!c.deleting)else{return};
        if choice.current(chat){return;}
        if !choice.available(d){self.notice("The model list changed. Choose a model again.",cx);return;}
        if chat.turns.is_empty()&&chat.route==choice.route{
            self.edit_current(false,cx,|c|{c.model=choice.model;c.adapter=false;});
            self.chat.input.update(cx,|i,cx|i.focus(w,cx));
            return;
        }
        if let Some(origin)=chat.origin.clone(){
            if choice.route.is_none(){
                self.preview_in_chat(chat.title(),origin,w,cx);
                self.edit_current(false,cx,|c|{c.model=choice.model;c.adapter=false;});
            }
            return;
        }
        if !chat.started(){
            self.open_choice(choice,String::new(),chat.saved,w,cx);
            return;
        }
        let key=key.to_owned();
        let draft=cx.new(|cx|TextareaState::new(w,cx).auto_grow(3,7).placeholder("Optional text for the new chat"));
        let version=Rc::new(Cell::new(None));
        let weak=cx.weak_entity();
        let watch=cx.subscribe_in(&draft,w,|_,_,e,w,_|if matches!(e,InputEvent::Change){w.refresh();});
        w.open_dialog(cx,move |dialog,w,cx|{
            let _=&watch;
            let d=desk.read(cx);
            let Some(chat)=d.chats.items.get(&key).filter(|c|!c.deleting)else{return dialog.title(dialog_heading("Conversation closed"))};
            let compact=w.viewport_size().width<w.rem_size()*26.;
            let saved=chat.saved&&d.prefs.save_chats;
            let available=choice.available(d);
            let with_text=!draft.read(cx).value().trim().is_empty();
            let changed=with_text&&version.get().is_some_and(|v|v!=chat.version);
            let title=choice.name(d);
            let mut body=stack().gap_2()
                .child(section(title))
                .child(caption(if saved{"New saved chat · Ask"}else{"New temporary chat · Ask"},cx))
                .child(caption("Your current chat stays here. Only the text below becomes a draft. Files, project access and previous messages stay behind.",cx));
            if let Some(r)=choice.route{
                body=body.child(caption(format!("{} · {}. Review before sending.",d.prefs.destination(r),cloud::who(r)),cx));
                if let Some(issue)=d.connection_issue(r){body=body.child(caption(issue,cx));}
            }
            let load=|text:String|{
                let (draft,version,revision)=(draft.clone(),version.clone(),chat.version);
                move|_:&ClickEvent,w:&mut Window,cx:&mut App|{
                    version.set(Some(revision));
                    draft.update(cx,|i,cx|{i.set_value(text.clone(),w,cx);let end=i.value().len();i.set_selections(vec![(end..end,false)],cx);i.focus(w,cx);});
                    w.refresh();
                }
            };
            let mut actions=h_flex().gap_1().flex_wrap();
            if with_text{
                actions=actions.child(button("excerpt-clear","Clear").ghost().on_click(load(String::new())));
            }else{
                if !chat.draft.trim().is_empty(){
                    actions=actions.child(button("excerpt-draft","Use draft").on_click(load(chat.draft.clone())));
                }
                if let Some(turn)=chat.selected_history(Some(&d.profile)).last()
                    &&turn.mode==Mode::Ask&&!turn.preferences.imported&&turn.preferences.documents.is_empty()
                    &&turn.sources.is_empty()&&turn.preferences.history.is_empty()&&turn.preferences.count()==0
                    &&!turn.answer.trim().is_empty(){
                    actions=actions.child(button("excerpt-turn","Last selected reply").on_click(load(format!("{}\n\n{}",turn.question,turn.answer))));
                }else if !chat.turns.is_empty(){body=body.child(caption("To bring a private or project reply across, copy just the words you want.",cx));}
            }
            body=body.child(actions)
                .child(Textarea::new(&draft).accessibility_id("excerpt").aria_label("Text for the new chat"));
            if !available{body=body.child(caption("This model is no longer available. Close this dialog and choose another.",cx));}
            if changed{body=body.child(caption("The source conversation changed. Clear the excerpt and review the latest version.",cx));}
            let (weak,choice,draft,id)=(weak.clone(),choice.clone(),draft.clone(),key.clone());
            let revision=chat.version;
            dialog.w((w.viewport_size().width-px(24.)).min(px(562.))).p_4()
                .title(dialog_heading(if compact{"New chat"}else{"Review your new chat"}))
                .child(sheet("switch-model",w).max_h((w.viewport_size().height*0.64).min((w.viewport_size().height-w.rem_size()*6.-px(64.)).max(px(80.)))).child(body))
                .child(h_flex().gap_2().flex_wrap().justify_end()
                    .when(!compact,|r|r.child(button("excerpt-cancel","Cancel").ghost().on_click(|_,w,cx|w.close_dialog(cx))))
                    .child(button("excerpt-new",if compact{"Start"}else if with_text{"Open draft"}else{"Start empty"}).primary().disabled(changed||!available)
                        .on_click(move|_,w,cx|{
                            let text=draft.read(cx).value().to_string();
                            w.close_dialog(cx);
                            let _=weak.update(cx,|s,cx|{
                                let d=s.desk.read(cx);
                                let Some(c)=d.chats.items.get(&id).filter(|c|s.chat.id==c.id&&!c.deleting)else{return;};
                                if (!text.trim().is_empty()&&c.version!=revision)||!choice.available(d){
                                    s.notice("The chat or model changed. Review again.",cx);
                                    return;
                                }
                                s.open_choice(choice.clone(),text,saved&&c.saved,w,cx);
                            });
                        })))
        });
    }

    fn open_choice(&mut self,choice:Choice,draft:String,saved:bool,w:&mut Window,cx:&mut Context<Self>){
        let id=self.desk.update(cx,|d,cx|{
            let id=d.new_chat(cx);
            if let Some(c)=d.chats.items.get_mut(&id){
                c.saved&=saved&&!self.bar_open();
                c.route=choice.route;
                c.model=choice.model;
                c.preferences.separate=self.bar_open()||c.route.is_some()||!draft.is_empty();
            }
            if !draft.is_empty(){d.edit_chat(&id,false,cx,|c|c.draft=draft);}
            id
        });
        self.go(Area::Chat.at(id),w,cx);
    }
}
