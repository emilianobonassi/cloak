#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod agent;
mod traffic;
mod quick;
mod wheel;
mod welcome;
mod startup;
use quick::{WindowRole,Intent};
mod mentions;
mod agent_home;
mod handoffs;
mod apps;
mod wiring;
mod work;
mod legacy;
mod providers;
mod regents;
mod funds;
mod yukon;
mod standings;
mod trials;
mod checkout;
mod citations;
mod bio;
mod bio_view;
mod room;
mod workbench;
mod poidh;
mod poidh_view;
mod photo_files;
mod proposal;
mod staging;
mod taskmarket;
mod task_view;
mod leases;
mod apps_view;
mod gateway;
mod permissions;
mod cloud;
mod tor;
mod remote_models;
mod proofs;
mod cloud_chat;
mod cloud_view;
mod billing;
mod backup;
mod backup_view;
mod packs;
mod pack_view;
mod broker;
mod broker_view;
mod audio;
mod voice;
mod media;
mod swarm;
mod swarm_view;
mod media_view;
mod voice_view;
mod catalog;
mod model_view;
mod server_view;
mod checks;
mod check_view;
mod guest;
mod chat;
mod context;
mod destination;
mod project_view;
mod project_watch;
mod project;
mod profile;
mod profile_view;
mod profile_import;
#[path="../../desktop-agent/src/protocol.rs"]
mod protocol;
mod chat_view;
mod library;
mod guide;
mod files;
mod file_view;
mod memory_view;
mod notebook;
mod inbox;
mod websites;
mod local_text;
mod recipes;
mod recipe_view;
mod web_view;
mod notebook_view;
mod inference;
mod host;
mod opening;
mod navigation;
mod settings;
mod shell;
mod ui;

use host::{APP_NAME, Desk, Host};
use navigation::{Area, Route};
use shell::Workspace;
use ui::*;

gpui_kit::actions!(cloak, [
    Quit, Close, OpenFiles, NewChat, NewWindow, OpenChat, OpenLocal, OpenCloud, OpenApps, OpenPrivate,
    OpenWork, OpenRegents, OpenSettings, ShowGuide, ShowWelcome, SearchAll, Back, Forward,
    ToggleSidebar, ToggleComposer, QuickBar, PopOut, Wheel, Find, ZoomIn, ZoomOut, ActualSize,
    OpenNotices, ReviewPermissions,
]);

fn bin(name:&str)->std::io::Result<std::path::PathBuf>{
    Ok(std::env::current_exe()?.with_file_name(name))
}

/// The same runtime layout lives in Mac bundle Resources or beside a portable executable.
fn resources()->std::io::Result<std::path::PathBuf>{
    let mut dir=std::env::current_exe()?;
    dir.pop();
    if cfg!(target_os="macos")&&dir.ends_with("Contents/MacOS"){dir.set_file_name("Resources");}
    Ok(dir)
}

