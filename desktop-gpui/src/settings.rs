use crate::{Area, Desk, Workspace, ui::*};
use gpui_kit::component::kbd::Kbd;
mod activity;
mod hosts;
mod host_data;
mod pages;
mod status;
mod feedback;
pub use activity::Activity;
pub use hosts::SavedHosts;

use cloak_core::{security_profile::SecurityProfile, storage};
use gpui_kit::component::switch::Switch;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Tint {
    #[default] Blue, Iris, Forest, Clay,
}

impl Tint {
    fn palette(self, dark:bool)->[Hsla;7] {
        let (day,night)=match self {
            Self::Blue=>([0x155fc4,0x1152aa,0x0c438c,0xe5ebf5,0x124d9b,0x155dbf,0x1968d3],
                [0x2269c9,0x215bab,0x204f96,0x263953,0xbcd7ff,0x86baff,0x8abfff]),
            Self::Iris=>([0x6745ba,0x583697,0x492982,0xeee8fb,0x5636a5,0x6641ba,0x7052ca],
                [0x7851c7,0x643cac,0x53368f,0x382e51,0xdacaff,0xcbb2ff,0xd3baff]),
            Self::Forest=>([0x096951,0x07583e,0x084933,0xdaefe9,0x095840,0x09664a,0x0d7e5e],
                [0x14755c,0x0c624e,0x0b513f,0x193d34,0xa6ecd2,0x73d6bb,0x80dfc1]),
            Self::Clay=>([0xac442d,0x973622,0x802e1c,0xf9e7df,0x913820,0xa04028,0xbc4c30],
                [0xb5482d,0x9d4029,0x86301e,0x4d3128,0xffcab6,0xfab49a,0xffbc9c]),
        };
        (if dark {night}else{day}).map(|color|Hsla::from(rgb(color)))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub tour:crate::welcome::Progress,
    pub quick:crate::quick::Options,
    pub start_paused:bool,
    #[serde(skip)] pub resume:crate::startup::Resume,
    pub cloud:crate::cloud::Options,
    #[serde(skip)] pub listings:std::collections::BTreeMap<crate::cloud::Route,std::sync::Arc<crate::remote_models::Listing>>,
    pub profile: SecurityProfile,
    pub offline: bool,
    pub save_chats: bool,
    pub default_model:String,
    pub model_retention:crate::inference::Retention,
    pub appearance: Appearance,
    pub light_tint: Tint,
    pub dark_tint: Tint,
    pub desktop_notices:bool,
    pub notify_access:bool,
    pub notify_chats: bool,
    pub notify_assets: bool,
    pub notify_voice: bool,
    pub quiet_nights: bool,
    pub zoom: u16,
    pub contrast: bool,
    pub show_labels: bool,
    pub show_details: bool,
    pub notify: bool,
    pub pause_apps: bool,
    pub enter_to_send: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tour:Default::default(),start_paused:false,resume:Default::default(),quick:Default::default(),cloud:Default::default(),listings:Default::default(),profile: SecurityProfile::LocalOnly, offline: false, save_chats: false, default_model:String::new(),model_retention:Default::default(),
            appearance: Appearance::System, light_tint:Tint::Blue, dark_tint:Tint::Blue,
            desktop_notices:false,notify_access:true,notify_chats:true,notify_assets:true,notify_voice:true,quiet_nights:false,zoom: 100, contrast: false, show_labels: true,
            show_details: false, notify: true, pause_apps: true, enter_to_send: false,
        }
    }
}

#[derive(Clone,Copy,PartialEq)]
pub enum Issue { Unreadable, Unsaved, Changed, Restored }

impl Issue {
    pub fn notice(self)->(&'static str,Option<&'static str>){
        match self {
            Self::Unreadable=>("Settings unreadable. Using temporary defaults.",Some("Recheck")),
            Self::Unsaved=>("Settings unsaved. Retry before quitting.",Some("Retry")),
            Self::Changed=>("Settings differ. Reopen to use the file on disk or restore the original and retry saving.",Some("Retry")),
            Self::Restored=>("Settings found. Reopen Cloak to use them. Session edits are unsaved.",None),
        }
    }
}

// The workspace owns the last saved revision. Clones used by dialogs and
// temporary connection pauses never carry the ability to advance it.
pub struct SettingsFile {
    revision:Option<String>,
    pub issue:Option<Issue>,
}

