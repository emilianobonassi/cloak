use crate::{guide::Guide, navigation::Route, settings::Settings};
use anyhow::{Context as _, Result};
use cloak_core::storage;
use directories::ProjectDirs;
use notify::{Watcher, RecursiveMode};
use std::{fs::{self, File, TryLockError}, path::PathBuf};
use smol::channel::{Receiver, Sender, unbounded};

pub const APP_NAME: &str = "Cloak Dev T";

pub struct Host {
    pub root: PathBuf,
    pub paused:bool,
    _instance: File,
    _watch: notify::RecommendedWatcher,
    pub events: Receiver<crate::Intent>,
    pub activate: Sender<crate::Intent>,
}

impl Host {
    pub fn default_folder()->Option<PathBuf>{
        ProjectDirs::from("sh","Regents",APP_NAME).map(|d|d.data_local_dir().to_owned())
    }

    pub fn claim(root:Option<PathBuf>,start:&crate::opening::Launch) -> Result<Option<Self>> {
        let root = root
            .or_else(Self::default_folder)
            .context("No application folder available")?;
        Self::at(root.join("workspace-v1"),Some(start))
    }

    pub fn at(root:PathBuf,launch:Option<&crate::opening::Launch>)->Result<Option<Self>>{
        let paused=launch.is_some_and(|start|start.paused);
        storage::reject_symlink_path(&root)?;
        storage::make_owner_only_dir(&root)?;
        let lock = File::options().read(true).write(true).create(true).truncate(false).open(root.join("desktop.lock"))?;
        let mailbox = root.join("open");
        storage::make_owner_only_dir(&mailbox)?;
        match lock.try_lock() {
            Err(TryLockError::WouldBlock) => {
                let path = mailbox.join(format!("{}.json", uuid::Uuid::new_v4()));
                let bytes = serde_json::to_vec(&launch)?;
                anyhow::ensure!(bytes.len()<=1<<20,"Open fewer files at once.");
                storage::write_owner_only_atomically(&path, &bytes)?;
                return Ok(None);
            }
            Err(TryLockError::Error(e)) => return Err(e.into()),
            Ok(()) => {}
        }
        let (activate, events) = unbounded();
        let tx = activate.clone();
        let pending = mailbox.clone();
        let drain = move || {
            for f in fs::read_dir(&pending).into_iter().flatten().flatten() {
                let path = f.path();
                if path.extension().is_none_or(|ext| ext != "json") { continue; }
                if let Ok(Some(bytes)) = storage::read_bounded_regular_file_if_present(&path, 1<<20, "activation")
                    && fs::remove_file(&path).is_ok()
                {
                    if let Ok(start)=serde_json::from_slice::<crate::opening::Launch>(&bytes){
                        if start.paused{let _=tx.try_send(crate::Intent::Pause);}
                        let _=tx.try_send(start.intent());
                    }else if let Ok(route)=serde_json::from_slice::<Option<Route>>(&bytes){
                        let _=tx.try_send(crate::Intent::visit(route));
                    }
                }
            }
        };
        let mut watch = notify::recommended_watcher({
            let drain = drain.clone();
            move |event: notify::Result<notify::Event>| {
                if let Ok(ev) = event && (ev.kind.is_create() || ev.kind.is_modify()) { drain(); }
            }
        })?;
        watch.watch(&mailbox, RecursiveMode::NonRecursive)?;
        drain();
        Ok(Some(Self { root, paused, _instance: lock, _watch: watch, events, activate }))
    }
}

pub struct Desk {
    pub traffic:crate::traffic::Activity,
    pub activity:crate::settings::Activity,
    pub login:crate::startup::Login,
    pub saved_hosts:crate::settings::SavedHosts,
    pub quick:crate::quick::Quick,
    pub funds:crate::funds::Records,
    pub regents:crate::regents::Shelf,
    pub workbench:crate::workbench::Workbench,
    pub home:crate::agent_home::Home,
    pub apps:crate::apps::Apps,
    pub cloud:crate::cloud::Cloud,
    pub copies:crate::backup::Copies,
    pub packs:crate::packs::Packs,
    pub broker:crate::broker::Broker,
    pub swarm:crate::swarm::Swarm,
    pub audio:crate::voice::Audio,
    pub web:crate::websites::Import,
    pub studio:crate::notebook::Studio,
    pub files:crate::files::Files,
    pub check:Option<crate::checks::Active>,
    pub profile:crate::profile::Profile,
    pub archive: crate::library::Archive,
    pub chats: crate::chat::Journal,
    pub engine: crate::inference::Engine,
    pub catalog:crate::catalog::Catalog,
    pub models: crate::inference::Models,
    pub host: Host,
    pub guide: Guide,
    pub prefs: Settings,
    pub warning: Option<String>,
}

impl Desk {
    pub fn title(&self,area:crate::Area)->String{
        let prefix=if self.copies.parent.is_some(){"Restored · "}else{""};
        format!("{prefix}{} — {APP_NAME}",area.label())
    }

    pub fn open(host: Host, cx:&mut crate::gpui::Context<Self>) -> Self {
        let (mut prefs, warning) = match Settings::load(&host.root) {
            Ok(settings) => (settings, None),
            Err(_) => (Settings::default(), Some("Settings couldn’t be read. This session uses local defaults. Your saved settings are unchanged.".into())),
        };
        if prefs.start_paused || host.paused{prefs.pause();}
        let archive=crate::library::Archive::open(host.root.clone());
        Self::finish_sessions_on_quit(cx);
        Self::load_profile(&archive,cx);
        Self::load_files(&archive,cx);
        Self::load_studio(&archive,cx);
        Self::load_work(&archive,cx);
        cx.observe_self(|d,cx|{d.observe_activity(cx);if d.apps.running()||d.home.policy.is_some(){d.observe_policy(cx);}}).detach();
        let mut desk=Self { traffic:crate::traffic::Activity::listen(cx),activity:Default::default(),login:Default::default(),saved_hosts:crate::settings::SavedHosts::open(&archive,cx), quick:Default::default(),funds:crate::funds::Records::open(&archive,cx), regents:crate::regents::Shelf::open(&host.root,&archive,cx), workbench:Default::default(),home:Default::default(),apps:crate::apps::Apps::open(&host.root,cx),cloud:crate::cloud::Cloud::open(&host.root),copies:crate::backup::Copies::new(&host.root),packs:crate::packs::Packs::new(&host.root),broker:crate::broker::Broker::new(&host.root,cx),swarm:Default::default(),audio:Default::default(),web:Default::default(),studio:crate::notebook::Studio::loading(),files:crate::files::Files::loading(),check:None,profile:crate::profile::Profile::loading(),archive, chats:Default::default(), engine:crate::inference::Engine::new(prefs.model_retention,cx),
            catalog:Default::default(),models:crate::inference::Models::scan(&host.root), host, prefs, guide: Guide::bundled(), warning };
        desk.open_history(cx);
        desk.load_pins(cx);
        if desk.host.root.join("agent-home/packs.json").exists(){desk.reload_home(cx);}
        desk
    }
}
