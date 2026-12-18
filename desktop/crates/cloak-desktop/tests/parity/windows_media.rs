#![cfg(all(windows, any(debug_assertions, feature = "fixture-pilot")))]

use super::*;
use cloak_core::rag::media::{digest, file_digest};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, size};

const SAMPLES: [&str; 3] = ["asset-a.png", "asset-b.png", "asset-c.wav"];

fn open_media(cx: &mut TestAppContext, root: &Path) -> (VisualTestContext, DesktopService, String) {
    let service = DesktopService::open_fixture_pilot(root).unwrap();
    let (mut ui, view) = open_test_workspace(cx, service.clone());
    ui.simulate_resize(size(px(1600.), px(1800.)));
    unlock_if_locked(&service, &mut ui, &view);
    let samples = root.join("samples");
    fs::create_dir_all(&samples).unwrap();
    let fixtures = repo_root().join("windows/scripts/fixtures/workspace-media");
    for name in SAMPLES {
        fs::copy(fixtures.join(name), samples.join(name)).unwrap();
    }
    fs::write(samples.join("broken.png"), b"not a screenshot").unwrap();
    let snapshot = service
        .workspace_grant_folder_path(samples.to_str().unwrap())
        .unwrap();
    let id = snapshot
        .grants
        .iter()
        .find(|g| g.name == "samples")
        .unwrap()
        .id
        .clone();
    ui.update(|window, cx| {
        assert!(view.update(cx, |v, cx| v.apply_deep_link(
            "cloak://local/library",
            window,
            cx
        )));
        window.render_frame(cx);
        window.click("library-media", cx);
    });
    settle(&mut ui);
    ui.update(|window, _| {
        assert!(window.find("media-choose-pack").visible());
        assert_eq!(window.find_all_by_label("Open").len(), 3);
        assert_eq!(
            window.find(format!("media-search-{id}")).disabled(),
            Some(true)
        );
        assert!(
            window
                .try_find(format!("media-open-live-med-{id}-3"))
                .is_none()
        );
    });
    (ui, service, id)
}

fn settle(ui: &mut VisualTestContext) {
    ui.run_until_parked();
    ui.update(|window, cx| window.render_frame(cx));
}

fn choose(ui: &mut VisualTestContext, pack: Option<&Path>) {
    ui.update(|window, cx| window.click("media-choose-pack", cx));
    assert!(ui.did_prompt_for_paths());
    ui.simulate_path_prompt_response(|options| {
        assert!(options.directories && !options.files && !options.multiple);
        pack.map(|path| vec![path.to_owned()])
    });
    settle(ui);
}

#[gpui_kit::test]
fn cancel_and_reject_incomplete_pack(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let (mut ui, service, _) = open_media(cx, root.path());
    let installed = service.data_dir().join("qvac-media-v1");
    choose(&mut ui, None);
    assert!(!installed.exists());
    let incomplete = TempDir::new().unwrap();
    fs::write(incomplete.path().join("files.sha256"), b"untrusted").unwrap();
    choose(&mut ui, Some(incomplete.path()));
    assert!(!installed.exists());
    let manifest = repo_root().join("media-worker/pack-windows.files.sha256");
    let pinned = fs::read_to_string(manifest).unwrap().replace("\r\n", "\n");
    fs::write(incomplete.path().join("files.sha256"), pinned).unwrap();
    choose(&mut ui, Some(incomplete.path()));
    assert!(!installed.exists());
    ui.update(|window, _| assert_ne!(window.find("media-choose-pack").disabled(), Some(true)));
}

#[gpui_kit::test]
fn open_verified_sources(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let (mut ui, service, id) = open_media(cx, root.path());
    let samples = root.path().join("samples");
    let png = samples.join(SAMPLES[0]);
    let bytes = fs::read(&png).unwrap();
    fs::copy(samples.join(SAMPLES[1]), &png).unwrap();
    ui.update(|window, cx| window.click(format!("media-open-live-med-{id}-0"), cx));
    settle(&mut ui);
    assert!(ui.opened_path().is_none());
    fs::write(&png, bytes).unwrap();
    ui.update(|window, cx| window.click("media-freshness-rescan-btn", cx));
    settle(&mut ui);
    for index in [0, 2] {
        ui.update(|window, cx| window.click(format!("media-open-live-med-{id}-{index}"), cx));
        settle(&mut ui);
        let opened = ui.opened_path().expect("Windows viewer request");
        let source = samples.join(SAMPLES[index]);
        assert_eq!(opened.extension(), source.extension());
        assert_eq!(fs::read(opened).unwrap(), fs::read(source).unwrap());
    }
    let preview = ui.opened_path().unwrap();
    service.workspace_revoke_grant(&id);
    settle(&mut ui);
    ui.update(|window, _| {
        assert!(
            window
                .try_find(format!("media-open-live-med-{id}-0"))
                .is_none()
        );
        assert!(window.try_find(format!("media-search-{id}")).is_none());
    });
    assert!(!preview.exists());
    emit_pass(
        "tauri.command.workspace_media::open_windows_media",
        "parity_ui_contracts::windows_media::open_verified_sources",
    );
}