impl SettingsFile {
    const MAX_BYTES:u64=64*1024;
    fn read(root:&Path)->std::io::Result<Option<Vec<u8>>>{
        storage::read_bounded_regular_file_if_present(&root.join("settings.json"),Self::MAX_BYTES,"settings")
    }
    pub fn open(root:&Path)->(Settings,Self){
        let failed=|| (Settings::default(),Self{revision:None,issue:Some(Issue::Unreadable)});
        let Ok(bytes)=Self::read(root) else{return failed();};
        let Some(bytes)=bytes else {
            return (Settings{tour:crate::welcome::Progress::fresh(root),..Default::default()},Self{revision:None,issue:None});
        };
        let Ok(mut prefs)=serde_json::from_slice::<Settings>(&bytes) else{return failed();};
        prefs.zoom=prefs.zoom.clamp(80,200);
        let work=crate::Area::Work.tabs();
        prefs.quick.work_pins.retain(|pin|work.iter().skip(1).any(|tab|tab.key==pin));
        while prefs.quick.work_pins.len()>4{prefs.quick.work_pins.pop_last();}
        (prefs,Self{revision:Some(crate::project::hash(bytes)),issue:None})
    }

    pub fn save(&mut self,root:&Path,prefs:&Settings){
        if self.issue.is_none(){self.retry(root,prefs);}
    }
    pub fn retry(&mut self,root:&Path,prefs:&Settings){
        if matches!(self.issue,Some(Issue::Unreadable|Issue::Restored)){
            // Rechecking an unreadable original must never write defaults or
            // activate recovered network and app preferences in a live session.
            self.issue=Some(match Self::open(root).1.revision{
                Some(_)=>Issue::Restored,None=>Issue::Unreadable,
            });
            return;
        }
        self.issue=self.write(root,prefs).err();
    }
    fn write(&mut self,root:&Path,prefs:&Settings)->Result<(),Issue>{
        let bytes=Self::read(root).map_err(|_|Issue::Unsaved)?;
        if bytes.map(crate::project::hash)!=self.revision{return Err(Issue::Changed);}
        let mut saved;
        let value=if prefs.paused(){saved=prefs.clone();saved.saved_connections();&saved}else{prefs};
        let bytes=serde_json::to_vec_pretty(value).map_err(|_|Issue::Unsaved)?;
        if bytes.len() as u64>Self::MAX_BYTES{return Err(Issue::Unsaved);}
        storage::write_owner_only_atomically(&root.join("settings.json"),&bytes).map_err(|_|Issue::Unsaved)?;
        self.revision=Some(crate::project::hash(bytes));
        Ok(())
    }
}

impl Settings {
    pub fn effective(&self) -> SecurityProfile {
        if self.offline { SecurityProfile::LocalOnly } else { self.profile }
    }

    pub fn network(&self) -> &'static str {
        if self.offline { return if self.paused(){"Paused · offline"}else{"Strict offline"}; }
        match self.profile {
            SecurityProfile::LocalOnly => "Local only",
            SecurityProfile::AnonCloud => "Tor only",
            SecurityProfile::PrivateCloud => "Cloud allowed",
        }
    }

    pub fn apply_theme(&self, window: Option<&mut Window>, cx: &mut App) {
        match self.appearance {
            Appearance::System => Theme::sync_system_appearance(window, cx),
            Appearance::Light => Theme::change(ThemeMode::Light, window, cx),
            Appearance::Dark => Theme::change(ThemeMode::Dark, window, cx),
        }
        Theme::update(cx, |t| {
            let dark = t.is_dark();
            let tone = |light, night| Hsla::from(rgb(if dark {night} else {light}));
            t.font_size = px(16. * self.zoom as f32 / 100.);
            t.notification.width=px(284.);
            t.notification.max_items=3;
            t.radius = px(7.);
            t.radius_lg = px(13.);
            t.colors.foreground = tone(0x191b20, 0xf2f3f6);
            t.colors.background = tone(0xffffff, 0x202125);
            t.colors.sidebar = tone(0xf6f7f9, 0x191a1d);
            let tint=if dark {self.dark_tint}else{self.light_tint};
            let [primary,hover,pressed,selection,selected,link,ring]=tint.palette(dark);
            t.colors.sidebar_accent=selection;
            t.colors.sidebar_accent_foreground=selected;
            t.colors.sidebar_foreground = t.colors.foreground;
            t.colors.muted_foreground = if self.contrast { tone(0x36383e, 0xe4e6eb) } else { tone(0x606674, 0xb0b4be) };
            t.colors.border = if self.contrast { tone(0x828691, 0x979ca9) } else { tone(0xe3e5e9, 0x35373e) };
            t.colors.sidebar_border = t.colors.border;
            t.colors.primary=primary;
            t.colors.primary_foreground = white();
            t.colors.primary_hover=hover;
            t.colors.primary_active=pressed;
            t.colors.button_primary = t.colors.primary;
            t.colors.button_primary_foreground = white();
            t.colors.button_primary_hover = t.colors.primary_hover;
            t.colors.button_primary_active = t.colors.primary_active;
            t.colors.link=link;
            t.colors.ring=ring;
            t.colors.caret = t.colors.link;
            t.colors.accent = tone(0xeceef3, 0x31333a);
            t.colors.accent_foreground = t.colors.foreground;
        });
    }
}

