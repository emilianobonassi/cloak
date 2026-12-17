use crate::{guide::Reader, settings::Appearance, ui::*, *};
use gpui_kit::component::{
    command::{Command, CommandItem, CommandState},
    sidebar::{Sidebar, SidebarMenu, SidebarMenuItem},
};
use std::{cell::Cell, collections::HashMap, mem, rc::Rc};

struct LinkFocus {
    key:ElementId,
    route:Route,
    focus:FocusHandle,
    bounds:Rc<Cell<Bounds<Pixels>>>,
}

struct Visit {
    link:Option<LinkFocus>,
    route: Route,
    scroll: ScrollHandle,
    reader: Option<Reader>,
    focus: Option<WeakFocusHandle>,
    query: Option<Entity<InputState>>,
    draft: Option<chat::DraftPosition>,
}

pub struct Workspace {
    pub incoming:crate::opening::Incoming,
    pub incoming_query:Entity<InputState>,
    pub preferences:crate::settings::Preferences,
    pub desk: Entity<Desk>,
    pub chat: chat::ChatView,
    pub regents:crate::regents::Regents,
    pub funds:crate::funds::Funds,
    pub legacy:crate::legacy::Legacy,
    pub work:work::Work,
    pub short:bool,
    pub focus: FocusHandle,
    pub route: Route,
    pub scroll: ScrollHandle,
    pub reader: Option<Reader>,
    pub profile_view:profile_view::ProfileView,
    pub model_view:model_view::ModelView,
    pub file_view:file_view::FileView,
    pub books:Browse,
    pub inbox:Browse,
    pub web:web_view::WebView,
    pub recipes:recipe_view::RecipeView,
    pub voice:voice_view::VoiceView,
    pub media:media_view::MediaView,
    pub cloud:crate::cloud_view::CloudView,
    pub apps:crate::apps_view::AppView,
    pub backup:backup_view::Backup,
    pub copies:Browse,
    pub pack:pack_view::PackView,
    pub audit:Browse,
    pub pins:Browse,
    pub rules:Browse,
    pub swarm:swarm_view::SwarmView,
    pub reading:HashMap<String,usize>,
    pub tray:cloak_core::PrivateInboxStatus,
    pub narrow: bool,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    recent: HashMap<Area, Route>,
    pub surface:WindowRole,
    hide_sidebar: bool,
    drawer: Option<WeakFocusHandle>,
    link_focus:Option<LinkFocus>,
    pub page_filters:std::cell::RefCell<Vec<(Entity<InputState>,ScrollAnchor)>>,
    guide_filter: Entity<InputState>,
    message: Option<String>,
}