fn main() -> anyhow::Result<()> {
    let (mut start, root) = opening::Launch::arguments()?;
    let Some(host) = Host::claim(root,&start)? else { return Ok(()); };
    let app = gpui_kit::application().with_quit_mode(gpui_kit::QuitMode::Explicit).with_assets(assets::AllAssets);
    let tx = host.activate.clone();
    app.on_open_urls(move |urls| {
        let mut open=opening::Launch::default();
        for url in urls{open.add(&url);}
        if !open.empty(){let _=tx.try_send(open.intent());}
    });
    let tx=host.activate.clone();
    app.on_reopen(move |_| {let _=tx.try_send(Intent::Visit(None));});
    app.run(move |cx| {
        cx.set_app_identity("sh.regents.cloak.dev.t",APP_NAME);
        gpui_kit::init(cx);
        let desk = cx.new(|cx| Desk::open(host,cx));
        desk.read(cx).prefs.clone().apply_theme(None, cx);
        install_menus(cx);
        install_shortcuts(&desk,cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        let primary=desk.clone();
        cx.on_window_closed(move |cx, _| {
            if cx.windows().is_empty(){
                primary.update(cx,|d,cx|{
                    if matches!(&d.audio,voice::Audio::Working(job) if job.live){d.audio=voice::Audio::Idle;cx.notify();}
                });
                if !primary.read(cx).keep_open(){cx.quit();}
            }
        }).detach();
        if start.empty(){start.route=welcome::startup(desk.read(cx));}
        let pending=quick::present(desk.clone(),start.intent(),cx);
        cx.spawn(async move |cx| {
            if let Err(error)=pending.await {
                eprintln!("Cloak couldn’t open a desktop window. {error}");
                cx.update(|cx| cx.quit());
                return;
            }
            cx.update(|cx| quick::listen(&desk,cx));
        }).detach();
    });
    Ok(())
}

fn open(desk: Entity<Desk>, route: Route, surface: WindowRole, cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<Workspace>)>> {
    let frame=match surface{
        WindowRole::Main=>size(px(1080.),px(680.)),
        WindowRole::PopOut=>size(px(640.),px(620.)),
        WindowRole::Bar=>size(px(672.),px(400.)),
    };
    let title=if surface==WindowRole::Bar{format!("Quick Bar — {APP_NAME}")}else{desk.read(cx).title(route.area)};
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, frame, cx))),
        kind:if surface==WindowRole::Bar{WindowKind::Floating}else{WindowKind::Normal},
        window_min_size: Some(size(px(320.), px(if surface==WindowRole::Bar{360.}else{460.}))),
        titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
        app_id: Some("sh.regents.cloak.dev.t".into()),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| Workspace::new(desk, route, surface, window, cx))
    })
}

