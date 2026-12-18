//! Exercise the mobile card through GPUI with disposable peer records.
use super::*;
use gpui_kit as gpui;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use std::sync::Arc;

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
    guardian_store: Option<PathBuf>,
}

impl Peer {
    fn exchange(&mut self, request: &Value) -> Result<Value, String> {
        self.commands.push(request.clone());
        let id = &request["id"];
        match request["command"].as_str().unwrap() {
            "status" => {
                assert!(request["policyEpoch"].as_u64().is_some());
                if let Some(reply) = self.next_status.take() {
                    return reply;
                }
                if let Some(path) = &self.guardian_store {
                    let mut status = read_peer_store(path);
                    let copy = status.as_object_mut().unwrap().remove("guardianBundle");
                    if copy.is_some() {
                        status["hasGuardianBundle"] = json!(true);
                    }
                    return Ok(status);
                }
                return Ok(self.status.clone());
            }
            "vault-guardian-clear" => {
                assert_eq!(request, &json!({"command": "vault-guardian-clear"}));
                let path = self.guardian_store.as_ref().unwrap();
                let mut stored = read_peer_store(path);
                let copy = stored.as_object_mut().unwrap().remove("guardianBundle");
                assert!(copy.is_some());
                fs::write(path, serde_json::to_vec(&stored).unwrap()).unwrap();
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
        Self::open_in(cx, TempDir::new().unwrap(), status)
    }

    fn open_in(cx: &mut TestAppContext, dir: TempDir, status: Value) -> Self {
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
            guardian_store: None,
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

fn read_peer_store(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

const CLEAR: &str = "phone-guardian-clear";
const CONFIRM_CLEAR: &str = "phone-guardian-clear-confirm";
const GUARDIAN: &str = "phone-guardian-status";
const EMPTY_GUARDIAN: &str = "No backup is staged. This build can’t create a new one.";

#[gpui_kit::test]
fn clear_guardian_vault(cx: &mut TestAppContext) {
    let mut phone = Phone::open(cx, json!({}));
    let backups = phone.dir.path().join("backups");
    fs::create_dir_all(&backups).unwrap();
    let original = backups.join("sample.cloakvault");
    let sample = b"disposable-guardian-copy";
    fs::write(&original, sample).unwrap();
    let store = phone.dir.path().join("fixture-peer.json");
    let mut pairing = paired();
    pairing["outbox"] = json!(0);
    pairing["tailscaleOrigin"] = json!("https://disposable.ts.net");
    let mut staged = pairing.clone();
    staged["guardianBundle"] = json!({"envelope": sample});
    fs::write(&store, serde_json::to_vec(&staged).unwrap()).unwrap();
    phone.peer.lock().unwrap().guardian_store = Some(store.clone());

    assert_eq!(phone.click(REFRESH), "Paired (1 device)");
    phone.window.update(|w, _| {
        assert_eq!(w.find("phone-guardian-open").disabled(), Some(true));
        let detail = w.find(GUARDIAN).description().unwrap().to_owned();
        assert_eq!(
            detail,
            "A backup is staged in Phone Companion. This build can’t create a new one."
        );
        assert!(w.try_find(CONFIRM_CLEAR).is_none());
    });
    phone.click(CLEAR);
    phone.window.update(|w, _| {
        let status = w.find(GUARDIAN);
        let description = status.description().unwrap();
        assert!(description.contains("Your local vault and pairings stay intact."));
        assert!(w.find(CONFIRM_CLEAR).visible());
    });
    phone.click("phone-guardian-clear-cancel");
    phone
        .window
        .update(|w, _| assert!(w.try_find(CONFIRM_CLEAR).is_none()));
    assert_eq!(read_peer_store(&store), staged);
    phone.click(CLEAR);
    assert_eq!(phone.peer.lock().unwrap().commands.len(), 1);
    assert_eq!(phone.click(CONFIRM_CLEAR), "Paired (1 device)");
    {
        let peer = phone.peer.lock().unwrap();
        assert_eq!(peer.commands.len(), 3);
        assert_eq!(peer.commands[1], json!({"command": "vault-guardian-clear"}));
        assert_eq!(peer.commands[2]["command"], "status");
    }
    phone.window.update(|w, _| {
        assert!(w.try_find(CLEAR).is_none());
        assert!(w.try_find("phone-error").is_none());
        assert_eq!(w.find(GUARDIAN).description(), Some(EMPTY_GUARDIAN));
    });

    // Reopen the same directory with a fresh view and peer. Only the saved record survives.
    phone.window.update(|w, _| w.remove_window());
    drop(phone.window);
    drop(phone.service);
    drop(phone.peer);
    let mut reopened = Phone::open_in(cx, phone.dir, json!({}));
    reopened.peer.lock().unwrap().guardian_store = Some(store.clone());
    assert_eq!(reopened.click(REFRESH), "Paired (1 device)");
    reopened.window.update(|w, _| {
        assert!(w.find("phone-unpair-abcd1234").visible());
        assert_eq!(w.find(GUARDIAN).description(), Some(EMPTY_GUARDIAN));
        assert!(w.try_find(CLEAR).is_none());
        assert!(w.try_find(CONFIRM_CLEAR).is_none());
    });
    assert_eq!(read_peer_store(&store), pairing);
    assert_eq!(fs::read(&original).unwrap().as_slice(), sample);
    let id = "tauri.command.phone_companion::clear_phone_guardian_vault";
    assert!(matrix_ids_for_category("tauri.command").contains(id));
    emit_pass(id, "parity_ui_contracts::phone::clear_guardian_vault");
}

#[gpui_kit::test]
fn guardian_confirmation_expires_on_lock(cx: &mut TestAppContext) {
    let mut status = paired();
    status["hasGuardianBundle"] = json!(true);
    let mut phone = Phone::open(cx, status);
    phone.click(REFRESH);
    phone.click(CLEAR);
    phone.lock_before_click(CONFIRM_CLEAR.into());
}

#[gpui_kit::test]
fn guardian_clear_interrupted_status(cx: &mut TestAppContext) {
    let mut phone = Phone::open(cx, json!({}));
    let store = phone.dir.path().join("fixture-peer.json");
    let mut staged = paired();
    staged["outbox"] = json!(0);
    staged["guardianBundle"] = json!({"envelope": "synthetic"});
    fs::write(&store, serde_json::to_vec(&staged).unwrap()).unwrap();
    phone.peer.lock().unwrap().guardian_store = Some(store);
    phone.click(REFRESH);
    phone.click(CLEAR);
    phone.peer.lock().unwrap().next_status = Some(Err("Interrupted refresh".into()));
    phone.click(CONFIRM_CLEAR);
    phone.window.update(|w, _| {
        assert!(w.find("phone-error").label().unwrap().contains("Refresh"));
        assert!(w.try_find(CONFIRM_CLEAR).is_none());
        assert_ne!(w.find(GUARDIAN).description(), Some(EMPTY_GUARDIAN));
    });
    assert_eq!(phone.click(REFRESH), "Paired (1 device)");
    phone.window.update(|w, _| {
        assert!(w.try_find("phone-error").is_none());
        assert!(w.try_find(CLEAR).is_none());
        assert_eq!(w.find(GUARDIAN).description(), Some(EMPTY_GUARDIAN));
    });
    let peer = phone.peer.lock().unwrap();
    assert!(
        peer.commands[2..]
            .iter()
            .all(|cmd| cmd["command"] == "status")
    );
}