impl crate::Desk {
    pub fn adjust(&mut self,cx:&mut Context<Self>,edit:impl FnOnce(&mut Settings))->Option<Settings>{
            let desk=self;
            let mut updated = desk.prefs.clone();
            edit(&mut updated);
            updated.changed_connections();
            let display=|s:&Settings|(s.appearance,s.zoom,s.contrast,s.light_tint,s.dark_tint);
            let theme_edit=display(&updated)!=display(&desk.prefs);
            desk.settings_file.save(&desk.host.root,&updated);
            if desk.prefs.model_retention!=updated.model_retention {desk.engine.set_retention(updated.model_retention);}
            if desk.prefs.quick!=updated.quick{desk.retry_quick();}
            if !crate::catalog::downloads(&updated)&&let Some(job)=&desk.catalog.active && job.network {job.stop();}
            if updated.effective()!=SecurityProfile::PrivateCloud {desk.web.offline();desk.swarm.stop();}
            if !crate::catalog::downloads(&updated)&&let Some(job)=&desk.packs.active && job.network{job.stop();}
            if updated.pause_apps && !desk.prefs.pause_apps{desk.broker.stop();}
            if updated.offline!=desk.prefs.offline || updated.pause_apps!=desk.prefs.pause_apps || updated.effective()!=desk.prefs.effective() || updated.default_model!=desk.prefs.default_model{
                desk.apps.apply_settings(&updated);
            }
            if updated.effective()!=desk.prefs.effective()||updated.cloud!=desk.prefs.cloud{
                for r in crate::cloud::routes(){if desk.prefs.transport(r)!=updated.transport(r){desk.stop_cloud(r,cx);desk.cloud.discovery.cancel(r);desk.cloud.proofs.clear(r);}
                    if desk.prefs.cloud.defaults.get(&r)!=updated.cloud.defaults.get(&r){desk.cloud.proofs.clear(r);}
                    if r==crate::cloud::Route::Pearl&&desk.prefs.cloud.pearl!=updated.cloud.pearl{updated.listings.remove(&r);}
                    if r==crate::cloud::Route::Venice&&desk.prefs.cloud.venice_all!=updated.cloud.venice_all{updated.listings.remove(&r);}}
            }
            if updated.effective()==SecurityProfile::LocalOnly {desk.cloud.tor.stop();}
            desk.prefs = updated;
            cx.notify();
            theme_edit.then(|| desk.prefs.clone())
    }
}

impl Workspace {
    pub fn change(&mut self, window: &mut Window, cx: &mut Context<Self>, edit: impl FnOnce(&mut Settings)) {
        let next=self.desk.update(cx,|desk,cx|desk.adjust(cx,edit));
        if let Some(prefs) = next { prefs.apply_theme(Some(window), cx); }
    }

    pub fn zoom(&mut self, by: i16, win: &mut Window, cx: &mut Context<Self>) {
        self.change(win, cx, |s| {
            s.zoom = if by == 0 {100} else {s.zoom.saturating_add_signed(by).clamp(80, 200)};
        });
    }

}