fn install_menus(cx: &mut App) {
    use gpui_kit::component::input as edit;
    use MenuItem as Item;
    let bindings: Vec<(&str, Box<dyn Action>)> = vec![
        ("secondary-q", Box::new(Quit)), ("secondary-w", Box::new(Close)),
        ("secondary-o", Box::new(OpenFiles)), ("secondary-n", Box::new(NewChat)), ("secondary-shift-n", Box::new(NewWindow)), ("secondary-,", Box::new(OpenSettings)),
        ("secondary-shift-k",Box::new(QuickBar)), ("secondary-alt-p",Box::new(PopOut)),
        ("secondary-k", Box::new(SearchAll)), ("secondary-f", Box::new(Find)),
        ("secondary-[", Box::new(Back)), ("secondary-]", Box::new(Forward)),
        ("secondary-b", Box::new(ToggleSidebar)), ("secondary-shift-b", Box::new(ToggleComposer)), ("secondary-shift-space", Box::new(Wheel)), ("alt-shift-space", Box::new(Wheel)),
        ("secondary-=", Box::new(ZoomIn)), ("secondary--", Box::new(ZoomOut)),
        ("secondary-0", Box::new(ActualSize)), ("f1", Box::new(ShowGuide)),
        ("secondary-alt-1", Box::new(OpenChat)), ("secondary-alt-2", Box::new(OpenLocal)),
        ("secondary-alt-3", Box::new(OpenCloud)), ("secondary-alt-4", Box::new(OpenApps)),
        ("secondary-alt-5", Box::new(OpenPrivate)), ("secondary-alt-6", Box::new(OpenWork)),
        ("secondary-alt-7", Box::new(OpenRegents)),
    ];
    let keys = bindings.into_iter().map(|(key, action)| {
        KeyBinding::load(key, action, None, false, None, cx).expect("valid default shortcut")
    }).collect::<Vec<_>>();
    cx.bind_keys(keys);
    cx.set_menus([
        Menu::new("Cloak").items([
            Item::action("Settings…", OpenSettings), Item::separator(), Item::action("Quit Cloak", Quit),
        ]),
        Menu::new("File").items([Item::action("New Chat", NewChat), Item::action("New Window", NewWindow), Item::action("Open…", OpenFiles), Item::action("Close Window", Close)]),
        Menu::new("Edit").items([
            Item::os_action("Undo", edit::Undo, OsAction::Undo),
            Item::os_action("Redo", edit::Redo, OsAction::Redo),
            Item::separator(),
            Item::os_action("Cut", edit::Cut, OsAction::Cut),
            Item::os_action("Copy", edit::Copy, OsAction::Copy),
            Item::os_action("Paste", edit::Paste, OsAction::Paste),
            Item::os_action("Select All", edit::SelectAll, OsAction::SelectAll),
            Item::separator(), Item::action("Find…", Find),
        ]),
        Menu::new("View").items([
            Item::action("Toggle Sidebar", ToggleSidebar), Item::action("Search Cloak…", SearchAll),
            Item::action("Quick Bar",QuickBar), Item::action("Pop Out or Return to Chat",PopOut),
            Item::action("Apps Wheel", Wheel), Item::separator(),
            Item::action("Zoom In", ZoomIn), Item::action("Zoom Out", ZoomOut), Item::action("Actual Size", ActualSize),
        ]),
        Menu::new("Go").items([
            Item::action("Back", Back), Item::action("Forward", Forward), Item::separator(),
            Item::action("Chat", OpenChat), Item::action("Local", OpenLocal), Item::action("Cloud", OpenCloud),
            Item::action("Connected Apps", OpenApps), Item::action("Private Funds", OpenPrivate),
            Item::action("Work", OpenWork), Item::action("Regents", OpenRegents),
            Item::separator(), Item::action("Notifications", OpenNotices), Item::action("Review App Permissions", ReviewPermissions),
        ]),
        Menu::new("Help").items([Item::action("Cloak Guide", ShowGuide), Item::action("Take a Guided Tour", ShowWelcome)]),
    ]);
}
// Window handlers normally handle these. The menu bar and Dock also stay
// usable after the last window closes while the tray is enabled.
fn install_shortcuts(desk:&Entity<Desk>,cx:&mut App){
    let primary=desk.clone();
    cx.on_action(move|_:&NewChat,cx|{
        primary.update(cx,|d,cx|{
            let id=d.new_chat(cx);
            d.launch(Intent::Visit(Some(Area::Chat.at(id))));
        });
    });
    fn fallback<A:Action>(cx:&mut App,desk:&Entity<Desk>,_:A,intent:fn()->Intent){
        let primary=desk.clone();
        cx.on_action(move|_:&A,cx|primary.read(cx).launch(intent()));
    }
    fallback(cx,desk,QuickBar,||Intent::Bar);
    fallback(cx,desk,Wheel,||Intent::Wheel);
    fallback(cx,desk,OpenSettings,||Intent::visit(Some(Area::Settings.home())));
    fallback(cx,desk,OpenNotices,||Intent::visit(Some(Area::Settings.at("notifications"))));
    fallback(cx,desk,ReviewPermissions,||Intent::visit(Some(Area::Apps.at("permissions"))));
    fallback(cx,desk,ShowGuide,||Intent::visit(Some(Area::Help.home())));
    fallback(cx,desk,ShowWelcome,||Intent::visit(Some(Area::Settings.at("welcome"))));
    fallback(cx,desk,OpenChat,||Intent::Visit(Some(Area::Chat.home())));
    fallback(cx,desk,OpenLocal,||Intent::Visit(Some(Area::Local.home())));
    fallback(cx,desk,OpenCloud,||Intent::Visit(Some(Area::Cloud.home())));
    fallback(cx,desk,OpenApps,||Intent::Visit(Some(Area::Apps.home())));
    fallback(cx,desk,OpenWork,||Intent::Visit(Some(Area::Work.home())));
    fallback(cx,desk,OpenRegents,||Intent::Visit(Some(Area::Regents.home())));
    fallback(cx,desk,OpenPrivate,||Intent::Visit(Some(Area::Private.home())));
    fallback(cx,desk,NewWindow,||Intent::Visit(None));
    fallback(cx,desk,OpenFiles,||Intent::Visit(Some(crate::opening::route())));
    #[cfg(target_os="macos")]
    cx.set_dock_menu(vec![
        MenuItem::action("New Chat",NewChat),MenuItem::action("Quick Bar",QuickBar),
        MenuItem::action("Apps Wheel",Wheel),MenuItem::separator(),
        MenuItem::action("Notifications",OpenNotices),MenuItem::action("Review App Permissions",ReviewPermissions),
        MenuItem::separator(),MenuItem::action("Settings…",OpenSettings),
    ]);
}
