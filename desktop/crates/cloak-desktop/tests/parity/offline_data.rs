use super::*;
use gpui_kit::http_client::{AsyncBody, FakeHttpClient, Response};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};
use std::time::{Duration, Instant};

fn open_data(cx: &mut TestAppContext, root: &Path) -> (VisualTestContext, Entity<WorkspaceWindow>) {
    let service = DesktopService::open_fixture_pilot(root).unwrap();
    let (mut ui, view) = open_test_workspace(cx, service.clone());
    ui.simulate_resize(size(px(1600.), px(5200.)));
    switch_to_unlocked_private_cloud(&service, &mut ui, &view);
    ui.update(|window, cx| {
        let url = "cloak://local/datasets";
        assert!(view.update(cx, |v, cx| v.apply_deep_link(url, window, cx)));
        window.render_frame(cx);
    });
    ui.run_until_parked();
    ui.update(|window, cx| window.render_frame(cx));
    (ui, view)
}

fn files(id: &str, level: u8) -> Vec<Value> {
    let catalog: Vec<Value> =
        serde_json::from_str(cloak_core::models::OFFLINE_DATASETS_JSON).unwrap();
    let dataset = catalog.iter().find(|d| d["id"] == id).unwrap();
    dataset["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["minLevel"].as_u64().unwrap() <= u64::from(level))
        .cloned()
        .collect()
}

fn install(root: &Path, id: &str, level: u8) -> PathBuf {
    let dir = root.join("offline-data").join(id);
    fs::create_dir_all(&dir).unwrap();
    for file in files(id, level) {
        let path = dir.join(file["installedName"].as_str().unwrap());
        let mut destination = fs::File::create(path).unwrap();
        destination.write_all(id.as_bytes()).unwrap();
        destination
            .set_len(file["bytes"].as_u64().unwrap())
            .unwrap();
    }
    dir
}

fn wait_for(ui: &mut VisualTestContext, ready: impl Fn(&Window) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        ui.run_until_parked();
        if ui.update(|window, cx| {
            window.render_frame(cx);
            ready(window)
        }) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "dataset operation did not finish"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn cancel_one_download(cx: &mut TestAppContext, restart: &mut TestAppContext) {
    // Dataset progress comes from the service's real Tokio worker.
    cx.executor().allow_parking();
    let root = TempDir::new().unwrap();
    let (mut ui, view) = open_data(cx, root.path());
    let docs = files("devdocs", 1);
    let courts = files("courtlistener", 1);
    let (release, blocked) = smol::channel::bounded(2);
    let (started, requests) = smol::channel::unbounded();
    let responses = FakeHttpClient::create(move |request| {
        let url = request.uri().to_string();
        let (pack, index, bytes) = [("devdocs", &docs), ("courtlistener", &courts)]
            .into_iter()
            .find_map(|(id, files)| {
                let i = files.iter().position(|f| f["url"] == url)?;
                Some((id, i, files[i]["bytes"].as_u64().unwrap() as usize))
            })
            .expect("only catalog URLs");
        let blocked = blocked.clone();
        let started = started.clone();
        async move {
            // Both jobs must have written a complete first file before either can finish.
            if index == 1 {
                started.send(pack).await.unwrap();
                blocked.recv().await.unwrap();
            }
            Ok(Response::new(AsyncBody::from(vec![index as u8 + 1; bytes])))
        }
    });
    ui.update(|window, cx| {
        cx.set_http_client(responses);
        window.click("pack-install-devdocs", cx);
        window.click("pack-install-courtlistener", cx);
    });
    wait_for(&mut ui, |_| requests.len() == 2);
    assert_eq!(
        BTreeSet::from([requests.try_recv().unwrap(), requests.try_recv().unwrap()]),
        BTreeSet::from(["devdocs", "courtlistener"])
    );
    let base = root.path().join("offline-data");
    let cancelled = base.join("devdocs");
    ui.update(|window, cx| {
        for file in files("devdocs", 1) {
            assert!(
                !cancelled
                    .join(file["installedName"].as_str().unwrap())
                    .exists()
            );
        }
        window.click("local-pack-rescan-disk", cx);
        assert!(window.try_find("pack-open-devdocs").is_none());
        window.click("pack-cancel-devdocs", cx);
        assert!(window.try_find("pack-cancel-courtlistener").is_some());
    });
    release.try_send(()).unwrap();
    release.try_send(()).unwrap();
    wait_for(&mut ui, |window| {
        window.try_find("pack-install-devdocs").is_some()
            && window.try_find("pack-open-courtlistener").is_some()
            && (!cancelled.exists() || fs::read_dir(&cancelled).unwrap().next().is_none())
    });
    for (i, file) in files("courtlistener", 1).iter().enumerate() {
        let path = base
            .join("courtlistener")
            .join(file["installedName"].as_str().unwrap());
        let bytes = file["bytes"].as_u64().unwrap() as usize;
        assert_eq!(fs::read(path).unwrap(), vec![i as u8 + 1; bytes]);
    }
    ui.update(|window, _| window.remove_window());
    ui.run_until_parked();
    drop((ui, view));
    let (mut reopened, _) = open_data(restart, root.path());
    reopened.update(|window, _| {
        assert!(window.try_find("pack-open-devdocs").is_none());
        assert!(window.try_find("pack-open-courtlistener").is_some());
        assert!(window.try_find("pack-install-courtlistener").is_none());
    });
    emit_pass(
        "tauri.command.offline_data::cancel_offline_data",
        "parity_ui_contracts::offline_data::cancel_one_download",
    );
}

#[gpui_kit::test]
fn open_current_folder(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let missing = install(root.path(), "devdocs", 1);
    let selected = install(root.path(), "courtlistener", 1);
    let (mut ui, _) = open_data(cx, root.path());
    fs::rename(&missing, root.path().join("moved")).unwrap();
    ui.update(|window, cx| {
        window.click("pack-open-devdocs", cx);
        assert_eq!(
            window.find("pack-install-devdocs").description(),
            Some("DevDocs files are missing. Rescan the disk.")
        );
    });
    assert!(ui.opened_path().is_none());
    assert!(!missing.exists());
    ui.update(|window, cx| window.click("pack-open-courtlistener", cx));
    let opened = ui.opened_path().expect("system folder request");
    assert_eq!(opened, selected);
    for file in files("courtlistener", 1) {
        let path = opened.join(file["installedName"].as_str().unwrap());
        assert!(fs::read(path).unwrap().starts_with(b"courtlistener"));
    }
    emit_pass(
        "tauri.command.offline_data::open_offline_data_folder",
        "parity_ui_contracts::offline_data::open_current_folder",
    );
}

#[gpui_kit::test]
fn remove_and_reopen(cx: &mut TestAppContext, restart: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let selected = install(root.path(), "courtlistener", 1);
    let other = install(root.path(), "devdocs", 2);
    let partial = root.path().join("offline-data/kiwix");
    fs::create_dir(&partial).unwrap();
    let name = files("kiwix", 1)[0]["installedName"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(partial.join(format!("{name}.part")), b"incomplete").unwrap();
    fs::write(partial.join(&name), b"short").unwrap();
    let (mut ui, view) = open_data(cx, root.path());
    ui.update(|window, cx| {
        window.click("pack-tier-devdocs-2", cx);
        assert_eq!(window.find("pack-tier-devdocs-2").selected(), Some(true));
        assert!(window.try_find("pack-open-kiwix").is_none());
        window.click("pack-remove-courtlistener", cx);
        assert!(window.try_find("pack-open-courtlistener").is_none());
        assert!(window.try_find("pack-install-courtlistener").is_some());
        window.remove_window();
    });
    ui.run_until_parked();
    drop((ui, view));
    let (mut reopened, _) = open_data(restart, root.path());
    reopened.update(|window, _| {
        assert!(window.try_find("pack-open-courtlistener").is_none());
        assert!(window.try_find("pack-remove-courtlistener").is_none());
        assert!(window.try_find("pack-install-courtlistener").is_some());
        assert!(window.try_find("pack-open-devdocs").is_some());
        assert!(window.try_find("pack-install-devdocs").is_none());
        assert_eq!(window.find("pack-tier-devdocs-2").selected(), Some(true));
        assert!(window.try_find("pack-open-kiwix").is_none());
    });
    assert!(!selected.exists());
    assert_eq!(fs::read(partial.join(&name)).unwrap(), b"short");
    assert_eq!(
        fs::read(partial.join(format!("{name}.part"))).unwrap(),
        b"incomplete"
    );
    for file in files("devdocs", 2) {
        let path = other.join(file["installedName"].as_str().unwrap());
        assert_eq!(
            fs::metadata(path).unwrap().len(),
            file["bytes"].as_u64().unwrap()
        );
    }
    emit_pass(
        "tauri.command.offline_data::remove_offline_data",
        "parity_ui_contracts::offline_data::remove_and_reopen",
    );
}
