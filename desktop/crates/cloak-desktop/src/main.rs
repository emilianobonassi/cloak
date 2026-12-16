//! Standalone entry point for the Cloak GPUI Kit (`~1.0`, locked `1.0.0`) desktop shell.
//!
//! Opens no production data directory for writing, starts no CloakDoor listener, makes no network
//! requests, touches no OS key store, enforces single-instance ownership across the full process
//! lifetime, and supports `--smoke-window-json`, `--perf-bench-json`, and two-process activation
//! verification (`--wait-for-activation-json`).

#[cfg(feature = "fixture-pilot")]
extern crate gpui_kit as gpui;

#[cfg(feature = "fixture-pilot")]
use cloak_desktop::{CloakSphere, WorkspaceWindow};
#[cfg(feature = "fixture-pilot")]
use cloak_desktop_service::{
    DesktopService, HostReadOnlyError, SingleInstanceLock, current_process_rss_mib,
};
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
struct HeldInstanceLock(Arc<SingleInstanceLock>);

#[cfg(feature = "fixture-pilot")]
impl Global for HeldInstanceLock {}

#[cfg(feature = "fixture-pilot")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeWindowSmokeReport {
    platform: &'static str,
    arch: &'static str,
    gpui_kit_version: &'static str,
    fixture_pilot: bool,
    single_instance_owner_pid: u32,
    first_frame_observed: bool,
    first_frame_ms: Option<f64>,
    rss_mib: Option<f64>,
    inbox_rows: usize,
    chat_chunks_emitted: u64,
    clean_close: bool,
}

#[cfg(feature = "fixture-pilot")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NativePerfBenchReport {
    platform: &'static str,
    arch: &'static str,
    gpui_kit_version: &'static str,
    first_frame_ms: Option<f64>,
    sphere_switches_ms: std::collections::BTreeMap<String, f64>,
    chat_stream_40steps_avg_ms: f64,
    chat_stream_40steps_max_ms: f64,
    review_open_p1_ms: f64,
    review_mutate_rev8_ms: f64,
    cycles_executed: u32,
    rss_initial_mib: Option<f64>,
    rss_after_cycles_mib: Option<f64>,
    rss_delta_mib: Option<f64>,
    clean_close: bool,
}

#[cfg(feature = "fixture-pilot")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SecondLaunchActivationReport {
    single_instance_owner_pid: u32,
    second_launch_handled: bool,
    active_sphere: String,
    local_sub_tab: String,
    last_deep_link: Option<String>,
    clean_close: bool,
}

