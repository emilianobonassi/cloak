//! Exercise the mobile card through GPUI. The peer owns only disposable, in-memory records.
use super::{emit_pass, matrix_ids_for_category, open_test_workspace};
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::{DesktopService, LifecycleEvent};
use gpui_kit as gpui;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

const FINGERPRINT: &str = "0123456789abcdef";
const DEVICE: &str = "abcd1234abcd1234abcd1234abcd1234abcd1234abcd1234abcd1234abcd1234";
const FIRST: &str = "10000000-0000-4000-8000-000000000001";
const SECOND: &str = "10000000-0000-4000-8000-000000000002";
const REFRESH: &str = "phone-refresh-status";

struct Peer {
    status: Value,
    commands: Vec<Value>,
    next_status: Option<Result<Value, String>>,
    expiry: Option<chrono::DateTime<chrono::Utc>>,
}

impl Peer {
    fn exchange(&mut self, request: &Value) -> Result<Value, String> {
        self.commands.push(request.clone());
        let id = &request["id"];
        match request["command"].as_str().unwrap() {
            "status" => {
                assert!(request["policyEpoch"].as_u64().is_some());
                return self
                    .next_status
                    .take()
                    .unwrap_or_else(|| Ok(self.status.clone()));
            }
            "invite" => {
                assert_eq!(request["fingerprint"], FINGERPRINT);
                assert_eq!(request["server"], "https://disposable.ts.net");
                assert!(request.get("lan").is_none());
                let live = self.expiry.is_some_and(|t| t > chrono::Utc::now());
                self.status = json!({"inviting": live});
                let url =
                    format!("regentsmobile://cloak-pair?v=2&invite=disposable&fp={FINGERPRINT}");
                return Ok(json!({
                    "url": url,
                    "expiresAt": self.expiry.map(|t| t.to_rfc3339()),
                }));
            }
            "approve" => {
                if self.status.get("pending").is_none() || &self.status["requestID"] != id {
                    return Err("This request is no longer waiting.".into());
                }
                assert_eq!(id, DEVICE);
                self.status = paired();
            }
            "revoke" => {
                assert_eq!(id, DEVICE);
                self.status = json!({});
            }
            "approval-cancel" => {
                let item = self.status["approvals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|row| row["id"] == *id)
                    .expect("known approval");
                assert_eq!(item["status"], "pending");
                item["status"] = json!("cancelled");
            }
            "ack" => {
                self.status["inbox"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|row| row["id"] != *id);
            }
            _ => panic!("unexpected phone command"),
        }
        Ok(json!({}))
    }
}

fn paired() -> Value {
    json!({
        "name": "Test phone",
        "requestID": DEVICE,
        "devices": [{"id": DEVICE, "name": "Test phone", "deviceKind": "phone"}],
    })
}

struct Phone {
    window: VisualTestContext,
    peer: Arc<Mutex<Peer>>,
    service: DesktopService,
    dir: TempDir,
}

impl Phone {
    fn open(cx: &mut TestAppContext, status: Value) -> Self {
        let dir = TempDir::new().unwrap();
        let service = DesktopService::open_fixture_pilot(dir.path()).unwrap();
        for event in [
            LifecycleEvent::UnlockWithFreshPresence,
            LifecycleEvent::SecurityProfileChanged(SecurityProfile::PrivateCloud),
            LifecycleEvent::UnlockWithFreshPresence,
        ] {
            service.handle_lifecycle_event(event).unwrap();
        }
        let (mut window, view) = open_test_workspace(cx, service.clone());
        let peer = Arc::new(Mutex::new(Peer {
            status,
            commands: vec![],
            next_status: None,
            expiry: None,
        }));
        window.update(|window, cx| {
            let url = "cloak://regents/mobile";
            assert!(view.update(cx, |v, cx| v.apply_deep_link(url, window, cx)));
            window.render_frame(cx);
            let status = window.find("phone-status");
            assert_eq!(status.label(), Some("Phone Companion unavailable"));
            assert_eq!(window.find(REFRESH).disabled(), Some(true));
            assert_eq!(window.find("phone-create-qr").disabled(), Some(true));
            let local = peer.clone();
            view.update(cx, |v, cx| {
                v.install_phone_fixture_peer(
                    FINGERPRINT,
                    move |req| local.lock().unwrap().exchange(req),
                    cx,
                );
            });
            window.render_frame(cx);
        });
        window.run_until_parked();
        assert!(peer.lock().unwrap().commands.is_empty());
        Self {
            window,
            peer,
            service,
            dir,
        }
    }

