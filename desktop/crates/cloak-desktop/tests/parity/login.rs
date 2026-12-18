#![cfg(target_os = "linux")]

use super::*;
use cloak_platform::login_item::{LoginItem, linux_in};

// Exercise the XDG files only. Installed login and Settings still need native evidence.
#[test]
fn login_entry_survives_restart_without_resuming_apps() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("config");
    let exe = dir.path().join("Cloak V.AppImage");
    fs::write(&exe, []).unwrap();
    let entry = root.join("autostart/sh.regents.cloak.gpui.desktop");
    let service = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    service
        .handle_lifecycle_event(LifecycleEvent::DoorPaused(true))
        .unwrap();

    assert_eq!(linux_in(&root, &exe, None), Some(LoginItem::Off));
    assert!(!root.exists());
    assert_eq!(linux_in(&root, &exe, Some(true)), Some(LoginItem::On));
    let text = fs::read_to_string(&entry).unwrap();
    assert_eq!(
        text,
        format!(
            "[Desktop Entry]\nType=Application\nName=Regents Cloak\nExec=\"{}\"\n",
            exe.display()
        )
    );
    drop(service);

    let reopened = DesktopService::open_fixture_pilot(dir.path()).unwrap();
    assert_eq!(linux_in(&root, &exe, None), Some(LoginItem::On));
    assert!(reopened.snapshot().unwrap().apps_paused);
    fs::remove_file(&entry).unwrap();
    assert_eq!(linux_in(&root, &exe, None), Some(LoginItem::Off));
    assert_eq!(linux_in(&root, &exe, Some(true)), Some(LoginItem::On));
    assert_eq!(linux_in(&root, &exe, Some(false)), Some(LoginItem::Off));
    assert!(!entry.exists());
    assert!(reopened.snapshot().unwrap().apps_paused);
}

#[test]
fn disabled_and_unowned_entries_survive_requested_changes() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let exe = root.join("cloak-desktop");
    fs::write(&exe, []).unwrap();
    let autostart = root.join("autostart");
    fs::create_dir(&autostart).unwrap();
    let legacy = autostart.join("sh.regents.cloak.desktop");
    fs::write(&legacy, "legacy").unwrap();
    let entry = autostart.join("sh.regents.cloak.gpui.desktop");
    let update = |change| linux_in(root, &exe, change);
    assert_eq!(update(Some(true)), Some(LoginItem::On));
    let original = fs::read_to_string(&entry).unwrap();

    for flag in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
        let disabled = format!("{original}{flag}\n");
        fs::write(&entry, &disabled).unwrap();
        for change in [None, Some(true), Some(false)] {
            assert_eq!(update(change), Some(LoginItem::NeedsApproval));
            assert_eq!(fs::read_to_string(&entry).unwrap(), disabled);
        }
    }
    let other = original.replace("cloak-desktop", "another-app");
    fs::write(&entry, &other).unwrap();
    for change in [None, Some(true), Some(false)] {
        assert_eq!(update(change), None);
        assert_eq!(fs::read_to_string(&entry).unwrap(), other);
    }
    fs::remove_file(&entry).unwrap();
    std::os::unix::fs::symlink(&legacy, &entry).unwrap();
    assert_eq!(update(Some(true)), None);
    assert_eq!(update(Some(false)), None);
    assert!(entry.is_symlink());
    assert_eq!(fs::read_to_string(legacy).unwrap(), "legacy");
}
