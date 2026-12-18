use super::*;
use cloak_desktop::spheres::apps::ledger_backup_row;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Context, IntoElement, Render};
use std::cell::RefCell;
use std::rc::Rc;

const REVEAL: &str = "apps-reveal-ledger-backup";

// Mount only the production row so the rest of Connected Apps never scans the host.
struct BackupWindow {
    service: DesktopService,
    requests: Rc<RefCell<Vec<PathBuf>>>,
}

impl Render for BackupWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let requests = self.requests.clone();
        ledger_backup_row(
            self.service.clone(),
            true,
            move |_, path| requests.borrow_mut().push(path.to_owned()),
            cx,
        )
    }
}

fn mount_backup(
    cx: &mut TestAppContext,
    service: DesktopService,
    requests: Rc<RefCell<Vec<PathBuf>>>,
) -> VisualTestContext {
    cx.update(gpui_kit::init);
    let window = cx.add_window(|window, cx| {
        let view = cx.new(|_| BackupWindow { service, requests });
        Root::new(view, window, cx)
    });
    VisualTestContext::from_window(window.into(), cx)
}

fn assert_absent(window: &mut Window, cx: &mut gpui::App) {
    window.render_frame(cx);
    assert_eq!(
        window.find("apps-ledger-backup").description(),
        Some("No backup is available.")
    );
    assert_eq!(window.find(REVEAL).disabled(), Some(true));
    window.click(REVEAL, cx);
}

// The test platform has no Finder. Check the exact handoff without claiming native evidence.
#[gpui_kit::test]
fn reveal_quarantined_ledger_backup(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    let ledger = dir.path().join("spend-ledger.json");
    let original = b"{incomplete synthetic ledger";
    fs::write(&ledger, original).unwrap();
    let service = DesktopService::open_production(dir.path(), None).unwrap();
    let backup = service
        .quarantined_spend_ledger()
        .expect("quarantined copy");
    assert_eq!(backup.parent(), Some(dir.path()));
    assert_ne!(backup, ledger);
    assert_eq!(fs::read(&backup).unwrap(), original);
    let requests = Rc::new(RefCell::new(Vec::new()));
    let mut vcx = mount_backup(cx, service.clone(), requests.clone());
    vcx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.find(REVEAL).visible());
        assert_ne!(window.find(REVEAL).disabled(), Some(true));
        window.click(REVEAL, cx);
        assert_eq!(requests.borrow().as_slice(), std::slice::from_ref(&backup));
        assert_eq!(service.quarantined_spend_ledger().as_ref(), Some(&backup));
        assert_eq!(fs::read(&ledger).unwrap(), original);
        assert_eq!(fs::read(&backup).unwrap(), original);

        let moved = dir.path().join("moved-backup.json");
        fs::rename(&backup, &moved).unwrap();
        assert_absent(window, cx);
        assert_eq!(requests.borrow().len(), 1);
        fs::rename(&moved, &backup).unwrap();
        window.render_frame(cx);
        window.click(REVEAL, cx);
        assert_eq!(*requests.borrow(), [backup.clone(), backup.clone()]);
        assert_eq!(fs::read(&ledger).unwrap(), original);
        assert_eq!(fs::read(&backup).unwrap(), original);
    });
}

#[gpui_kit::test]
fn no_quarantined_ledger_backup(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    let ledger = dir.path().join("spend-ledger.json");
    let unrelated = dir.path().join("spend-ledger.corrupt-123-abcd1234.json");
    fs::write(&ledger, b"[]\n").unwrap();
    fs::write(&unrelated, b"older copy").unwrap();
    let service = DesktopService::open_production(dir.path(), None).unwrap();
    let requests = Rc::new(RefCell::new(Vec::new()));
    let mut vcx = mount_backup(cx, service, requests.clone());
    vcx.update(assert_absent);
    assert!(requests.borrow().is_empty());
    assert_eq!(fs::read(&ledger).unwrap(), b"[]\n");
    assert_eq!(fs::read(&unrelated).unwrap(), b"older copy");
}