    fn click(&mut self, id: impl Into<gpui::ElementId>) -> String {
        let id = id.into();
        self.window.update(|window, cx| {
            window.render_frame(cx);
            assert_ne!(window.find(id.clone()).disabled(), Some(true));
            window.click(id, cx);
        });
        self.window.run_until_parked();
        self.window.update(|window, cx| {
            window.render_frame(cx);
            window.find("phone-status").label().unwrap().to_owned()
        })
    }

    fn check_items(&mut self, prefix: &str, first: Option<&str>, second: Option<&str>) {
        self.window.update(|w, _| {
            for (id, expected) in [(FIRST, first), (SECOND, second)] {
                let item = w.try_find(format!("phone-{prefix}-{id}"));
                assert_eq!(item.as_ref().and_then(|item| item.label()), expected);
                if let Some(label) = expected {
                    assert_eq!(w.find_all_by_label(label).len(), 1);
                } else {
                    assert!(item.is_none());
                }
            }
        });
    }

    fn lock_before_click(&mut self, id: String) {
        let before = self.peer.lock().unwrap().commands.len();
        self.window.update(|w, cx| {
            assert!(w.find(id.clone()).visible());
            self.service
                .handle_lifecycle_event(LifecycleEvent::SessionLock)
                .unwrap();
            assert!(self.service.snapshot().unwrap().locked);
            w.click(id, cx);
        });
        self.window.run_until_parked();
        assert_eq!(self.peer.lock().unwrap().commands.len(), before);
    }
}

#[gpui_kit::test]
fn pairing_binds_to_the_displayed_request(cx: &mut TestAppContext) {
    let waiting = json!({"pending":"Test phone", "requestID":DEVICE});
    let mut phone = Phone::open(cx, waiting.clone());
    assert_eq!(phone.click(REFRESH), "Pairing request waiting: Test phone");
    let different = json!({"pending":"Other phone", "requestID":FIRST});
    phone.peer.lock().unwrap().status = different.clone();
    phone.click("phone-approve-pending");
    phone.window.update(|w, _| {
        assert_eq!(
            w.find("phone-error").label(),
            Some("This request is no longer waiting.")
        );
        assert!(w.try_find("phone-unpair-abcd1234").is_none());
    });
    {
        let mut peer = phone.peer.lock().unwrap();
        assert_eq!(peer.commands[1], json!({"command":"approve","id":DEVICE}));
        assert_eq!(peer.status, different);
        peer.status = waiting;
    }
    assert_eq!(phone.click(REFRESH), "Pairing request waiting: Test phone");
    assert_eq!(phone.click("phone-approve-pending"), "Paired (1 device)");
    phone.window.update(|w, _| {
        assert!(w.try_find("phone-approve-pending").is_none());
        assert!(w.find("phone-unpair-abcd1234").visible());
    });
    let peer = phone.peer.lock().unwrap();
    assert_eq!(peer.status, paired());
    assert_eq!(peer.commands[3], json!({"command":"approve","id":DEVICE}));
    emit_pass(
        "tauri.command.phone_companion::approve_phone_pairing",
        "parity_ui_contracts::phone::pairing_binds_to_the_displayed_request",
    );
}

#[gpui_kit::test]
fn companion_status(cx: &mut TestAppContext) {
    let mut phone = Phone::open(cx, json!({"pending": "Waiting phone", "requestID": DEVICE}));
    assert_eq!(
        phone.click(REFRESH),
        "Pairing request waiting: Waiting phone"
    );
    phone.window.update(|w, _| {
        assert!(w.try_find("phone-approve-pending").is_some());
    });
    phone.peer.lock().unwrap().status = paired();
    assert_eq!(phone.click(REFRESH), "Paired (1 device)");
    phone.window.update(|w, _| {
        assert!(w.try_find("phone-approve-pending").is_none());
        assert!(w.find("phone-unpair-abcd1234").visible());
    });
    assert!(
        phone
            .click("phone-unpair-abcd1234")
            .contains("Ready to pair")
    );
    {
        let mut peer = phone.peer.lock().unwrap();
        assert_eq!(peer.commands[2], json!({"command": "revoke", "id": DEVICE}));
        assert_eq!(peer.status, json!({}));
        peer.next_status = Some(Ok(paired()));
    }
    assert!(phone.click(REFRESH).contains("Ready to pair"));
    assert!(phone.peer.lock().unwrap().next_status.is_none());
    phone.window.update(|w, _| {
        assert!(w.try_find("phone-unpair-abcd1234").is_none());
    });
    let id = "tauri.command.phone_companion::get_phone_companion_status";
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, "parity_ui_contracts::phone::companion_status");
}

