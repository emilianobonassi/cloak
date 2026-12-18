use super::{emit_pass, matrix_ids_for_category, open_test_workspace, unlock_if_locked};
use cloak_desktop::WorkspaceWindow;
use cloak_desktop_service::{DesktopService, LifecycleEvent};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{App, Entity, TestAppContext, VisualTestContext, Window};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn open_memory(
    cx: &mut TestAppContext,
    root: &Path,
) -> (VisualTestContext, Entity<WorkspaceWindow>, DesktopService) {
    let service = DesktopService::open_fixture_pilot(root).unwrap();
    let (mut ui, view) = open_test_workspace(cx, service.clone());
    unlock_if_locked(&service, &mut ui, &view);
    ui.update(|window, cx| {
        let url = "cloak://local/memory-projects";
        assert!(view.update(cx, |v, cx| v.apply_deep_link(url, window, cx)));
        window.render_frame(cx);
    });
    ui.run_until_parked();
    ui.update(|window, cx| window.render_frame(cx));
    (ui, view, service)
}

fn edit(window: &mut Window, cx: &mut App, label: &str, text: &str) {
    let field = window.find_by_label(label);
    let input = field.path().iter().rev()
        .find(|id| matches!(id, gpui_kit::ElementId::NamedInteger(name, _) if name.as_ref() == "input"))
        .expect("textarea input");
    window.within(input.clone()).click("input-state", cx);
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    window.press(select_all, cx);
    window.input(text, cx);
    assert_eq!(window.find_by_label(label).value(), Some(text));
}

fn choose(ui: &mut VisualTestContext, file: Option<&Path>) {
    ui.update(|window, cx| window.click("memory-import", cx));
    assert!(ui.did_prompt_for_paths());
    ui.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        file.map(|path| vec![path.to_owned()])
    });
    ui.run_until_parked();
    ui.update(|window, cx| window.render_frame(cx));
}

fn record(id: &str, test_id: &str) {
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, test_id);
}

#[gpui_kit::test]
fn workspace_memory_and_lock(cx: &mut TestAppContext) {
    let first = TempDir::new().unwrap();
    let second = TempDir::new().unwrap();
    let tid = "parity_ui_contracts::local_memory::workspace_memory_and_lock";
    for (root, person, note) in [
        (first.path(), "Avery", "First workspace"),
        (second.path(), "Morgan", "Second workspace"),
    ] {
        let folder = root.join("memories");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("USER.md"), person).unwrap();
        fs::write(folder.join("MEMORY.md"), note).unwrap();
        let (mut ui, view, service) = open_memory(cx, root);
        ui.update(|window, cx| {
            assert_eq!(window.find_by_label("Local profile").value(), Some(person));
            assert_eq!(window.find_by_label("Local memory").value(), Some(note));
            window.click("memory-show-folder", cx);
        });
        assert_eq!(ui.opened_path().as_deref(), Some(folder.as_path()));
        ui.update(|window, cx| {
            edit(window, cx, "Local memory", "draft");
            window.click("memory-import", cx);
        });
        assert!(ui.did_prompt_for_paths());
        let sample = root.join("MEMORY.md");
        fs::write(&sample, "Late selection").unwrap();
        service
            .handle_lifecycle_event(LifecycleEvent::SessionLock)
            .unwrap();
        ui.simulate_path_prompt_response(|_| Some(vec![sample]));
        ui.run_until_parked();
        ui.update(|window, cx| {
            view.update(cx, |v, cx| v.poll_service_and_chat(cx));
            window.render_frame(cx);
            assert!(view.read(cx).session_state(cx).locked);
            for label in ["Local profile", "Local memory", "Hermes preview"] {
                assert!(window.try_find_by_label(label).is_none());
            }
            assert!(window.try_find("memory-show-folder").is_none());
        });
        assert_eq!(fs::read_to_string(folder.join("MEMORY.md")).unwrap(), note);
        service
            .handle_lifecycle_event(LifecycleEvent::UnlockWithFreshPresence)
            .unwrap();
        ui.update(|window, cx| {
            view.update(cx, |v, cx| v.poll_service_and_chat(cx));
            window.render_frame(cx);
            assert!(window.try_find_by_label("Hermes preview").is_none());
            assert_eq!(window.find_by_label("Local memory").value(), Some(note));
        });
        ui.update(|window, _| window.remove_window());
        ui.run_until_parked();
    }
    record("tauri.command.local_memory::read_local_memory", tid);
}

#[gpui_kit::test]
fn missing_memory_folder(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let folder = root.path().join("memories");
    let (mut ui, _, _) = open_memory(cx, root.path());
    assert!(!folder.try_exists().unwrap());
    fs::write(&folder, "occupied").unwrap();
    ui.update(|window, cx| window.click("memory-show-folder", cx));
    assert!(ui.opened_path().is_none());
    assert_eq!(fs::read_to_string(&folder).unwrap(), "occupied");
    fs::remove_file(&folder).unwrap();
    ui.update(|window, cx| window.click("memory-show-folder", cx));
    assert!(folder.is_dir());
    assert_eq!(ui.opened_path().as_deref(), Some(folder.as_path()));
    record(
        "tauri.command.local_memory::open_local_memory_folder",
        "parity_ui_contracts::local_memory::missing_memory_folder",
    );
}

