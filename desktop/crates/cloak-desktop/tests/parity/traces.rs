use super::*;
use cloak_desktop_service::domains::workspace_agent::gate_store::HostGateStore;

const FIRST: &str = "thr-0123456789";
const SECOND: &str = "35244c90-4e97-43d6-9177-01cc4d492551";
const MODEL: &str = "deepseek-ai/DeepSeek-V3.1";

fn seed_chat(root: &Path, id: &str, count: usize) {
    let mut messages = Vec::new();
    let mut receipts = Vec::new();
    let created = "2026-12-01T10:00:00Z";
    for (i, (question, reply, route)) in [
        ("Hello", "Hi", "near"),
        ("Count to two", "One, two", "near"),
        ("Local only", "Local answer", "local"),
        ("Unfinished", "Partial", "near"),
        ("No receipt", "Unconfirmed", "near"),
        ("Contact me at person@example.com", "Ask Northstar", "near"),
    ]
    .into_iter()
    .enumerate()
    {
        if i == 1 && count == 2 {
            continue;
        }
        let answer_id = 2 * i + 2;
        for (mid, role, content) in [
            (answer_id - 1, "user", question),
            (answer_id, "assistant", reply),
        ] {
            let mut message = json!({
                "id": mid, "role": role, "content": content, "mode": "Ask",
                "citations": ["private citation"], "streaming": false, "created_at": created
            });
            if i == 3 && role == "assistant" {
                message["completion_status"] = json!("interrupted");
            }
            messages.push(message);
        }
        if i != 4 {
            receipts.push(json!({
                "turn_id": format!("turn-{answer_id}"), "timestamp": created, "route_id": route,
                "answering_model": MODEL, "requested_model": MODEL, "privacy_label": "Fixture",
                "verification_status": "Synthetic test turn"
            }));
        }
    }
    let snapshot = json!({
        "id": id, "title": "Synthetic chat", "mode": "Ask", "pinned": false,
        "selected_route_id": "near", "selected_model": MODEL, "exclude_personal_context": false,
        "updated_at": created, "estimated_cost_micros": 0, "draft": "Unsent draft",
        "compacted_summary": "Hidden summary", "messages": messages, "turn_receipts": receipts
    });
    HostGateStore::new(root)
        .upsert_imported_session(id, snapshot.to_string(), Vec::new())
        .unwrap();
}

fn open_inspector(
    cx: &mut TestAppContext,
    svc: &DesktopService,
) -> (VisualTestContext, Entity<WorkspaceWindow>) {
    let (mut vcx, view) = open_test_workspace(cx, svc.clone());
    vcx.simulate_resize(gpui::size(gpui::px(1440.), gpui::px(2400.)));
    switch_to_unlocked_private_cloud(svc, &mut vcx, &view);
    vcx.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.navigate_destination(
                CloakDestination::Cloud {
                    sub: CloudSubRoute::Near,
                },
                window,
                cx,
            );
        });
        window.render_frame(cx);
        window.click("near-toggle-inspector-btn", cx);
    });
    vcx.run_until_parked();
    (vcx, view)
}

fn answer(vcx: &mut VisualTestContext, choice: &str) {
    vcx.simulate_prompt_answer(choice);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
}

fn check_row(vcx: &mut VisualTestContext, id: &str, turns: usize, bytes: usize) {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        let label = format!("Remove trace for {id} · {turns} turns · {bytes} bytes");
        let button = window.find(format!("near-remove-{id}"));
        assert!(button.visible());
        assert_eq!(button.label(), Some(label.as_str()));
    });
}