#[gpui_kit::test]
fn disposable_invite(cx: &mut TestAppContext) {
    let mut phone = Phone::open(cx, json!({}));
    let origin = phone.dir.path().join("phone-handoff-tailscale.txt");
    std::fs::write(origin, "https://disposable.ts.net").unwrap();
    let now = chrono::Utc::now();
    phone.peer.lock().unwrap().expiry = Some(now + chrono::Duration::seconds(150));
    assert_eq!(
        phone.click("phone-create-qr"),
        "Waiting for your phone to scan the QR code"
    );
    phone.window.update(|w, _| {
        let status = w.find("phone-status");
        let fingerprint = format!("Fingerprint {FINGERPRINT}");
        assert!(status.description().unwrap().contains(&fingerprint));
        let qr = w.find("phone-companion-qr-panel");
        assert!(qr.visible() && qr.label().unwrap().contains("Expires in 2m"));
        assert!(w.try_find("phone-copy-qr-link").is_some());
    });

    // A replacement expires in transit. The previous request and QR both become unusable.
    phone.peer.lock().unwrap().status = json!({"pending": "Old phone", "requestID": DEVICE});
    assert!(phone.click(REFRESH).contains("Old phone"));
    phone.peer.lock().unwrap().expiry = Some(now - chrono::Duration::seconds(1));
    assert!(phone.click("phone-create-qr").contains("Ready to pair"));
    phone.window.update(|w, _| {
        assert!(w.try_find("phone-companion-qr-panel").is_none());
        assert!(w.try_find("phone-copy-qr-link").is_none());
        assert!(w.try_find("phone-approve-pending").is_none());
        assert!(w.try_find("phone-regen-expired-qr").is_some());
    });
    phone.peer.lock().unwrap().next_status = Some(Ok(json!({
        "pending": "Late phone", "requestID": DEVICE,
    })));
    assert!(phone.click(REFRESH).contains("Ready to pair"));
    phone.window.update(|w, _| {
        assert!(w.try_find("phone-approve-pending").is_none());
        assert!(w.try_find("phone-copy-qr-link").is_none());
    });
    phone.peer.lock().unwrap().expiry = None;
    phone.click("phone-create-qr");
    phone.window.update(|w, _| {
        assert!(
            w.find("phone-error")
                .label()
                .unwrap()
                .contains("expiration")
        );
        assert!(w.try_find("phone-copy-qr-link").is_none());
    });
    let peer = phone.peer.lock().unwrap();
    let invites = peer.commands.iter().filter(|c| c["command"] == "invite");
    assert_eq!(invites.count(), 3);
    assert!(peer.next_status.is_none());
    assert!(peer.status.get("devices").is_none());
    let id = "tauri.command.phone_companion::create_phone_pairing_invite";
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, "parity_ui_contracts::phone::disposable_invite");
}