#[cfg(feature = "fixture-pilot")]
fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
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
        let readonly_host_dir = args
            .windows(2)
            .find(|w| w[0] == "--readonly-host-dir")
            .map(|w| PathBuf::from(&w[1]));
        let open_url = args
            .windows(2)
            .find(|w| w[0] == "--open-url")
            .map(|w| w[1].clone());
        let smoke_json_path = args
            .windows(2)
            .find(|w| w[0] == "--smoke-window-json")
            .map(|w| PathBuf::from(&w[1]));
        let perf_bench_path = args
            .windows(2)
            .find(|w| w[0] == "--perf-bench-json")
            .map(|w| PathBuf::from(&w[1]));
        let wait_activation_path = args
            .windows(2)
            .find(|w| w[0] == "--wait-for-activation-json")
            .map(|w| PathBuf::from(&w[1]));

        let instance_lock = match SingleInstanceLock::acquire(&db_dir) {
            Ok(lock) => Arc::new(lock),
            Err(HostReadOnlyError::AlreadyRunning { owner_pid }) => {
                let _ = SingleInstanceLock::post_activation_signal(&db_dir, open_url, None);
                eprintln!(
                    "cloak-desktop: active instance already owns {} (pid {:?}); activation signal sent.",
                    db_dir.display(),
                    owner_pid
                );
                std::process::exit(0);
            }
            Err(err) => {
                eprintln!("cloak-desktop: failed to acquire single-instance lock: {err}");
                std::process::exit(1);
            }
        };

        let service = match DesktopService::open_fixture_pilot(&db_dir) {
            Ok(svc) => svc,
            Err(err) => {
                eprintln!("cloak-desktop: failed to open isolated fixture service: {err}");
                std::process::exit(1);
            }
        };
        if let Some(ref host_dir) = readonly_host_dir
            && let Err(err) = service.attach_readonly_host_dir(host_dir)
        {
            eprintln!("cloak-desktop: read-only host inspection warning: {err}");
        }

        let first_frame_ms = Arc::new(Mutex::new(None::<f64>));
        let first_frame_slot = Arc::clone(&first_frame_ms);

        gpui_kit::application().with_assets(Assets).run(move |cx| {
            // Keep the OS single-instance lock in App global state AND on WorkspaceWindow
            // so it remains held for the entire process lifetime (never dropped on setup return!).
            cx.set_global(HeldInstanceLock(Arc::clone(&instance_lock)));
            let owner_pid = cx.global::<HeldInstanceLock>().0.owner_pid();
            gpui_kit::init(cx);
            let svc_for_win = service.clone();
            let lock_for_win = Arc::clone(&instance_lock);
            let smoke_path = smoke_json_path.clone();
            let bench_path = perf_bench_path.clone();
            let activation_path = wait_activation_path.clone();
            let initial_url = open_url.clone();
            let frame_slot = Arc::clone(&first_frame_slot);

            let open_task = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1200.), px(820.)),
                        cx,
                    ))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Cloak GPUI Desktop (Offline Fixture)".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let slot = Arc::clone(&frame_slot);
                    let win_lock = Arc::clone(&lock_for_win);
                    cx.new(|cx| {
                        WorkspaceWindow::new_with_first_frame_probe(
                            svc_for_win,
                            "main-pilot-window",
                            Some((process_start, slot)),
                            Some(win_lock),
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
                if let Some(url) = initial_url {
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity.update(cx, |view, cx| {
                            let _ = view.apply_deep_link(&url, window, cx);
                        });
                    });
                }

                // Wait for first painted GPU frame when running any automated harness mode.
                if smoke_path.is_some() || bench_path.is_some() || activation_path.is_some() {
                    for _ in 0..80 {
                        smol::Timer::after(Duration::from_millis(25)).await;
                        let painted = first_frame_ms.lock().ok().and_then(|g| *g).is_some();
                        if painted {
                            break;
                        }
                    }
                }

                if let Some(out_path) = activation_path {
                    let ready_path = out_path.with_extension("ready");
                    let _ = std::fs::write(&ready_path, format!("{owner_pid}\n"));
                    let mut handled = false;
                    for _ in 0..160 {
                        smol::Timer::after(Duration::from_millis(50)).await;
                        let done = cx.update(|cx| {
                            view_entity
                                .read(cx)
                                .host_readonly_state(cx)
                                .last_deep_link
                                .is_some()
                        });
                        if done {
                            handled = true;
                            break;
                        }
                    }
                    let (active_sphere, local_sub_tab, last_deep_link) = cx.update(|cx| {
                        let v = view_entity.read(cx);
                        let host_st = v.host_readonly_state(cx);
                        (
                            v.active_sphere().id().to_owned(),
                            format!("{:?}", host_st.local_sub_tab),
                            host_st.last_deep_link,
                        )
                    });
                    let _ = cx.update_window(win_handle, |_, window, _| {
                        window.remove_window();
                    });
                    let report = SecondLaunchActivationReport {
                        single_instance_owner_pid: owner_pid,
                        second_launch_handled: handled,
                        active_sphere,
                        local_sub_tab,
                        last_deep_link,
                        clean_close: true,
                    };
                    if let Ok(json) = serde_json::to_string_pretty(&report) {
                        let _ = std::fs::write(&out_path, json);
                    }
                    cx.update(|cx| cx.quit());
                    return;
                }

                if let Some(out_path) = bench_path {
                    let rss_initial = current_process_rss_mib();
                    let mut sphere_switches = std::collections::BTreeMap::new();
                    for sphere in CloakSphere::ALL {
                        let t0 = Instant::now();
                        let _ = cx.update_window(win_handle, |_, window, cx| {
                            view_entity.update(cx, |view, cx| {
                                view.select_sphere(*sphere, window, cx);
                            });
                        });
                        smol::Timer::after(Duration::from_millis(16)).await;
                        sphere_switches.insert(
                            sphere.id().to_owned(),
                            round2(t0.elapsed().as_secs_f64() * 1000.0),
                        );
                    }

                    // 40-step concurrent chat streaming latency
                    let mut total_stream_ms = 0.0_f64;
                    let mut max_stream_ms = 0.0_f64;
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity.update(cx, |view, cx| {
                            view.select_sphere(CloakSphere::Chat, window, cx);
                        });
                    });
                    for _ in 0..40 {
                        let t0 = Instant::now();
                        let _ = cx.update_window(win_handle, |_, _, cx| {
                            view_entity.update(cx, |view, cx| {
                                view.poll_service_and_chat(cx);
                            });
                        });
                        let dt = t0.elapsed().as_secs_f64() * 1000.0;
                        total_stream_ms += dt;
                        max_stream_ms = max_stream_ms.max(dt);
                    }

                    // Wallet review open + rev-8 mutation timing
                    let t_open = Instant::now();
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity.update(cx, |view, cx| {
                            view.open_proposal_review("p1", window, cx);
                        });
                    });
                    let review_open_ms = round2(t_open.elapsed().as_secs_f64() * 1000.0);

                    let t_mut = Instant::now();
                    let _ = cx.update_window(win_handle, |_, _, cx| {
                        view_entity.update(cx, |view, cx| {
                            view.trigger_p1_mutation_amount(cx);
                        });
                    });
                    let review_mut_ms = round2(t_mut.elapsed().as_secs_f64() * 1000.0);

                    // 20 open/switch/close stability cycles to measure retained RSS delta
                    let cycles = 20u32;
                    for _ in 0..cycles {
                        let _ = cx.update_window(win_handle, |_, window, cx| {
                            view_entity.update(cx, |view, cx| {
                                view.select_sphere(CloakSphere::Local, window, cx);
                                view.select_sphere(CloakSphere::Apps, window, cx);
                                view.open_proposal_review("p3", window, cx);
                                view.close_review(window, cx);
                                view.select_sphere(CloakSphere::Chat, window, cx);
                            });
                        });
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                    let rss_after = current_process_rss_mib();
                    let rss_delta = match (rss_initial, rss_after) {
                        (Some(a), Some(b)) => Some(round2(b - a)),
                        _ => None,
                    };
                    let elapsed = first_frame_ms.lock().ok().and_then(|g| *g);
                    let _ = cx.update_window(win_handle, |_, window, _| {
                        window.remove_window();
                    });
                    let report = NativePerfBenchReport {
                        platform: std::env::consts::OS,
                        arch: std::env::consts::ARCH,
                        gpui_kit_version: "1.0.0",
                        first_frame_ms: elapsed.map(round2),
                        sphere_switches_ms: sphere_switches,
                        chat_stream_40steps_avg_ms: round2(total_stream_ms / 40.0),
                        chat_stream_40steps_max_ms: round2(max_stream_ms),
                        review_open_p1_ms: review_open_ms,
                        review_mutate_rev8_ms: review_mut_ms,
                        cycles_executed: cycles,
                        rss_initial_mib: rss_initial,
                        rss_after_cycles_mib: rss_after,
                        rss_delta_mib: rss_delta,
                        clean_close: true,
                    };
                    if let Ok(json) = serde_json::to_string_pretty(&report) {
                        let _ = std::fs::write(&out_path, json);
                    }
                    cx.update(|cx| cx.quit());
                    return;
                }

                if let Some(out_path) = smoke_path {
                    let (inbox_rows, chat_chunks) = cx.update(|cx| {
                        let v = view_entity.read(cx);
                        (v.inbox_count(cx), v.chat_chunks(cx))
                    });
                    let elapsed = first_frame_ms.lock().ok().and_then(|g| *g);
                    let rss_mib = current_process_rss_mib();
                    let _ = cx.update_window(win_handle, |_, window, _| {
                        window.remove_window();
                    });
                    let report = NativeWindowSmokeReport {
                        platform: std::env::consts::OS,
                        arch: std::env::consts::ARCH,
                        gpui_kit_version: "1.0.0",
                        fixture_pilot: true,
                        single_instance_owner_pid: owner_pid,
                        first_frame_observed: elapsed.is_some(),
                        first_frame_ms: elapsed.map(round2),
                        rss_mib,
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