/// Window-local fields are deliberately separate from preferences shared across windows.
pub struct Preferences {
    pub(crate) search:Entity<InputState>,
    spotlight:Option<(&'static str,ScrollAnchor,Task<()>)>,
    shortcuts:Vec<Shortcut>,
    hosts:hosts::Hosts,
    evidence:status::Evidence,
    feedback:feedback::Feedback,
}

struct Shortcut{
    group:&'static str,
    name:&'static str,
    bindings:Vec<String>,
}

impl Shortcut{
    fn bindings(w:&Window)->Vec<Self>{
        use crate::*;
        let actions:[(&str,&str,&dyn Action);19]=[
            ("navigate","Search Cloak",&SearchAll),
            ("navigate","Find in this view",&Find),
            ("navigate","Open Settings",&OpenSettings),
            ("navigate","Open the guide",&ShowGuide),
            ("navigate","Open the apps wheel",&Wheel),
            ("navigate","Open the Quick Bar",&QuickBar),
            ("navigate","Pop out or return to Chat",&PopOut),
            ("navigate","Back",&Back),
            ("navigate","Forward",&Forward),
            ("navigate","Show or hide the sidebar",&ToggleSidebar),
            ("navigate","Show or hide the composer",&ToggleComposer),
            ("windows","Open files or folders",&OpenFiles),
            ("windows","New chat",&NewChat),
            ("windows","New window",&NewWindow),
            ("windows","Close window",&Close),
            ("windows","Larger text",&ZoomIn),
            ("windows","Smaller text",&ZoomOut),
            ("windows","Reset text size",&ActualSize),
            ("windows","Quit Cloak",&Quit),
        ];
        let areas=Area::MAIN.map(OpenArea);
        actions.into_iter().chain(areas.iter().map(|a|("areas",a.0.short(),a as &dyn Action))).filter_map(|(group,name,action)|{
            let bindings=w.bindings_for_action_in_context(action,KeyContext::default()).iter().map(|binding|{
                binding.keystrokes().iter().map(|key|Kbd::format(&Keystroke{
                    modifiers:*key.modifiers(),key:key.key().to_owned(),key_char:None,
                })).collect::<Vec<_>>().join(" ")
            }).collect::<Vec<_>>();
            (!bindings.is_empty()).then_some(Self{group,name,bindings})
        }).collect()
    }
}

impl Preferences{
    pub(crate) fn search_input(w:&mut Window,cx:&mut Context<Workspace>)->Entity<InputState>{
        let search=filter_field("Search settings",w,cx);
        cx.subscribe_in(&search,w,|s,field,event,w,cx|match event{
            InputEvent::Change=>{
                if s.route.area==Area::Settings && !field.read(cx).value().is_empty(){
                    s.preferences.stop();
                    s.scroll.set_offset(point(px(0.),px(0.)));
                }
                cx.notify();
            }
            InputEvent::PressEnter{..}=>{
                let query=field.read(cx).value();
                if !query.trim().is_empty() && let Some((page,key,_))=s.preferences.hits(&query).first().copied(){
                    s.open_setting(page,key,w,cx);
                }
            }
            _=>{}
        }).detach();
        search
    }
    pub fn new(desk:&Entity<Desk>,w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{search:Self::search_input(w,cx),spotlight:None,shortcuts:Shortcut::bindings(w),hosts:hosts::Hosts::new(desk,w,cx),evidence:status::Evidence::new(desk,w,cx),feedback:feedback::Feedback::new(w,cx)}
    }

    pub(crate) fn stop(&mut self){
        self.spotlight=None;
        self.hosts.stop();
        self.evidence.stop();
        self.feedback.leave();
    }
    fn leave(&mut self,w:&mut Window,cx:&mut Context<Workspace>){
        self.stop();
        if !self.search.read(cx).value().is_empty(){
            self.search.update(cx,|f,cx|f.set_value("",w,cx));
        }
    }