#[gpui_kit::test]
#[ignore = "Requires the staged Windows QVAC pack in CLOAK_WINDOWS_MEDIA_PACK"]
fn choose_verified_pack(cx: &mut TestAppContext) {
    let pack = PathBuf::from(std::env::var_os("CLOAK_WINDOWS_MEDIA_PACK").unwrap());
    let root = TempDir::new().unwrap();
    let (mut ui, service, id) = open_media(cx, root.path());
    choose(&mut ui, Some(&pack));
    let installed = service.data_dir().join("qvac-media-v1");
    let manifest = fs::read(installed.join("files.sha256")).unwrap();
    let pin = fs::read_to_string(repo_root().join("media-worker/pack-windows.sha256")).unwrap();
    assert_eq!(digest(&manifest), pin.trim());
    for line in std::str::from_utf8(&manifest).unwrap().lines() {
        let (hash, name) = line.split_once("  ").unwrap();
        assert_eq!(file_digest(&installed.join(name)).unwrap(), hash);
    }
    ui.update(|window, _| {
        assert_ne!(window.find("media-choose-pack").disabled(), Some(true));
        assert_eq!(
            window.find(format!("media-search-{id}")).disabled(),
            Some(true)
        );
    });

    emit_pass(
        "tauri.command.workspace_media::choose_windows_media_pack",
        "parity_ui_contracts::windows_media::choose_verified_pack",
    );
}

#[gpui_kit::test]
#[ignore = "Requires the staged Windows QVAC pack in CLOAK_WINDOWS_MEDIA_PACK"]
fn choose_and_rank(cx: &mut TestAppContext) {
    let pack = PathBuf::from(std::env::var_os("CLOAK_WINDOWS_MEDIA_PACK").unwrap());
    let root = TempDir::new().unwrap();
    let (mut ui, service, id) = open_media(cx, root.path());
    choose(&mut ui, Some(&pack));
    let installed = service.data_dir().join("qvac-media-v1");
    let search = |ui: &mut VisualTestContext, phrase: &str| {
        ui.update(|window, cx| {
            window.click("media-query", cx);
            window.press("ctrl-a", cx);
            window.input(phrase, cx);
            assert_eq!(window.find("media-query").value(), Some(phrase));
            assert_ne!(
                window.find(format!("media-search-{id}")).disabled(),
                Some(true)
            );
            window.click(format!("media-search-{id}"), cx);
        });
        settle(ui);
    };
    for (phrase, index) in [
        ("a clock ticking rhythmically", 2),
        ("a colorful donut pie chart", 0),
    ] {
        search(&mut ui, phrase);
        ui.update(|window, cx| {
            let rows = window.find_all_by_label("Open");
            assert_eq!(rows.len(), 3);
            let top = format!("media-open-live-med-{id}-{index}");
            assert_eq!(rows[0].path(), window.find(top.clone()).path());
            window.click(top, cx);
        });
        settle(&mut ui);
        let original = root.path().join("samples").join(SAMPLES[index]);
        let opened = ui.opened_path().unwrap();
        assert_eq!(fs::read(opened).unwrap(), fs::read(original).unwrap());
    }
    fs::write(installed.join("search.cjs"), b"changed").unwrap();
    search(&mut ui, "a clock ticking rhythmically");
    ui.update(|window, _| {
        assert_ne!(window.find("media-choose-pack").disabled(), Some(true));
        assert!(window.find_all_by_label("Open").is_empty());
    });
    let tid = "parity_ui_contracts::windows_media::choose_and_rank";
    emit_pass("tauri.command.workspace_media::search_windows_media", tid);
}