#[gpui_kit::test]
fn save_retry_and_reopen(cx: &mut TestAppContext, restart: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let folder = root.path().join("memories");
    let note = folder.join("MEMORY.md");
    let profile = folder.join("USER.md");
    fs::create_dir(&folder).unwrap();
    fs::write(&note, "Old note").unwrap();
    fs::write(&profile, [0xff]).unwrap();
    let (mut ui, view, service) = open_memory(cx, root.path());
    ui.update(|window, cx| {
        assert!(window.try_find_by_label("Local profile").is_none());
        assert_eq!(fs::read(&profile).unwrap(), [0xff]);
        fs::write(&profile, "Restored").unwrap();
        window.click("memory-retry-0", cx);
        assert_eq!(
            window.find_by_label("Local profile").value(),
            Some("Restored")
        );
        edit(window, cx, "Local profile", "Riley");
        window.click("memory-save-profile", cx);
        edit(window, cx, "Local memory", "  café  ");
    });
    assert_eq!(fs::read_to_string(&profile).unwrap(), "Riley");
    // A second link makes the destination ineligible for a private write.
    let link = root.path().join("second-link");
    fs::hard_link(&note, &link).unwrap();
    ui.update(|window, cx| {
        window.click("memory-save-note", cx);
        assert_eq!(
            window.find_by_label("Local memory").value(),
            Some("  café  ")
        );
    });
    assert_eq!(fs::read_to_string(&note).unwrap(), "Old note");
    fs::remove_file(link).unwrap();
    ui.update(|window, cx| window.click("memory-save-note", cx));
    assert_eq!(fs::read_to_string(&note).unwrap(), "  café  ");
    ui.update(|window, _| window.remove_window());
    ui.run_until_parked();
    drop((ui, view, service));
    let (mut reopened, _, _) = open_memory(restart, root.path());
    reopened.update(|window, _| {
        assert_eq!(window.find_by_label("Local profile").value(), Some("Riley"));
        assert_eq!(
            window.find_by_label("Local memory").value(),
            Some("  café  ")
        );
    });
    record(
        "tauri.command.local_memory::save_local_memory",
        "parity_ui_contracts::local_memory::save_retry_and_reopen",
    );
}

#[gpui_kit::test]
fn review_hermes_import(cx: &mut TestAppContext, restart: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let source = TempDir::new().unwrap();
    let sample = source.path().join("MEMORY.md");
    fs::write(&sample, "Extra line\n").unwrap();
    fs::write(source.path().join("USER.md"), "Do not import").unwrap();
    let folder = root.path().join("memories");
    fs::create_dir(&folder).unwrap();
    let note = folder.join("MEMORY.md");
    fs::write(&note, "Original").unwrap();
    let (mut ui, view, service) = open_memory(cx, root.path());
    ui.update(|window, cx| edit(window, cx, "Local memory", "Draft"));
    choose(&mut ui, None);
    ui.update(|window, _| {
        assert!(window.try_find_by_label("Hermes preview").is_none());
        assert_eq!(window.find_by_label("Local memory").value(), Some("Draft"));
    });
    assert_eq!(fs::read_to_string(&note).unwrap(), "Original");
    let merged = "Draft\n\nExtra line\n";
    for action in ["memory-cancel-import", "memory-add-import"] {
        choose(&mut ui, Some(&sample));
        ui.update(|window, cx| {
            assert_eq!(window.find_by_label("Local memory").value(), Some("Draft"));
            assert_eq!(window.find_by_label("Hermes preview").value(), Some(merged));
            window.click(action, cx);
            assert!(window.try_find_by_label("Hermes preview").is_none());
        });
        assert_eq!(fs::read_to_string(&note).unwrap(), "Original");
    }
    ui.update(|window, cx| {
        assert_eq!(window.find_by_label("Local memory").value(), Some(merged));
        window.click("memory-save-note", cx);
    });
    assert_eq!(fs::read_to_string(&note).unwrap(), merged);
    ui.update(|window, _| window.remove_window());
    ui.run_until_parked();
    drop((ui, view, service));
    let (mut reopened, _, _) = open_memory(restart, root.path());
    choose(&mut reopened, Some(&sample));
    reopened.update(|window, _| {
        assert_eq!(window.find_by_label("Local memory").value(), Some(merged));
        assert!(window.try_find("memory-add-import").is_none());
    });
    assert_eq!(fs::read_to_string(&sample).unwrap(), "Extra line\n");
    assert_eq!(fs::read_to_string(&note).unwrap(), merged);
    assert!(!folder.join("USER.md").try_exists().unwrap());
    record(
        "tauri.command.local_memory::import_hermes_memory",
        "parity_ui_contracts::local_memory::review_hermes_import",
    );
}
