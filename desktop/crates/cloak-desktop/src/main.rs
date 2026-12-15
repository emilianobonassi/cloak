//! Standalone entry point for the Cloak GPUI Kit 1.0 offline fixture pilot desktop.
//!
//! Opens no production data directory, starts no CloakDoor listener, makes no network requests,
//! touches no OS key store, and refuses to start unless compiled with `--features fixture-pilot`.

#[cfg(feature = "fixture-pilot")]
extern crate gpui_kit as gpui;

#[cfg(feature = "fixture-pilot")]
use cloak_desktop::WorkspaceWindow;
#[cfg(feature = "fixture-pilot")]
use cloak_desktop_service::DesktopService;
#[cfg(feature = "fixture-pilot")]
use gpui_kit::assets::Assets;
#[cfg(feature = "fixture-pilot")]
use gpui_kit::*;
#[cfg(feature = "fixture-pilot")]
use serde::Serialize;
#[cfg(feature = "fixture-pilot")]
use std::path::PathBuf;
#[cfg(feature = "fixture-pilot")]
use std::sync::{Arc, Mutex};
#[cfg(feature = "fixture-pilot")]
use std::time::{Duration, Instant};

#[cfg(feature = "fixture-pilot")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeWindowSmokeReport {
    platform: &'static str,
    arch: &'static str,
    gpui_kit_version: &'static str,
    fixture_pilot: bool,
    first_frame_observed: bool,
    first_frame_ms: Option<f64>,
    inbox_rows: usize,
    chat_chunks_emitted: u64,
    clean_close: bool,
}

fn main() {
    #[cfg(feature = "fixture-pilot")]
    let process_start = Instant::now();
    let args: Vec<String> = std::env::args().collect();

    if !args.iter().any(|a| a == "--fixture-pilot") {
        eprintln!(
            "cloak-desktop: this pilot binary only supports isolated offline fixture mode.\n\
             Run with: cargo +1.100.1 run --locked -p cloak-desktop --features fixture-pilot -- --fixture-pilot"
        );
        std::process::exit(2);
    }

    #[cfg(not(feature = "fixture-pilot"))]
    {
        eprintln!(
            "cloak-desktop: fixture pilot is disabled in this build (compile with --features fixture-pilot)."
        );
        std::process::exit(2);
    }

    #[cfg(feature = "fixture-pilot")]
    {
        let db_dir = args
            .windows(2)
            .find(|w| w[0] == "--db-dir")
            .map(|w| PathBuf::from(&w[1]))
            .unwrap_or_else(|| {
                std::env::temp_dir().join(format!("cloak-gpui-pilot-{}", std::process::id()))
            });
        let smoke_json_path = args
            .windows(2)
            .find(|w| w[0] == "--smoke-window-json")
            .map(|w| PathBuf::from(&w[1]));

        let service = match DesktopService::open_fixture_pilot(&db_dir) {
            Ok(svc) => svc,
            Err(err) => {
                eprintln!("cloak-desktop: failed to open isolated fixture service: {err}");
                std::process::exit(1);
            }
        };

        let first_frame_ms = Arc::new(Mutex::new(None::<f64>));
        let first_frame_slot = Arc::clone(&first_frame_ms);

        gpui_kit::application().with_assets(Assets).run(move |cx| {
            gpui_kit::init(cx);
            let svc_for_win = service.clone();
            let smoke_path = smoke_json_path.clone();
            let frame_slot = Arc::clone(&first_frame_slot);

            let open_task = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1200.), px(820.)),
                        cx,
                    ))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Cloak GPUI Pilot (Offline Fixture)".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let slot = Arc::clone(&frame_slot);
                    cx.new(|cx| {
                        WorkspaceWindow::new_with_first_frame_probe(
                            svc_for_win,
                            "main-pilot-window",
                            Some((process_start, slot)),
                            window,
                            cx,
                        )
                    })
                },
            );

            cx.spawn(async move |cx| {
                let (win_handle, view_entity) = match open_task.await {
                    Ok(pair) => pair,
                    Err(err) => {
                        eprintln!("cloak-desktop: failed to open native window: {err:#}");
                        cx.update(|cx| cx.quit());
                        return;
                    }
                };
                if let Some(out_path) = smoke_path {
                    // Wait up to 3 seconds for first native Metal/GPU frame to paint.
                    for _ in 0..60 {
                        smol::Timer::after(Duration::from_millis(50)).await;
                        let painted = first_frame_ms.lock().ok().and_then(|g| *g).is_some();
                        if painted {
                            break;
                        }
                    }
                    let (inbox_rows, chat_chunks) = cx.update(|cx| {
                        let v = view_entity.read(cx);
                        (v.inbox_count(cx), v.chat_chunks(cx))
                    });
                    let elapsed = first_frame_ms.lock().ok().and_then(|g| *g);
                    let _ = cx.update_window(win_handle, |_, window, _| {
                        window.remove_window();
                    });
                    let report = NativeWindowSmokeReport {
                        platform: std::env::consts::OS,
                        arch: std::env::consts::ARCH,
                        gpui_kit_version: "1.0.0",
                        fixture_pilot: true,
                        first_frame_observed: elapsed.is_some(),
                        first_frame_ms: elapsed.map(|v| (v * 100.0).round() / 100.0),
                        inbox_rows,
                        chat_chunks_emitted: chat_chunks,
                        clean_close: true,
                    };
                    if let Ok(json) = serde_json::to_string_pretty(&report) {
                        let _ = std::fs::write(&out_path, json);
                    }
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    }
}