    fn hits(&self,query:&str)->Vec<(&'static str,&'static str,&'static str)>{
        let query=query.trim().to_lowercase();
        let tabs=Area::Settings.tabs();
        let mut hits=Vec::new();
        for &(page,key,name,aliases) in TOPICS {
            let title=tabs.iter().find(|t|t.key==page).map_or(page,|tab|tab.title);
            let mut text=format!("{title} {name} {aliases}").to_lowercase();
            if page=="shortcuts"{
                for row in self.shortcuts.iter().filter(|row|row.group==key){
                    text.push_str(&format!(" {} {}",row.name.to_lowercase(),row.bindings.join(" ").to_lowercase()));
                }
            }
            if query.split_whitespace().all(|word|text.contains(word)){
                let rank=if name.eq_ignore_ascii_case(&query){0}else if name.to_lowercase().contains(&query){1}else{2};
                hits.push((rank,(page,key,name)));
            }
        }
        hits.sort_by_key(|hit|hit.0);
        hits.into_iter().map(|hit|hit.1).collect()
    }
}

pub(crate) const TOPICS:&[(&str,&str,&str,&str)]=&[
    ("welcome","welcome","Take a guided tour","welcome tour setup first run local models privacy projects connect apps example"),
    ("general","network","Allowed connections","privacy internet network security profile zkapi local only tor anonymous private cloud strict offline downloads"),
    ("general","startup","Startup","login macos windows linux launch automatically start paused session resume restore"),
    ("general","chat","Chat defaults","privacy history save chats conversations draft send return enter keyboard model local preferred memory idle unload cache retention"),
    ("general","quick","Quick access","hotkey tray menu bar keyboard shortcut launcher quick bar apps wheel system shortcut global"),
    ("hosts","hosts","Remote models","remote hosts server device inference tunnel network loopback localhost address url tor model list import catalog directory https json"),
    ("interface","text","Text size","readability scale font zoom accessibility larger smaller reset"),
    ("interface","navigation","Sidebar navigation","sidebar labels action details page identifier id toolbar rail"),
    ("themes","appearance","Appearance","system light dark mode contrast accessibility appearance brightness"),
    ("themes","colors","Accent colors","light dark tint palette blue iris forest clay"),
    ("shortcuts","navigate","Navigation shortcuts","keyboard shortcuts actions search guide sidebar wheel find back forward"),
    ("shortcuts","areas","Switch workspace","keyboard shortcuts workspaces tabs destinations"),
    ("shortcuts","windows","Windows and text","keyboard shortcuts zoom quit new command control larger smaller"),
    ("notifications","activity","Activity updates","desktop system alerts notices banners notify preview notifications quiet hours nights mute"),
    ("notifications","categories","Categories","chats background replies model downloads offline packs voice transcripts permission requests"),
    ("notifications","recent","Recent notices","notices history clear"),
    ("status","posture","Current permissions","connections security network shield cloud policy tor privacy offline app api door"),
    ("status","traffic","Network activity","network traffic data usage requests speed data rates totals download sent received bandwidth tor direct sharing"),
    ("status","proofs","Proof files","receipt version verify checksum sha256 sha-256 compare fingerprint hash integrity trust bundle evidence security policy capture build export json"),
    ("status","formal","Design checks","formal verification catalog model trace evidence invariants specs design tla z3 lean proofs"),
    ("advanced","apps","Connected apps","pause access permissions api requests network agents incognito privacy"),
    ("advanced","budget","Spending limits","budget money caps per request daily monthly cost usage provider private billing cloud"),
    ("advanced","storage","Local data","backup restore import conversations upgrade chats legacy offline data"),
    ("developer","build","Installed version","about developer version build software updates installation operating system platform licenses notices"),
    ("developer","runtime","Local services","health storage files notes profile save states apps api runtime models backend memory local inference"),
    ("developer","report","Diagnostics","diagnostics support report snapshot software copy export local save preview"),
    ("feedback","feedback","Support report","feedback privacy bug scrub redact export private terms diagnostics support share issue idea question problem report email patchbay"),
];

impl Workspace{
    pub fn find_settings(&mut self,w:&mut Window,cx:&mut Context<Self>){
        self.scroll.set_offset(point(px(0.),px(0.)));
        self.preferences.search.update(cx,|input,cx|{input.focus(w,cx);input.select_all(w,cx);});
        cx.notify();
    }

    pub(crate) fn open_setting(&mut self,page:&'static str,key:&'static str,w:&mut Window,cx:&mut Context<Self>){
        self.go(crate::Route::setting(page,key),w,cx);
    }

    pub(crate) fn focus_setting(&mut self,w:&mut Window,cx:&mut Context<Self>){
        if self.route.area!=Area::Settings{return;}
        let topic=self.route.detail.as_deref().unwrap_or(&self.route.key);
        let Some(&(page,key,_,_))=TOPICS.iter().find(|e|e.0==self.route.key&&e.1==topic)else{return;};
        self.preferences.leave(w,cx);
        self.scroll.set_offset(point(px(0.),px(0.)));
        if TOPICS.iter().any(|entry|entry.0==page&&entry.1!=key){
            let anchor=ScrollAnchor::for_handle(self.scroll.clone());
            if TOPICS.iter().find(|entry|entry.0==page).is_some_and(|e|e.1!=key){
                let target=anchor.clone();
                // The result replaces a search list. Wait until its layout has a real origin.
                w.on_next_frame(move|w,cx|{target.scroll_to(w,cx);w.refresh();});
            }
            let clear=cx.spawn(async move|weak,cx|{
                smol::Timer::after(std::time::Duration::from_millis(2100)).await;
                let _=weak.update(cx,|s,cx|{s.preferences.spotlight=None;cx.notify();});
            });
            self.preferences.spotlight=Some((key,anchor,clear));
        }
        cx.notify();
    }