#[gpui_kit::test]
fn cancel_pending_approval(cx: &mut TestAppContext) {
    let mut status = paired();
    status["approvals"] = json!([
        {"id": FIRST, "title": "Review draft", "status": "pending"},
        {"id": SECOND, "title": "Review outline", "status": "pending"},
    ]);
    let mut phone = Phone::open(cx, status.clone());
    let draft = Some("Cancel Request · Review draft");
    let outline = Some("Cancel Request · Review outline");
    phone.click(REFRESH);
    phone.check_items("cancel", draft, outline);
    phone.click(format!("phone-cancel-{SECOND}"));
    phone.check_items("cancel", draft, None);
    {
        let mut peer = phone.peer.lock().unwrap();
        assert_eq!(
            peer.commands[1],
            json!({"command": "approval-cancel", "id": SECOND})
        );
        assert_eq!(peer.status["approvals"][0], status["approvals"][0]);
        assert_eq!(peer.status["approvals"][1]["status"], "cancelled");
        peer.next_status = Some(Ok(status.clone()));
    }
    phone.click(REFRESH);
    phone.check_items("cancel", draft, None);
    assert!(phone.peer.lock().unwrap().next_status.is_none());
    status["approvals"][1]["status"] = json!("approved");
    phone.peer.lock().unwrap().next_status = Some(Ok(status));
    phone.click(REFRESH);
    phone.check_items("cancel", draft, None);
    {
        let peer = phone.peer.lock().unwrap();
        assert!(peer.next_status.is_none());
        assert_eq!(peer.status["approvals"][1]["status"], "cancelled");
        assert!(peer.commands[2..].iter().all(|c| c["command"] == "status"));
    }
    phone.lock_before_click(format!("phone-cancel-{FIRST}"));
    let id = "tauri.command.phone_companion::cancel_phone_approval";
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, "parity_ui_contracts::phone::cancel_pending_approval");
}

#[gpui_kit::test]
fn acknowledge_received_chat(cx: &mut TestAppContext) {
    let mut status = paired();
    status["inbox"] = json!([
        {"id": FIRST, "title": "First chat", "messages": [{"text": "First message"}]},
        {"id": SECOND, "title": "Second chat", "messages": [{"text": "Second message"}]},
    ]);
    let mut phone = Phone::open(cx, status.clone());
    let first = Some("Dismiss · First chat");
    let second = Some("Dismiss · Second chat");
    phone.click(REFRESH);
    phone.check_items("dismiss", first, second);
    // Lose the status reply after the peer has applied the acknowledgement. Retry the same row.
    phone.peer.lock().unwrap().next_status = Some(Err("Interrupted refresh".into()));
    let button = format!("phone-dismiss-{FIRST}");
    phone.click(button.clone());
    phone.window.update(|w, _| {
        assert_eq!(w.find("phone-error").label(), Some("Interrupted refresh"));
    });
    let remaining = json!([status["inbox"][1]]);
    assert_eq!(phone.peer.lock().unwrap().status["inbox"], remaining);
    phone.click(button);
    phone.check_items("dismiss", None, second);
    phone
        .window
        .update(|w, _| assert!(w.try_find("phone-error").is_none()));
    phone.click(REFRESH);
    phone.check_items("dismiss", None, second);
    phone.lock_before_click(format!("phone-dismiss-{SECOND}"));
    let peer = phone.peer.lock().unwrap();
    let ack = json!({"command": "ack", "id": FIRST});
    assert_eq!(peer.commands[1], ack);
    assert_eq!(peer.commands[3], ack);
    assert_eq!(peer.status["inbox"], remaining);
    let id = "tauri.command.phone_companion::ack_phone_transfer";
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, "parity_ui_contracts::phone::acknowledge_received_chat");
}