impl Workspace {
    pub fn new(desk: Entity<Desk>, route: Route, surface: WindowRole, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let guide_filter = filter_field("Search",window,cx);
        cx.subscribe_in(&guide_filter, window, |this, field, event, w, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => {
                let query = field.read(cx).value();
                let guide = &this.desk.read(cx).guide;
                if let Some(result) = guide.results(&query).first() {
                    let route = result.route(&query);
                    this.go(route, w, cx);
                }
            }
            _ => {}
        }).detach();
        cx.on_focus_lost(window, |s, w, cx| w.focus(&s.focus, cx)).detach();
        cx.observe_in(&desk, window, |s, _, w, cx| {s.sync_providers(cx);s.sync_regents(cx);s.sync_funds(cx);s.sync_hub(cx);s.sync_work(cx);s.sync_handoff(cx);s.sync_leases(cx);s.sync_chat(w,cx);s.sync_files(cx);s.sync_backup(cx);s.sync_recipe(cx);s.sync_voice(cx);s.sync_media(cx);s.sync_swarm(cx);s.sync_pack(cx);cx.notify();}).detach();
        cx.observe_window_appearance(window, |s, w, cx| {
            let prefs = s.desk.read(cx).prefs.clone();
            if prefs.appearance == Appearance::System { prefs.apply_theme(Some(w), cx); }
        }).detach();
        let mut this = Self {
            incoming:Default::default(),incoming_query:crate::opening::Incoming::filter(window,cx),
            preferences:crate::settings::Preferences::new(&desk,window,cx),
            regents:crate::regents::Regents::new(window,cx),
            funds:crate::funds::Funds::new(window,cx),
            legacy:crate::legacy::Legacy::new(window,cx),
            work:work::Work::new(window,cx),
            apps:crate::apps_view::AppView::new(window,cx),
            cloud:crate::cloud_view::CloudView::new(window,cx),backup:Default::default(),copies:Browse::new(window,cx),pack:pack_view::PackView::new(window,cx),audit:Browse::new(window,cx),pins:Browse::new(window,cx),rules:Browse::new(window,cx),swarm:swarm_view::SwarmView::new(window,cx),media:media_view::MediaView::new(window,cx),voice:voice_view::VoiceView::new(window,cx),recipes:recipe_view::RecipeView::new(window,cx),reading:HashMap::new(),web:web_view::WebView::new(window,cx),inbox:Browse::new(window,cx),tray:Default::default(),books:Browse::new(window,cx),file_view:file_view::FileView::new(window,cx),model_view:model_view::ModelView::new(window,cx),profile_view:profile_view::ProfileView::new(window,cx),desk, focus, route, chat:chat::ChatView::new(window,cx),short:false, scroll: ScrollHandle::new(), reader: None, narrow: false,
            back: vec![], forward: vec![], recent: HashMap::new(), surface,
            hide_sidebar: surface!=WindowRole::Main, drawer: None, link_focus:None, page_filters:Default::default(), guide_filter, message: None,
        };
        if this.bar_open(){this.bind_quick(window,cx);}
        this.sync_system_settings(cx);
        this.local_reader(window,cx);
        this.open_reader(window, cx);
        this.activate_chat(window,cx);
        this.focus_setting(window,cx);
        this.sync_providers(cx);this.sync_regents(cx);this.sync_funds(cx);this.sync_handoff(cx);
        this.sync_work(cx);
        this.sync_swarm(cx);
        if this.route==Area::Local.at("files"){this.query_files(0,cx);}
        this
    }

    pub fn heading(&self, cx: &App) -> String {
        if self.route.area == Area::Help {
            return self.desk.read(cx).guide.get(&self.route.key).map_or("Offline recovery", |p| p.title.as_str()).into();
        }
        self.route.tab().map_or_else(|| self.route.area.label().to_owned(), |t| t.title.into())
    }

    fn visit(&mut self, next: Visit, w: &mut Window, cx: &mut Context<Self>) -> Visit {
        let focus=self.drawer.take().or_else(||w.focused(cx).map(|f|f.downgrade()));
        if self.route==crate::opening::route()&&self.route!=next.route{self.incoming.leave();}
        self.leave_welcome(&next.route,cx);
        self.leave_dictation(cx);
        let draft=self.remember_chat(cx);
        let query=if self.route.area==Area::Settings{
            self.preferences.stop();
            let field=&mut self.preferences.search;
            (!field.read(cx).value().is_empty()).then(||mem::replace(field,settings::Preferences::search_input(w,cx)))
        }else{None};
        if let Some(input)=next.query{self.preferences.search=input;}
        if self.route.area==Area::Local&&self.route.key=="models"&&self.route!=next.route{self.model_view.leave();}
        self.reading.clear();
        if self.route.area==Area::Private{self.funds.stop();}
        if self.route.area==Area::Regents{self.regents.stop();}
        if self.route.area==Area::Work{self.work.providers.stop();self.work.stop();self.work.photos.message=None;self.work.yukon.connection.message=None;self.work.bio.connection.message=None;}
        if self.route.area==Area::Apps{
            self.apps.created=None;
            self.apps.leases.hide();
            if self.route.key=="incognito"{self.apps.example.update(cx,|i,cx|i.set_value("",w,cx));}
        }
        if self.route.area==Area::Cloud&&next.route.area==Area::Cloud&&self.route!=next.route{
            self.cloud.show_proof=false;self.cloud.models.clear(w,cx);
        }
        if self.route==Area::Local.at("files") && self.file_view.target.take().is_some(){self.file_view.selected.clear();}
        let prior = Visit {
            route: mem::replace(&mut self.route, next.route),
            link:mem::replace(&mut self.link_focus,next.link),
            scroll: mem::replace(&mut self.scroll, next.scroll),
            reader: mem::replace(&mut self.reader, next.reader), focus, query, draft,
        };
        if !prior.route.is_welcome(){self.recent.insert(prior.route.area, prior.route.clone());}
        if self.route.area==Area::Work&&self.route.key=="taskmarket"
            &&let Some(key)=&self.route.detail&&self.work.requests.forms.contains_key(key){self.work.requests.recent=Some(key.clone());}
        self.message = None;
        self.sync_system_settings(cx);
        self.local_reader(w,cx);
        self.open_reader(w, cx);
        self.restore_focus(next.focus,w,cx);
        self.activate_chat(w,cx);
        if let Some(position)=next.draft{self.restore_draft(position,w,cx);}
        self.sync_providers(cx);self.sync_regents(cx);self.sync_funds(cx);self.sync_handoff(cx);
        self.sync_work(cx);
        self.sync_swarm(cx);
        self.sync_pack(cx);
        if self.route==Area::Local.at("files") && self.file_view.hits.is_none(){self.query_files(0,cx);}
        if !self.bar_open(){w.set_window_title(&self.desk.read(cx).title(self.route.area));}
        cx.notify();
        prior
    }

    pub fn go(&mut self, route: Route, w: &mut Window, cx: &mut Context<Self>) {
        if self.bar_open()&&route.area!=Area::Chat{
            self.desk.read(cx).launch(Intent::Continue(w.window_handle(),self.route.clone(),route));
            return;
        }
        if route == self.route && !(route.area==Area::Settings && !self.preferences.search.read(cx).value().is_empty()) {
            self.focus_setting(w,cx);
            if self.drawer.is_some(){self.toggle_sidebar(true,w,cx);}
            cx.notify();
            return;
        }
        let previous = self.visit(Visit { route, link:None, scroll: ScrollHandle::new(), reader: None, focus:None, query:None, draft:None }, w, cx);
        self.focus_setting(w,cx);
        self.back.push(previous);
        if self.back.len() > 50 { self.back.remove(0); }
        self.forward.clear();
    }

    pub(crate) fn area(&mut self, area: Area, w: &mut Window, cx: &mut Context<Self>) {
        let next = if area==Area::Settings&&self.on_welcome(){Area::Settings.home()} else if area == self.route.area { self.route.clone() } else {
            self.recent.get(&area).cloned().unwrap_or_else(|| area.home())
        };
        self.go(next, w, cx);
    }

    pub fn return_from_welcome(&mut self,w:&mut Window,cx:&mut Context<Self>){
        while self.back.last().is_some_and(|v|v.route.is_welcome()){self.back.pop();}
        let next=self.back.pop().unwrap_or_else(||Visit{route:Area::Chat.home(),link:None,scroll:ScrollHandle::new(),reader:None,focus:None,query:None,draft:None});
        self.visit(next,w,cx);
        self.forward.clear();
    }

    fn history(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let dest = if forward { self.forward.pop() } else { self.back.pop() };
        if let Some(visit) = dest {
            let prev = self.visit(visit, w, cx);
            if forward { self.back.push(prev); } else { self.forward.push(prev); }
        }
    }

    pub fn remove_visits_to_deleted_chats(&mut self, cx:&App) {
        if self.desk.read(cx).chats.loading()||self.desk.read(cx).chats.failed()>0{return;}
        let items=&self.desk.read(cx).chats.items;
        let live=|v:&Visit|v.route.area!=Area::Chat || items.contains_key(&v.route.key);
        self.back.retain(live);
        self.forward.retain(live);
        self.recent.retain(|area,r|*area!=Area::Chat || items.contains_key(&r.key));
    }

    pub fn notice(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.message = Some(message.into());
        cx.notify();
    }

    pub fn link(&self, id: impl Into<ElementId>, label: impl Into<SharedString>, route: Route, cx: &Context<Self>) -> Button {
        let id=id.into();
        button(id.clone(),label)
            .when_some(self.link_focus.as_ref().filter(|link|link.key==id&&link.route==route),|b,link|{
                let bounds=link.bounds.clone();
                b.track_focus(&link.focus).child(canvas(move|rect,_,_|bounds.set(rect),|_,_,_,_|{}).absolute().inset_0())
            })
            .on_click(cx.listener(move|s,e,w,cx|{
                if matches!(e,ClickEvent::Keyboard(_)){
                    s.link_focus=w.focused(cx).map(|focus|LinkFocus{key:id.clone(),route:route.clone(),focus,bounds:Default::default()});
                }
                s.go(route.clone(),w,cx);
            }))
    }

    pub fn back_link(&self,id:&'static str,label:impl Into<SharedString>,route:Route,cx:&Context<Self>)->Button{
        button(id,label).ghost().icon(chevron(false,cx)).on_click(cx.listener(move|s,_,w,cx|{
            if s.back.last().is_some_and(|v|v.route==route) {s.history(false,w,cx);}
            else {s.go(route.clone(),w,cx);}
        }))
    }

    pub fn palette(&self, w: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|cx| CommandState::new(w, cx));
        let mut entries = vec![];
        let mut add=|route:Route,item:CommandItem,section:&str,title:&str|{
            let label=if section.is_empty(){title.into()}else{format!("{section}  /  {title}")};
            let width=label.chars().count() as f32*0.57+5.;
            let item=item.label(label);
            let (section,title)=(section.to_owned(),title.to_owned());
            let wrapped=item.clone().child(move|w,cx|{
                let name=middle(&title,if w.viewport_size().width<w.rem_size()*18.{40}else{90});
                v_flex().w_full().min_w_0().whitespace_normal().text_start(cx)
                    .child(name).when(!section.is_empty(),|v|v.child(caption(section.clone(),cx).w_full().text_start(cx)))
            });
            entries.push((route,item,wrapped,width));
        };
        for area in Area::MAIN.into_iter().chain([Area::Settings, Area::Help]) {
            add(area.home(),CommandItem::new().icon(area.icon()),"",area.label());
            for tab in area.tabs() {
                add(area.at(tab.key),CommandItem::new().icon(tab.icon).keywords([tab.key]),area.label(),tab.title);
            }
        }
        for &(key,name,terms) in crate::navigation::MODEL_PAGES{
            if key=="apple"&&!cfg!(target_os="macos"){continue;}
            add(Area::Local.at("models").detail(key),CommandItem::new().icon(Glyph::Cpu).keywords([terms]),"Models",name);
        }
        for &(page,key,name,terms) in crate::settings::TOPICS{
            let route=Route::setting(page,key);
            if route.tab().is_some_and(|t|t.title==name){continue;}
            add(route,CommandItem::new().icon(Glyph::Settings).keywords([terms]),"Settings",name);
        }
        for chat in self.desk.read(cx).chats.sorted("") {
            add(Area::Chat.at(&chat.id),CommandItem::new().icon(Glyph::MessageSquare),"Chat",&chat.title());
        }
        for page in &self.desk.read(cx).guide.pages {
            add(Area::Help.at(&page.key),CommandItem::new().icon(Glyph::BookOpen).keywords(page.aliases.clone()),"Guide",&page.title);
        }
        let entries = Rc::new(entries);
        let initial = Cell::new(true);
        let weak = cx.weak_entity();
        w.open_dialog(cx, move |dialog, w, cx| {
            if initial.replace(false) { state.update(cx, |s, cx| s.focus(w, cx)); }
            let items = entries.clone();
            let view = weak.clone();
            let width=(w.viewport_size().width-px(24.)).min(px(560.));
            dialog.w(width).p_2().close_button(false).on_ok(|_,_,cx|{cx.propagate();false})
                .child(Command::new(&state).placeholder("Search pages, settings, chats and help")
                    .aria_label("Search Cloak").bordered(false).highlight_matches(true)
                    .items(entries.iter().map(|(_,item,wrapped,need)|if width < w.rem_size() * *need{wrapped.clone()}else{item.clone()}))
                    .max_h((w.viewport_size().height-px(180.)).min(px(390.)))
                    .on_confirm(move |index, w, cx| {
                        if let Some((route,..)) = items.get(index.row) {
                            w.close_dialog(cx);
                            let _ = view.update(cx, |this, cx| {
                                if this.bar_open() && route.area==Area::Chat && !route.key.is_empty() && this.route!=*route {
                                    this.desk.read(cx).launch(Intent::Continue(w.window_handle(),this.route.clone(),route.clone()));
                                }else{this.go(route.clone(),w,cx);}
                            });
                        }
                    }))
        });
    }

    fn rail(&self, labels: bool, height:Pixels, cx: &mut Context<Self>) -> Div {
        let color = cx.theme().link;
        let items=(Area::MAIN.len()+2) as f32;
        let slot=((height.as_f32()-48.)/items-3.5).floor().clamp(24.,if labels{49.}else{38.});
        let rail_button = |area: Area, cx: &mut Context<Self>| {
            let selected = area == self.route.area;
            let name = area.short();
            let item = v_flex().gap_1().items_center()
                .child(Icon::new(area.icon()).size(px(18.)))
                .when(labels, |it| it.child(div().text_size(px(11.)).line_height(px(13.)).child(name)));
            Button::new(format!("rail.{area:?}")).ghost().accessibility_label(area.label())
                .tooltip(area.label()).aria_selected(selected)
                .p_0().w_full().h(px(slot)).rounded(px(9.))
                .when(selected, |b| b.bg(cx.theme().sidebar_accent).text_color(color))
                .child(item).on_click(cx.listener(move |s, _, w, cx| s.area(area, w, cx)))
        };
        v_flex().h_full().w(px(if labels {74.} else {54.})).px(px(7.)).py(px(6.)).gap(px(3.))
            .flex_shrink_0().items_center().bg(sidebar_color(cx)).border_e(px(1.), cx).border_color(cx.theme().border)
            .child(Button::new("apps.wheel").ghost().p_0().h(px(36.)).w_full().accessibility_label("Apps wheel").tooltip("Apps wheel")
                .child(crown(23., cx)).on_click(cx.listener(|s, _, w, cx| s.wheel(w, cx))))
            .children(Area::MAIN.map(|a| rail_button(a, cx)))
            .child(div().flex_1())
            .child(rail_button(Area::Help, cx)).child(rail_button(Area::Settings, cx))
    }

    pub fn find(&mut self,w:&mut Window,cx:&mut Context<Self>){
        if self.drawer.is_none(){self.find_on_page(w,cx);return;}
        let field=match self.route.area{
            Area::Chat=>&self.chat.query,
            Area::Help=>&self.guide_filter,
            _=>{
                self.drawer=None;
                w.focus(&self.focus,cx);
                self.find_after_layout(w,cx);
                cx.notify();
                return;
            }
        };
        field.update(cx,|f,cx|{f.focus(w,cx);f.select_all(w,cx);});
    }

    pub(crate) fn find_after_layout(&self,w:&mut Window,cx:&Context<Self>){
        let view=cx.weak_entity();
        let target=self.route.clone();
        w.on_next_frame(move|w,cx|{let _=view.update(cx,|s,cx|{
            if s.route==target&&s.focus.is_focused(w){s.find_on_page(w,cx);}
        });});
    }

    fn sidebar(&self, width: Pixels, small: bool, cx: &mut Context<Self>) -> AnyElement {
        let area = self.route.area;
        let mut header = v_flex().w_full().min_w_0().px(px(4.)).pt(px(6.)).pb(px(6.)).gap_2()
            .child(h_flex().w_full().flex_row_dir(cx).gap(px(3.))
                .child(div().flex_1().text_size(rems(1.)).font_semibold().min_w_0().child(if area==Area::Help{"Guide"}else{area.short()}))
                .when(small, |h| h.child(tool("drawer.close", Glyph::X, "Close sidebar")
                    .on_click(cx.listener(|s, _, w, cx| s.toggle_sidebar(true,w,cx)))))
                .child(tool("search.all", Glyph::Search, "Search Cloak").on_click(cx.listener(|s, _, w, cx| s.palette(w, cx)))));
        let choose=|route:Route|cx.listener(move|s,e:&ClickEvent,w,cx|{
            let focus=w.focused(cx).filter(|_|!small&&matches!(e,ClickEvent::Keyboard(_)));
            s.go(route.clone(),w,cx);
            if let Some(focus)=focus{w.focus(&focus,cx);}
        });
        let mut items = Vec::new();
        if area == Area::Help {
            let query = self.guide_filter.read(cx).value();
            let group = &self.desk.read(cx).guide;
            let list = group.results(&query);
            let total = list.len();
            let links: Vec<_> = list.into_iter().map(|p| (p.title.clone(), p.route(&query))).collect();
            header = header.child(search("guide.query", &self.guide_filter, "Search the guide"))
                .child(caption(if total == 0 {"No matches. Try fewer words.".into()} else {count(total, "page", "pages")}, cx));
            for (label, route) in links {
                items.push(SidebarMenuItem::new(label).id(format!("guide.{}", route.key)).active(self.route.key == route.key)
                    .on_click(choose(route)));
            }
        } else if area == Area::Chat {
            return self.chat_sidebar(width,header,cx);
        } else {
            for tab in area.tabs() {
                items.push(SidebarMenuItem::new(tab.title).id(format!("tab.{}",tab.key))
                    .icon(tab.icon).active(self.route.key == tab.key)
                    .on_click(choose(area.at(tab.key))));
            }
        }
        Sidebar::new(format!("sidebar.{area:?}")).w(width).collapsible(false).header(header).child(SidebarMenu::new().gap_1().children(items)).into_any_element()
    }

    fn restore_focus(&self,prior:Option<WeakFocusHandle>,w:&mut Window,cx:&mut App){
        w.focus(&self.focus,cx);
        if let Some(prior)=prior{
            let root=self.focus.clone();
            let target=self.link_focus.as_ref().filter(|link|prior==link.focus)
                .map(|link|(self.scroll.clone(),link.bounds.clone()));
            w.on_next_frame(move|w,cx|{
                if root.is_focused(w)&&let Some(f)=prior.upgrade()&&f.is_rendered(w){
                    if let Some((scroll,bounds))=target{
                        let view=scroll.bounds();
                        let item=bounds.get();
                        if item.top()<view.top()||item.bottom()>view.bottom(){
                            scroll.set_offset(scroll.offset()+point(px(0.),view.center().y-item.center().y));
                        }
                    }
                    w.focus(&f,cx);
                }
            });
        }
    }

    fn toggle_sidebar(&mut self, small: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.bar_open(){self.palette(w,cx);return;}
        if !small {self.hide_sidebar = !self.hide_sidebar;}
        else if let Some(prior)=self.drawer.take(){self.restore_focus(Some(prior),w,cx);}
        else{
            self.drawer=Some(w.focused(cx).as_ref().unwrap_or(&self.focus).downgrade());
            w.focus(&self.focus,cx);
        }
        cx.notify();
    }

    fn bar(&self, small: bool, wide:bool, cx: &mut Context<Self>) -> Div {
        let prefs = &self.desk.read(cx).prefs;
        let network = prefs.network();
        let show_id = prefs.show_details;
        let id = format!("{:?}.{}", self.route.area, if self.route.area==Area::Chat {"conversation"} else {&self.route.key}).to_lowercase();
        let chat=self.desk.read(cx).chats.items.get(&self.route.key).filter(|_|self.route.area==Area::Chat);
        let heading=chat.map(|c|c.title()).unwrap_or_else(||
            if small || self.hide_sidebar { self.heading(cx) } else { APP_NAME.into() });
        let heading=if self.desk.read(cx).copies.parent.is_some(){format!("Restored · {heading}")}else{heading};
        h_flex().w_full().flex_row_dir(cx).flex_shrink_0().px(px(8.)).h(px(48.)).gap(px(4.)).border_b_1().border_color(cx.theme().border)
            .when(self.narrow,|h|h.px(px(4.)).gap(px(1.)))
            .child(tool("toggle-nav", Glyph::PanelLeft, "Toggle sidebar")
                .on_click(cx.listener(move |s, _, w, cx| s.toggle_sidebar(small, w, cx))))
            .child(tool("navigate.back", chevron(false,cx), "Back").disabled(self.back.is_empty())
                .on_click(cx.listener(|s, _, w, cx| s.history(false, w, cx))))
            .child(tool("navigate.forward", chevron(true,cx), "Forward").disabled(self.forward.is_empty())
                .on_click(cx.listener(|s, _, w, cx| s.history(true, w, cx))))
            .child(div().flex_1().min_w_0().ps(px(4.), cx).text_sm().font_semibold().truncate().child(heading))
            .when_some(chat,|h,chat|h
                .when(!self.narrow,|h|h.child(caption(chat.storage(),cx).mr_1()))
                .when(self.short && self.chat.list.read(cx).is_scrolled_up(),|h|h.child(tool("chat-latest",Glyph::ArrowDown,"Latest")
                    .on_click(cx.listener(|s,_,_,cx|s.chat.list.update(cx,|l,cx|l.scroll_to_end(cx))))))
                .when(!chat.turns.is_empty()&&!chat.running(),|h|h.child(tool("toggle-compose",
                    if self.chat.folded{Glyph::PanelBottomOpen}else{Glyph::PanelBottomClose},
                    if self.chat.folded{"Show composer"}else{"Hide composer for reading"})
                    .on_click(cx.listener(|s,_,w,cx|s.toggle_composer(w,cx)))))
                .when(!self.narrow,|r|r.child(tool("pop-out",if self.surface==WindowRole::Main{Glyph::ExternalLink}else{Glyph::Maximize2},
                    if self.surface==WindowRole::Main{"Pop out conversation"}else{"Return to main window"}).on_click(cx.listener(|s,_,w,cx|s.pop_out(w,cx)))))
                .child(tool("new-chat-top",Glyph::SquarePen,"New chat").on_click(cx.listener(|s,_,w,cx|s.start_chat(w,cx))))
                .child(tool("chat-options",Glyph::Ellipsis,"Conversation options").on_click(cx.listener(|s,_,w,cx|s.chat_options(w,cx)))))
            .when(self.desk.read(cx).apps.access.waiting.iter().any(|p|!p.answer.is_closed()),|h|h.child(tool("review-request",Glyph::ShieldCheck,"Review permission request")
                .text_color(cx.theme().link).on_click(cx.listener(|s,_,w,cx|s.go(Area::Apps.at("permissions"),w,cx)))))
            .when(self.desk.read(cx).check.is_some(),|h|h.child(tool("stop-check-global",Glyph::Square,"Stop isolated Linux check")
                .on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.stop_check(cx))))))
            .when(show_id && !self.narrow, |r| r.child(button("copy-id", brief(&id, 24)).max_w(px(190.)).ghost().tooltip("Copy page identifier")
                .on_click(cx.listener(move |s, _, _, cx| {copy(id.clone(), cx); s.notice("Identifier copied", cx);}))))
            .when(!self.narrow, |h| h.child(self.traffic_button(wide&&!show_id,cx)).child(self.link("privacy", network, Area::Settings.home(), cx).icon(if network == "Cloud allowed" { Glyph::Cloud } else { Glyph::LockKeyhole }).ghost()))
            .when(small || self.hide_sidebar, |h| h.child(tool("toolbar.palette", Glyph::Search, "Search Cloak").on_click(cx.listener(|s, _, w, cx| s.palette(w, cx)))))
            .when(self.route.area != Area::Help && (self.route.area!=Area::Chat || !self.narrow), |h| h.child(tool("toolbar.help", Glyph::CircleQuestionMark, "Help for this page")
                .on_click(cx.listener(|s, _, w, cx| s.go(s.route.guide(), w, cx)))))
    }

    fn content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.route.area {
            Area::Chat => self.chat_view(cx),
            Area::Settings => self.settings(cx),
            Area::Cloud=>self.cloud_page(cx),
            Area::Apps=>self.apps_page(cx),
            Area::Regents=>self.regents_page(cx),
            Area::Private=>self.funds_page(cx),
            Area::Work=>self.work_page(cx),
            Area::Local if self.route.key=="legacy"=>page_scroll("legacy",&self.scroll,self.narrow,cx).child(self.legacy_page(cx)).into_any_element(),
            Area::Local if self.route.key=="archive"=>self.backup_page(cx),
            Area::Local if self.route.key=="offline"=>self.offline_page(cx),
            Area::Local if self.route.key=="secrets"=>self.secrets_page(cx),
            Area::Local if self.route.key=="swarm"=>self.swarm_page(cx),
            Area::Local if self.route.key=="media"=>self.media_page(cx),
            Area::Local if self.route.key=="voice"=>self.voice_page(cx),
            Area::Local if self.route.key=="recipes"=>self.recipes_page(cx),
            Area::Local if self.route.key=="websites"=>self.websites(cx),
            Area::Local if self.route.key=="inbox"=>self.inbox_page(cx),
            Area::Local if self.route.key=="notebooks"=>self.notebooks_page(cx),
            Area::Local if self.route.key=="projects"=>self.projects_page(cx),
            Area::Local if self.route.key=="access"=>self.access_page(cx),
            Area::Local if self.route==crate::opening::route()=>self.open_files_page(cx),
            Area::Local if self.route.key=="files"=>self.files_page(cx),
            Area::Local if self.route.key=="models"=>self.models_page(cx),
            Area::Local if self.route.key=="benchmarks"=>self.performance_page(cx),
            Area::Local if self.route.key=="overview"=>self.local_overview(cx),
            Area::Local if self.route.key=="profile"=>self.profile_page(cx),
            Area::Help => self.guide_view(cx),
            _ => {
                let title = self.heading(cx);
                v_flex().size_full().items_center().justify_center().gap_4()
                    .child(crown(42., cx))
                    .child(section(title))
                    .child(self.link("read-guide", "Read the guide", self.route.guide(), cx)).into_any_element()
            }
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page_filters.get_mut().clear();
        let size = window.viewport_size();
        let width = size.width.as_f32();
        let prefs = &self.desk.read(cx).prefs;
        let zoom = prefs.zoom as f32 / 100.;
        let labels = prefs.show_labels && size.height >= px(540.) && zoom <= 1.3;
        let warning = self.desk.read(cx).settings_file.issue.map(|issue|issue.notice());
        let small = width < 760. * zoom.min(1.5);
        if !small&&let Some(prior)=self.drawer.take()&&!window.has_active_dialog(cx){self.restore_focus(Some(prior),window,cx);}
        let show_side = if small {self.drawer.is_some()} else { !self.hide_sidebar };
        let show_rail = show_side || !small && self.surface==WindowRole::Main;
        let rail_width = if show_rail { if labels {74.} else {54.} } else {0.};
        let side_width = if small {width - rail_width} else {(212. * zoom).min(300.)};
        let main_width = width - rail_width - if show_side {side_width} else {0.};
        self.narrow = main_width < 540. * zoom;
        self.short = size.height < px(550.*zoom.min(1.6));
        if self.route.area==Area::Chat {
            let max=((size.height.as_f32()*0.21)/(24.*zoom)).floor().clamp(1.,7.) as usize;
            let rows=(if self.short {1}else{2.min(max)},max);
            if self.chat.rows!=rows {
                self.chat.rows=rows;
                self.chat.input.update(cx,|i,cx|i.set_auto_grow(rows.0,rows.1,cx));
            }
        }
        window.set_rem_size(px(16. * zoom));
        h_flex().flex_row_dir(cx).id("workspace").size_full().relative().overflow_hidden().items_start()
            .bg(cx.theme().background).text_color(cx.theme().foreground).text_sm().track_focus(&self.focus)
            .key_context("Cloak")
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    if s.drawer.is_some(){s.toggle_sidebar(true,w,cx);}
                    else if s.on_welcome(){s.skip_welcome(w,cx);}
                    else if s.route.area==Area::Private {s.exit_funds_sheet(w,cx);}
                    else if s.reader.as_ref().is_some_and(|r|r.searching){s.close_find(w,cx);}
                }
            }))
            .on_action(cx.listener(|_, _: &Close, w, _| w.remove_window()))
            .on_action(cx.listener(|s, _: &QuickBar, w,cx|if s.bar_open(){w.remove_window();}else{s.desk.read(cx).launch(Intent::Bar);}))
            .on_action(cx.listener(|s, _: &PopOut,w,cx|s.pop_out(w,cx)))
            .on_action(cx.listener(|s, _: &ToggleComposer,w,cx|s.toggle_composer(w,cx)))
            .on_action(cx.listener(|s, _: &OpenFiles, _,cx|s.open_picker(cx)))
            .on_drop(cx.listener(|s,paths:&ExternalPaths,_,cx|s.desk.read(cx).launch(Intent::Files(paths.paths().to_vec()))))
            .on_action(cx.listener(|s, _: &NewChat, w,cx|s.start_chat(w,cx)))
            .on_action(cx.listener(|s, _: &NewWindow, _, cx|{
                let mut destination=s.route.clone();
                if destination.area==Area::Work && destination.key!="overview" || destination==crate::opening::route(){
                    destination.detail=None;
                }
                open(s.desk.clone(),destination,WindowRole::Main,cx).detach_and_log_err(cx);
            }))
            .on_action(cx.listener(|s, a:&OpenArea, w, cx| s.area(a.0,w,cx)))
            .on_action(cx.listener(|s, _: &OpenNotices,w,cx|s.go(Area::Settings.at("notifications"),w,cx)))
            .on_action(cx.listener(|s, _: &ReviewPermissions,w,cx|s.go(Area::Apps.at("permissions"),w,cx)))
            .on_action(cx.listener(|s, _: &ShowWelcome,w,cx|s.go(Area::Settings.at("welcome"),w,cx)))
            .on_action(cx.listener(|s, _: &OpenSettings, w, cx| s.area(Area::Settings, w, cx)))
            .on_action(cx.listener(|s, _: &ShowGuide, w, cx| s.go(Area::Help.home(), w, cx)))
            .on_action(cx.listener(|s, _: &SearchAll, w, cx| s.palette(w, cx)))
            .on_action(cx.listener(|s, _: &Wheel, w, cx| s.wheel(w, cx)))
            .on_action(cx.listener(|s, _: &Back, w, cx| s.history(false, w, cx)))
            .on_action(cx.listener(|s, _: &Forward, w, cx| s.history(true, w, cx)))
            .on_action(cx.listener(move |s, _: &ToggleSidebar, w, cx| s.toggle_sidebar(small, w, cx)))
            .on_action(cx.listener(|s, _: &Find, w, cx| s.find(w, cx)))
            .on_action(cx.listener(|s, _: &ZoomIn, w, cx| s.zoom(10, w, cx)))
            .on_action(cx.listener(|s, _: &ZoomOut, w, cx| s.zoom(-10, w, cx)))
            .on_action(cx.listener(|s, _: &ActualSize, w, cx| s.zoom(0, w, cx)))
            .when(show_rail, |h| h.child(self.rail(labels, size.height, cx)))
            .when(show_side, |h| h.child(self.sidebar(px(side_width), small, cx)))
            .when(self.drawer.is_none(), |h| h.child(v_flex().h_full().flex_1().min_w_0().overflow_hidden()
                .child(if self.bar_open(){self.bar_header(cx)}else{self.bar(small,main_width>=780.*zoom,cx)})
                .when_some(self.voice_bar(cx),|v,b|v.child(b))
                .when_some(warning,|v,(msg,action)|v.child(h_flex().flex_row_dir(cx).w_full().gap_2().px_2().py_1().bg(cx.theme().sidebar_accent)
                    .child(div().id("warning-body").flex_1().min_w_0().max_h(size.height*0.23).overflow_y_scroll()
                        .child(LiveRegion::new("settings.warning",msg).assertive().w_full().text_xs()))
                    .when_some(action,|row,label|row.child(button("settings-retry",label).tooltip(msg).on_click(cx.listener(|s,_,_,cx|{
                        s.desk.update(cx,|d,cx|{d.settings_file.retry(&d.host.root,&d.prefs);cx.notify();});
                    }))))))
                .when_some(self.message.clone(), |v, msg| v.child(h_flex().w_full().gap_2().px_3().py_1().bg(cx.theme().sidebar_accent)
                    .child(div().id("notice-body").flex_1().min_w_0().max_h(size.height*0.27).overflow_y_scroll()
                        .child(LiveRegion::new("workspace.notice", msg).w_full().text_sm().line_height(rems(1.21))))
                    .child(tool("dismiss", Glyph::X, "Dismiss").on_click(cx.listener(|s, _, _, cx| {s.message=None; cx.notify();})))))
                .child(div().flex_1().min_h_0().w_full().child(self.content(cx)))))
    }
}