#[gpui_kit::test]
fn saved_chat_exports(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let folder = root.path().join("Traces");
    let config = cloak_core::CloakConfig {
        private_words: "Northstar".into(),
        ..Default::default()
    };
    let config_path = root.path().join("config.json");
    let original_config = serde_json::to_vec(&config).unwrap();
    fs::write(&config_path, &original_config).unwrap();
    seed_chat(root.path(), FIRST, 2);
    seed_chat(root.path(), SECOND, 3);
    let svc = DesktopService::open_fixture_pilot(root.path()).unwrap();
    let (mut vcx, view) = open_inspector(cx, &svc);
    let original = svc.workspace_select_thread(FIRST).active_thread.unwrap();
    let export = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| window.click("near-export", cx));
        let (title, body) = vcx.pending_prompt().expect("confirm before exporting");
        assert!(body.contains("unencrypted"));
        assert!(body.contains("Sharing stays unchanged"));
        assert!(body.contains("Nothing is uploaded"));
        title
    };
    assert!(export(&mut vcx).contains(FIRST));
    answer(&mut vcx, "Cancel");
    assert!(!folder.exists());
    assert_eq!(fs::read(&config_path).unwrap(), original_config);

    assert!(export(&mut vcx).contains(FIRST));
    svc.workspace_select_thread(SECOND);
    answer(&mut vcx, "Export");
    assert!(!folder.exists(), "selection changed during confirmation");

    for (id, count) in [(FIRST, 2), (SECOND, 3)] {
        svc.workspace_select_thread(id);
        let title = export(&mut vcx);
        assert!(title.contains(id) && title.contains(&format!("{count} turns")));
        answer(&mut vcx, "Export");
        let path = folder.join(format!("{id}.json"));
        let bytes = fs::read(&path).unwrap();
        let records: Vec<Value> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(records.len(), 1 + 2 * count);
        assert_eq!(
            records[0],
            json!({"role": "meta", "model": MODEL, "source": "cloak"})
        );
        assert_eq!(records[1]["content"], "Hello");
        assert_eq!(records[2]["content"], "Hi");
        assert_eq!(records[1]["timestamp"], "2026-12-01T10:00:00Z");
        assert!(
            records[count * 2 - 1]["content"]
                .as_str()
                .unwrap()
                .starts_with("Contact me at ")
        );
        assert!(
            records[count * 2]["content"]
                .as_str()
                .unwrap()
                .starts_with("Ask ")
        );
        if count == 3 {
            assert_eq!(records[3]["content"], "Count to two");
            assert_eq!(records[4]["content"], "One, two");
        }
        for pair in records[1..].as_chunks::<2>().0 {
            assert_eq!(pair[0]["role"], "user");
            assert_eq!(pair[1]["role"], "assistant");
            assert!(
                pair[0]["timestamp"].as_str().unwrap() < pair[1]["timestamp"].as_str().unwrap()
            );
        }
        let text = std::str::from_utf8(&bytes).unwrap();
        for excluded in [
            "Local only",
            "Local answer",
            "Unfinished",
            "Partial",
            "Unconfirmed",
            "No receipt",
            "private citation",
            "Hidden summary",
            "Unsent draft",
            "person@example.com",
            "Northstar",
        ] {
            assert!(!text.contains(excluded), "unexpected content: {excluded}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        check_row(&mut vcx, id, count, bytes.len());
    }
    assert_eq!(fs::read(&config_path).unwrap(), original_config);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    let first = folder.join(format!("{FIRST}.json"));
    let second = folder.join(format!("{SECOND}.json"));
    let kept = fs::read(&second).unwrap();
    let refresh = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| window.click("near-refresh", cx));
        vcx.run_until_parked();
    };
    refresh(&mut vcx);
    check_row(&mut vcx, FIRST, 2, fs::read(&first).unwrap().len());
    check_row(&mut vcx, SECOND, 3, kept.len());
    vcx.update(|window, cx| window.click(format!("near-remove-{FIRST}"), cx));
    assert!(vcx.pending_prompt().unwrap().0.contains(FIRST));
    answer(&mut vcx, "Remove");
    assert!(!first.exists());
    refresh(&mut vcx);
    check_row(&mut vcx, SECOND, 3, kept.len());
    vcx.update(|window, _| {
        assert!(window.try_find(format!("near-remove-{FIRST}")).is_none());
        window.remove_window();
    });
    vcx.run_until_parked();
    drop((view, vcx, svc));

    let reopened = DesktopService::open_fixture_pilot(root.path()).unwrap();
    let restored = reopened.workspace_thread_by_id(FIRST).unwrap();
    assert_eq!(restored.messages, original.messages);
    assert_eq!(restored.turn_receipts, original.turn_receipts);
    assert_eq!(restored.draft, original.draft);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    assert_eq!(fs::read(second).unwrap(), kept);
    assert!(!first.exists());
    let tid = "parity_ui_contracts::traces::saved_chat_exports";
    for row in [
        "tauri.command.near_traces::export_near_trace",
        "tauri.command.near_traces::list_near_traces",
        "tauri.command.near_traces::remove_near_trace",
    ] {
        emit_pass(row, tid);
    }
}

#[gpui_kit::test]
fn profile_folder_handoff(cx: &mut TestAppContext) {
    let root = TempDir::new().unwrap();
    let svc = DesktopService::open_fixture_pilot(root.path()).unwrap();
    let folder = root.path().join("Traces");
    let (mut vcx, _view) = open_inspector(cx, &svc);
    assert!(!folder.exists());
    vcx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("near-export").is_none());
    });
    let other = TempDir::new().unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(other.path(), &folder).unwrap();
    #[cfg(not(unix))]
    fs::write(&folder, b"occupied").unwrap();
    vcx.update(|window, cx| window.click("near-folder", cx));
    vcx.run_until_parked();
    assert_eq!(vcx.opened_path(), None);
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    vcx.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("near-refresh").label(), Some("Retry List"));
    });
    fs::remove_file(&folder).unwrap();
    vcx.update(|window, cx| window.click("near-folder", cx));
    vcx.run_until_parked();
    assert!(folder.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&folder).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    // GPUI records the system handoff in memory. No native file manager runs in this test.
    assert_eq!(vcx.opened_path().as_deref(), Some(folder.as_path()));
    assert!(vcx.opened_url().is_none());
}