    pub fn settings(&self,cx:&mut Context<Self>)->AnyElement{
        if self.on_welcome(){return self.welcome_page(cx);}
        let prefs=&self.preferences;
        let query=prefs.search.read(cx).value();
        let searching=!query.trim().is_empty();
        let heading=if searching {"Settings".to_owned()}else{self.heading(cx)};
        let mut content=stack().child(h_flex().w_full().min_w_0().justify_between().gap_2()
            .when(self.narrow,|el|el.flex_col().items_start())
            .child(title(heading))
            .child(div().min_w_0().when_else(self.narrow,|v|v.w_full(),|v|v.w(rems(15.)))
                .on_key_down(cx.listener(|s,event:&KeyDownEvent,w,cx|if event.keystroke.key=="escape"{
                    s.preferences.leave(w,cx);w.focus(&s.focus,cx);cx.stop_propagation();cx.notify();
                }))
                .child(search("settings-search",&prefs.search,"Search settings"))));
        if searching{
            let hits=prefs.hits(&query);
            if hits.is_empty(){
                content=content.child(panel(cx).p_4().gap_2().child(section("No matching settings"))
                    .child(caption("Try a shorter term like history, zoom or privacy.",cx))
                    .child(h_flex().child(button("clear-settings","Clear search").on_click(cx.listener(|s,_,w,cx|{
                        s.preferences.leave(w,cx);s.find_settings(w,cx);
                    })))));
            }else{
                let tabs=Area::Settings.tabs();
                content=content.child(caption(format!("{} · Return opens the first",count(hits.len(),"result","results")),cx))
                    .child(panel(cx).children(hits.into_iter().enumerate().map(|(i,(page,key,name))|{
                        let tab=tabs.iter().find(|tab|tab.key==page).unwrap();
                        v_flex().when(i!=0,|el|el.child(divider(cx)))
                            .child(Button::new(("setting-hit",i)).ghost().w_full().h_auto().p_0()
                                .accessibility_label(format!("{} · {name}",tab.title))
                                .child(h_flex().flex_row_dir(cx).w_full().gap_3().px_4().py_3().min_w_0().whitespace_normal()
                                    .when(!self.narrow,|v|v.child(icon(tab.icon.clone()).text_color(cx.theme().link)))
                                    .child(v_flex().flex_1().min_w_0().gap_0p5().whitespace_normal()
                                        .child(section(name).w_full().whitespace_normal())
                                        .child(caption(tab.title,cx).w_full().whitespace_normal()))
                                    .when(!self.narrow,|v|v.child(icon(chevron(true,cx)))))
                                .on_click(cx.listener(move|s,_,w,cx|s.open_setting(page,key,w,cx))))
                    })));
            }
        }else{
            for &(page,key,label,_) in TOPICS.iter().filter(|(page,_,_,_)|self.route.key==*page){
                let selected=prefs.spotlight.as_ref().filter(|s|s.0==key);
                content=content.child(v_flex().id(format!("settings-group-{key}")).w_full().min_w_0().gap_3()
                    .anchor_scroll(selected.map(|s|s.1.clone()))
                    .when(key!=page,|v|v.child(
                        section(label).when(selected.is_some(),|v|v.text_color(cx.theme().link))))
                    .child(self.setting_group(key,cx)));
            }
        }
        page_scroll("settings.page",&self.scroll,self.narrow,cx).child(content).into_any_element()
    }
}

fn select_json(prompt:&'static str,cx:&mut App)->impl Future<Output=Result<Option<std::path::PathBuf>,&'static str>>+Send+'static{
    let picker=cx.prompt_for_paths(PathPromptOptions{directories:false,files:true,multiple:false,prompt:Some(prompt.into())});
    async move{
        match picker.await{
            Ok(Ok(paths))=>Ok(paths.and_then(|mut p|p.pop())),
            _=>Err("Couldn’t open the file picker. Try again."),
        }
    }
}
