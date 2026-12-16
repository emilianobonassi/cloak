//! Entry point for the Cloak GPUI Kit (`~1.0`, locked `1.0.0`) desktop shell.
//!
//! - Normal launch uses the stable OS user data directory (`cloak_core::storage::default_data_dir`)
//!   so `SingleInstanceLock` genuinely arbitrates single-instance ownership across launches.
//! - `--fixture-pilot` stays strictly isolated inside a temp directory (or explicit `--db-dir`).
//! - Second-instance activation handoff checks errors and exits non-zero on failure.
//! - `--perf-bench-json` separates pre-draw `inputAcceptedMs` from `postDrawPresentMs` (`null`
//!   when unmeasured) and yields real frames between transitions in the 20-cycle stability loop.

extern crate gpui_kit as gpui;

use cloak_core::sidecar_integrity::{
    locate_bundled_manifest, resolve_sidecar_path, verify_sidecar_before_spawn,
};
use cloak_core::storage::default_data_dir;
use cloak_desktop::{CloakSphere, WorkspaceWindow};
use cloak_desktop_service::{
    DesktopService, HostReadOnlyError, SingleInstanceLock, current_process_rss_mib,
    sample_process_memory_mib,
};
use cloak_ui_kit::CloakAssets;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAIN_WINDOW_MIN_W: f32 = 860.0;
const MAIN_WINDOW_MIN_H: f32 = 540.0;
const MAIN_WINDOW_DEFAULT_W: f32 = 1080.0;
const MAIN_WINDOW_DEFAULT_H: f32 = 680.0;
const WINDOW_FRAME_FILE: &str = "window-frame.json";
const MACOS_TITLEBAR_CHROME_H: f32 = 32.0;

static WINDOW_FRAME_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedWindowFrame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display_uuid: Option<String>,
}

impl PersistedWindowFrame {
    /// Captures the windowed origin + content size (matching `WindowOptions::window_bounds`
    /// `initWithContentRect:` on macOS and client bounds on Windows/Linux). Returns `None` while
    /// fullscreen or maximized so restore bounds are never clobbered.
    fn capture_windowed(window: &Window, cx: &App) -> Option<Self> {
        if window.is_fullscreen()
            || window.is_maximized()
            || !matches!(window.window_bounds(), WindowBounds::Windowed(_))
        {
            return None;
        }
        let origin = window.bounds().origin;
        let content = window.viewport_size();
        let display_uuid = window
            .display(cx)
            .and_then(|d| d.uuid().ok())
            .map(|u| u.to_string());
        let frame = Self {
            x: f32::from(origin.x),
            y: f32::from(origin.y),
            width: f32::from(content.width),
            height: f32::from(content.height),
            display_uuid,
        };
        frame.is_sane().then_some(frame)
    }

    fn is_sane(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= 200.0
            && self.height >= 200.0
    }
}

fn default_main_window_bounds(cx: &App) -> (Option<DisplayId>, WindowBounds) {
    (
        None,
        WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(MAIN_WINDOW_DEFAULT_W), px(MAIN_WINDOW_DEFAULT_H)),
            cx,
        )),
    )
}

fn rect_overlap_area(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> f32 {
    let x0 = a.0.max(b.0);
    let y0 = a.1.max(b.1);
    let x1 = (a.0 + a.2).min(b.0 + b.2);
    let y1 = (a.1 + a.3).min(b.1 + b.3);
    (x1 - x0).max(0.0) * (y1 - y0).max(0.0)
}

fn display_visible_rect(display: &dyn PlatformDisplay) -> Option<(f32, f32, f32, f32)> {
    let vis = display.visible_bounds();
    let (vx, vy, vw, vh) = (
        f32::from(vis.origin.x),
        f32::from(vis.origin.y),
        f32::from(vis.size.width),
        f32::from(vis.size.height),
    );
    (vx.is_finite()
        && vy.is_finite()
        && vw.is_finite()
        && vh.is_finite()
        && vw >= 200.0
        && vh >= 200.0)
        .then_some((vx, vy, vw, vh))
}

fn load_clamped_window_bounds(data_dir: &Path, cx: &App) -> (Option<DisplayId>, WindowBounds) {
    let path = data_dir.join(WINDOW_FRAME_FILE);
    let Ok(raw) = std::fs::read(&path) else {
        return default_main_window_bounds(cx);
    };
    let Ok(saved) = serde_json::from_slice::<PersistedWindowFrame>(&raw) else {
        return default_main_window_bounds(cx);
    };
    if !saved.is_sane() {
        return default_main_window_bounds(cx);
    }

    let displays = cx.displays();
    let saved_rect = (saved.x, saved.y, saved.width, saved.height);
    let target_display = if let Some(ref want_uuid) = saved.display_uuid {
        displays
            .iter()
            .find(|d| d.uuid().ok().map(|u| u.to_string()).as_deref() == Some(want_uuid.as_str()))
            .cloned()
    } else {
        cx.primary_display()
            .filter(|d| {
                display_visible_rect(d.as_ref())
                    .is_some_and(|r| rect_overlap_area(saved_rect, r) > 0.0)
            })
            .or_else(|| {
                displays
                    .iter()
                    .max_by(|a, b| {
                        let oa = display_visible_rect(a.as_ref())
                            .map_or(0.0, |r| rect_overlap_area(saved_rect, r));
                        let ob = display_visible_rect(b.as_ref())
                            .map_or(0.0, |r| rect_overlap_area(saved_rect, r));
                        oa.total_cmp(&ob)
                    })
                    .filter(|d| {
                        display_visible_rect(d.as_ref())
                            .is_some_and(|r| rect_overlap_area(saved_rect, r) > 0.0)
                    })
                    .cloned()
            })
    };
    let Some(display) = target_display else {
        return default_main_window_bounds(cx);
    };
    let Some((vx, vy, vw, vh)) = display_visible_rect(display.as_ref()) else {
        return default_main_window_bounds(cx);
    };
    if saved.display_uuid.is_some() && rect_overlap_area(saved_rect, (vx, vy, vw, vh)) <= 0.0 {
        return default_main_window_bounds(cx);
    }
    let chrome_h = if cfg!(target_os = "macos") {
        MACOS_TITLEBAR_CHROME_H
    } else {
        0.0
    };
    let max_content_h = (vh - chrome_h).max(MAIN_WINDOW_MIN_H).min(vh);
    let w = saved.width.max(MAIN_WINDOW_MIN_W).min(vw);
    let h = saved.height.max(MAIN_WINDOW_MIN_H).min(max_content_h);
    let outer_h = (h + chrome_h).min(vh);
    let max_x = (vx + vw - w).max(vx);
    let max_y = (vy + vh - outer_h).max(vy);
    let x = saved.x.clamp(vx, max_x);
    let y = saved.y.clamp(vy, max_y);
    (
        Some(display.id()),
        WindowBounds::Windowed(Bounds::new(point(px(x), px(y)), size(px(w), px(h)))),
    )
}

fn save_window_frame_atomic(data_dir: &Path, frame: &PersistedWindowFrame) -> bool {
    if !frame.is_sane() {
        return false;
    }
    let Ok(json) = serde_json::to_vec_pretty(frame) else {
        return false;
    };
    if std::fs::create_dir_all(data_dir).is_err() {
        return false;
    }
    let seq = WINDOW_FRAME_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let final_path = data_dir.join(WINDOW_FRAME_FILE);
    let tmp_path = data_dir.join(format!(
        "{WINDOW_FRAME_FILE}.tmp.{}.{seq}",
        std::process::id()
    ));
    let write_ok = std::fs::File::create(&tmp_path).and_then(|mut f| {
        f.write_all(&json)?;
        f.sync_all()
    });
    if write_ok.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
    }
    if std::fs::rename(&tmp_path, &final_path).is_err() {
        let _ = std::fs::remove_file(&final_path);
        if std::fs::rename(&tmp_path, &final_path).is_err() {
            let _ = std::fs::remove_file(&tmp_path);
            return false;
        }
    }
    true
}

fn persist_window_frame_if_changed(
    data_dir: &Path,
    frame: &PersistedWindowFrame,
    last_saved: &Mutex<Option<PersistedWindowFrame>>,
) {
    let Ok(mut guard) = last_saved.lock() else {
        return;
    };
    if guard.as_ref() == Some(frame) {
        return;
    }
    if save_window_frame_atomic(data_dir, frame) {
        *guard = Some(frame.clone());
    }
}

struct HeldInstanceLock(Arc<SingleInstanceLock>);

impl Global for HeldInstanceLock {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeWindowSmokeReport {
    platform: &'static str,
    arch: &'static str,
    gpui_kit_version: &'static str,
    fixture_pilot: bool,
    single_instance_owner_pid: u32,
    first_render_entry_observed: bool,
    first_render_entry_ms: Option<f64>,
    phys_footprint_mib: Option<f64>,
    rss_mib: Option<f64>,
    inbox_rows: usize,
    chat_chunks_emitted: u64,
    clean_close: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NativePerfBenchReport {
    platform: &'static str,
    arch: &'static str,
    gpui_kit_version: &'static str,
    focus_withheld_control: bool,
    window_was_active: bool,
    first_render_entry_ms: Option<f64>,
    usable_composer_char_observed: bool,
    input_accepted_ms: Option<f64>,
    post_draw_present_ms: Option<f64>,
    usable_composer_ready_ms: Option<f64>,
    sphere_switches_ms: BTreeMap<String, Option<f64>>,
    sphere_switches_post_draw_ms: BTreeMap<String, Option<f64>>,
    chat_stream_40steps_avg_ms: f64,
    chat_stream_40steps_max_ms: f64,
    review_open_p1_ms: f64,
    review_mutate_rev8_ms: f64,
    cycles_executed: u32,
    cycles_frames_rendered: u32,
    phys_footprint_initial_mib: Option<f64>,
    phys_footprint_after_cycles_mib: Option<f64>,
    phys_footprint_delta_mib: Option<f64>,
    rss_initial_mib: Option<f64>,
    rss_after_cycles_mib: Option<f64>,
    rss_delta_mib: Option<f64>,
    clean_close: bool,
}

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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BundledHelperStatus {
    name: &'static str,
    discoverable: bool,
    path: Option<String>,
    manifest_verified: bool,
    verify_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BundleProbeReport {
    platform: &'static str,
    arch: &'static str,
    release_build: bool,
    channel: &'static str,
    executable: Option<String>,
    bundle_id: Option<String>,
    display_name: Option<String>,
    default_data_dir: String,
    app_icon_exists: bool,
    app_icon_path: Option<String>,
    manifest_path: Option<String>,
    helpers: Vec<BundledHelperStatus>,
}

struct BundleContext {
    bundle_id: Option<String>,
    display_name: Option<String>,
    bundle_dir_name: Option<String>,
    manifest_channel: Option<String>,
    exe_dir_is_dev: bool,
    helpers_dir: Option<PathBuf>,
    app_icon_path: Option<PathBuf>,
}

fn plist_string_value(xml: &str, key: &str) -> Option<String> {
    let tag = format!("<key>{key}</key>");
    let after_key = xml.split_once(&tag)?.1;
    let trimmed = after_key.trim_start();
    let rest = trimmed.strip_prefix("<string>")?;
    let val = rest.split_once("</string>")?.0.trim();
    (!val.is_empty()).then(|| val.to_owned())
}

fn manifest_channel_value(exe: Option<&Path>) -> Option<String> {
    let path = locate_bundled_manifest(exe)?;
    let raw = std::fs::read(&path).ok()?;
    let parsed: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    parsed
        .get("channel")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn is_cloak_url(arg: &str) -> bool {
    arg.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("cloak://"))
        || arg
            .get(..12)
            .is_some_and(|p| p.eq_ignore_ascii_case("cloak-dev://"))
}

fn detect_bundle_context(exe: Option<&Path>) -> BundleContext {
    let manifest_channel = manifest_channel_value(exe);
    let empty = BundleContext {
        bundle_id: None,
        display_name: None,
        bundle_dir_name: None,
        manifest_channel: manifest_channel.clone(),
        exe_dir_is_dev: false,
        helpers_dir: None,
        app_icon_path: None,
    };
    let Some(exe_dir) = exe.and_then(Path::parent) else {
        return empty;
    };
    let exe_dir_is_dev = exe_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().contains("cloak dev"));
    if cfg!(target_os = "macos")
        && exe_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
        && let Some(contents) = exe_dir.parent()
    {
        let bundle_dir_name = contents
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(ToOwned::to_owned);
        let plist_path = contents.join("Info.plist");
        if plist_path.is_file() {
            let xml = std::fs::read_to_string(&plist_path).unwrap_or_default();
            let bundle_id = plist_string_value(&xml, "CFBundleIdentifier");
            let display_name = plist_string_value(&xml, "CFBundleDisplayName")
                .or_else(|| plist_string_value(&xml, "CFBundleName"));
            let helpers = contents.join("Helpers");
            let icon = contents.join("Resources").join("AppIcon.icns");
            return BundleContext {
                bundle_id,
                display_name,
                bundle_dir_name,
                manifest_channel,
                exe_dir_is_dev,
                helpers_dir: helpers.is_dir().then_some(helpers),
                app_icon_path: icon.is_file().then_some(icon),
            };
        }
        return BundleContext {
            bundle_dir_name,
            exe_dir_is_dev,
            ..empty
        };
    }
    let helpers_dir = ["binaries", "helpers", "../lib/regents-cloak"]
        .into_iter()
        .map(|rel| exe_dir.join(rel))
        .find(|dir| dir.is_dir());
    BundleContext {
        exe_dir_is_dev,
        helpers_dir,
        ..empty
    }
}

impl BundleContext {
    fn bundled_helper(&self, unix_name: &str) -> Option<PathBuf> {
        let dir = self.helpers_dir.as_ref()?;
        let bin_name = if cfg!(windows) {
            format!("{unix_name}.exe")
        } else {
            unix_name.to_owned()
        };
        let path = dir.join(bin_name);
        path.is_file().then_some(path)
    }

    fn dev_letter_from_bundle_name(&self) -> Option<char> {
        let raw = self.bundle_dir_name.as_deref()?;
        let stripped = raw.strip_suffix(".app").unwrap_or(raw);
        let rest = stripped.strip_prefix("Cloak Dev ")?.trim();
        let bytes = rest.as_bytes();
        (bytes.len() == 1 && bytes[0].is_ascii_alphabetic())
            .then(|| (bytes[0] as char).to_ascii_uppercase())
    }

    fn is_dev_channel(&self) -> bool {
        if let Some(id) = self.bundle_id.as_deref()
            && (id == "sh.regents.cloak.dev" || id.starts_with("sh.regents.cloak.dev."))
        {
            return true;
        }
        if self
            .bundle_dir_name
            .as_deref()
            .is_some_and(|n| n.starts_with("Cloak Dev"))
        {
            return true;
        }
        if self
            .manifest_channel
            .as_deref()
            .is_some_and(|ch| ch.eq_ignore_ascii_case("dev"))
        {
            return true;
        }
        if self.exe_dir_is_dev {
            return true;
        }
        std::env::var("CLOAK_CHANNEL")
            .ok()
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("dev"))
    }

    fn default_data_dir_for_bundle(&self) -> PathBuf {
        let prod = default_data_dir();
        if !self.is_dev_channel() {
            return prod;
        }
        let dev_folder = if cfg!(target_os = "macos") {
            let letter = self
                .bundle_id
                .as_deref()
                .and_then(|id| id.strip_prefix("sh.regents.cloak.dev."))
                .map(str::trim)
                .filter(|t| t.len() == 1 && t.as_bytes()[0].is_ascii_alphabetic())
                .map(|t| t.as_bytes()[0].to_ascii_uppercase() as char)
                .or_else(|| self.dev_letter_from_bundle_name());
            match letter {
                Some(ch) => format!("Regents Cloak GPUI Dev {ch}"),
                None => "Regents Cloak GPUI Dev".to_owned(),
            }
        } else if cfg!(windows) {
            "CloakDev".to_owned()
        } else {
            "regents-cloak-dev".to_owned()
        };
        prod.parent()
            .map(|parent| parent.join(dev_folder))
            .unwrap_or(prod)
    }

    fn window_title(&self, fixture_pilot: bool) -> String {
        if fixture_pilot {
            "Cloak GPUI Desktop (Offline Fixture)".to_owned()
        } else {
            self.display_name
                .clone()
                .unwrap_or_else(|| "Regents Cloak".to_owned())
        }
    }

    fn propagate_bundled_helper_env(&self) {
        let set_if_unset = |var: &str, path: &Path| {
            if std::env::var_os(var).is_none() {
                // SAFETY: called once at process startup before spawning any threads or runtimes.
                unsafe { std::env::set_var(var, path) };
            }
        };
        if let Some(dictate) = self.bundled_helper("cloak-dictate")
            && verify_sidecar_before_spawn(&dictate).is_ok()
        {
            set_if_unset("CLOAK_DICTATION_BIN", &dictate);
        }
        if cfg!(debug_assertions) {
            if let Some(agent) = self.bundled_helper("cloak-agent") {
                set_if_unset("CLOAK_AGENT_WORKER_BIN", &agent);
            }
            if let Some(share) = self.bundled_helper("cloak-share-worker") {
                set_if_unset("CLOAK_SHARE_WORKER_BIN", &share);
            }
        }
    }

    fn build_probe_report(&self, exe: Option<&Path>) -> BundleProbeReport {
        let agent_dirs: &[&str] = if cfg!(target_os = "macos") {
            &["../Helpers", "Helpers", "agent-worker", "binaries", "."]
        } else if cfg!(windows) {
            &["binaries", "Helpers", "agent-worker", "."]
        } else {
            &[
                "../lib/regents-cloak",
                "../lib/Regents Cloak",
                "helpers",
                ".",
            ]
        };
        let share_dirs: &[&str] = if cfg!(target_os = "macos") {
            &["../Helpers", "."]
        } else if cfg!(windows) {
            &["binaries", ".", "helpers"]
        } else {
            &[".", "helpers"]
        };
        let dictate_dirs: &[&str] = if cfg!(target_os = "macos") {
            &["../Helpers", "."]
        } else if cfg!(windows) {
            &["binaries", "helpers", "."]
        } else {
            &["../lib/regents-cloak", "helpers", "."]
        };
        let handoff_dirs: &[&str] = if cfg!(target_os = "macos") {
            &[".", "../Helpers", "Helpers", "binaries"]
        } else if cfg!(windows) {
            &["binaries", ".", "helpers"]
        } else {
            &[
                "../lib/regents-cloak",
                "../lib/Regents Cloak",
                "helpers",
                ".",
            ]
        };
        let web_dirs: &[&str] = if cfg!(target_os = "macos") {
            &[
                "../Resources/web-tools",
                "../Helpers/web-tools",
                "../Helpers",
                "web-tools",
                ".",
            ]
        } else if cfg!(windows) {
            &["web-tools", "binaries", "helpers", "."]
        } else {
            &[
                "../lib/regents-cloak/web-tools",
                "../lib/Regents Cloak/web-tools",
                "../lib/regents-cloak",
                "web-tools",
                "helpers",
                ".",
            ]
        };
        let probe_one = |name: &'static str, install_dirs: &[&str]| -> BundledHelperStatus {
            let win_name = format!("{name}.exe");
            let names: [&str; 1] = [if cfg!(windows) { &win_name } else { name }];
            let resolved = resolve_sidecar_path(
                exe,
                None,
                None,
                None,
                &names,
                install_dirs,
                &[],
                false,
                !cfg!(debug_assertions),
            );
            match resolved {
                Some(path) => match verify_sidecar_before_spawn(&path) {
                    Ok(()) => BundledHelperStatus {
                        name,
                        discoverable: true,
                        path: Some(path.display().to_string()),
                        manifest_verified: true,
                        verify_error: None,
                    },
                    Err(err) => BundledHelperStatus {
                        name,
                        discoverable: true,
                        path: Some(path.display().to_string()),
                        manifest_verified: false,
                        verify_error: Some(err.to_string()),
                    },
                },
                None => BundledHelperStatus {
                    name,
                    discoverable: false,
                    path: None,
                    manifest_verified: false,
                    verify_error: None,
                },
            }
        };
        let manifest_path = locate_bundled_manifest(exe).map(|p| p.display().to_string());
        BundleProbeReport {
            platform: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            release_build: !cfg!(debug_assertions),
            channel: if self.is_dev_channel() { "dev" } else { "prod" },
            executable: exe.map(|p| p.display().to_string()),
            bundle_id: self.bundle_id.clone(),
            display_name: self.display_name.clone(),
            default_data_dir: self.default_data_dir_for_bundle().display().to_string(),
            app_icon_exists: self.app_icon_path.is_some(),
            app_icon_path: self.app_icon_path.as_ref().map(|p| p.display().to_string()),
            manifest_path,
            helpers: vec![
                probe_one("cloak-agent", agent_dirs),
                probe_one("cloak-share-worker", share_dirs),
                probe_one("cloak-dictate", dictate_dirs),
                probe_one("cloak-handoff", handoff_dirs),
                probe_one("cloak-web", web_dirs),
            ],
        }
    }
}

fn round2(val: f64) -> f64 {
    (val * 100.0).round() / 100.0
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

/// Awaits one real painted frame callback on `win_handle`. Returns `true` if a frame fired.
async fn await_one_frame(win_handle: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    let (tx, rx) = smol::channel::bounded::<()>(1);
    let ok = cx.update_window(win_handle, |_, window, _| {
        window.on_next_frame(move |_, _| {
            let _ = tx.try_send(());
        });
        window.refresh();
    });
    if ok.is_err() {
        return false;
    }
    smol::future::or(async move { rx.recv().await.is_ok() }, async move {
        smol::Timer::after(Duration::from_millis(400)).await;
        false
    })
    .await
}

/// Measures pre-draw frame entry (`input_accepted_ms`) AND chains a second `on_next_frame` after
/// draw completes (`post_draw_present_ms`), returning `None` for any phase that did not fire.
async fn measure_input_and_post_draw(
    win_handle: AnyWindowHandle,
    cx: &mut AsyncApp,
    origin: Instant,
) -> (Option<f64>, Option<f64>) {
    let (pre_tx, pre_rx) = smol::channel::bounded::<f64>(1);
    let (post_tx, post_rx) = smol::channel::bounded::<f64>(1);
    let _ = cx.update_window(win_handle, |_, window, _| {
        window.on_next_frame(move |window, _| {
            let _ = pre_tx.try_send(origin.elapsed().as_secs_f64() * 1000.0);
            window.on_next_frame(move |_, _| {
                let _ = post_tx.try_send(origin.elapsed().as_secs_f64() * 1000.0);
            });
            window.refresh();
        });
        window.refresh();
    });
    let deadline = Instant::now() + Duration::from_millis(500);
    let pre_ms = smol::future::or(async { pre_rx.recv().await.ok().map(round2) }, async {
        smol::Timer::after(deadline.saturating_duration_since(Instant::now())).await;
        None
    })
    .await;
    let post_ms = smol::future::or(async { post_rx.recv().await.ok().map(round2) }, async {
        smol::Timer::after(deadline.saturating_duration_since(Instant::now())).await;
        None
    })
    .await;
    (pre_ms, post_ms)
}

fn main() {
    let process_start = Instant::now();
    let current_exe = std::env::current_exe().ok();
    let bundle = detect_bundle_context(current_exe.as_deref());
    bundle.propagate_bundled_helper_env();

    let args: Vec<String> = std::env::args().collect();
    if let Some(probe_target) = flag_value(&args, "--bundle-probe-json") {
        let report = bundle.build_probe_report(current_exe.as_deref());
        match serde_json::to_string_pretty(&report) {
            Ok(json) => {
                if probe_target == "-" {
                    println!("{json}");
                } else if let Err(err) = std::fs::write(&probe_target, json) {
                    eprintln!("cloak-desktop: failed writing bundle probe JSON: {err}");
                    std::process::exit(1);
                }
                std::process::exit(0);
            }
            Err(err) => {
                eprintln!("cloak-desktop: failed serializing bundle probe JSON: {err}");
                std::process::exit(1);
            }
        }
    }

    let fixture_pilot = args.iter().any(|a| a == "--fixture-pilot");
    let explicit_db_dir = flag_value(&args, "--db-dir")
        .or_else(|| flag_value(&args, "--data-dir"))
        .map(PathBuf::from);
    let readonly_host_dir = flag_value(&args, "--readonly-host-dir").map(PathBuf::from);
    let open_url = flag_value(&args, "--open-url")
        .or_else(|| args.iter().skip(1).find(|a| is_cloak_url(a)).cloned());
    let smoke_json_path = flag_value(&args, "--smoke-window-json").map(PathBuf::from);
    let perf_bench_path = flag_value(&args, "--perf-bench-json").map(PathBuf::from);
    let wait_activation_path = flag_value(&args, "--wait-for-activation-json").map(PathBuf::from);
    let bench_withhold_focus = args.iter().any(|a| a == "--bench-withhold-focus");

    let db_dir = explicit_db_dir.unwrap_or_else(|| {
        if fixture_pilot {
            std::env::temp_dir().join(format!("cloak-gpui-pilot-{}", std::process::id()))
        } else {
            bundle.default_data_dir_for_bundle()
        }
    });

    let instance_lock = match SingleInstanceLock::acquire(&db_dir) {
        Ok(lock) => Arc::new(lock),
        Err(HostReadOnlyError::AlreadyRunning { owner_pid }) => {
            match SingleInstanceLock::post_activation_signal(&db_dir, open_url, None) {
                Ok(()) => {
                    eprintln!(
                        "cloak-desktop: active instance already owns {} (pid {:?}); activation signal queued.",
                        db_dir.display(),
                        owner_pid
                    );
                    std::process::exit(0);
                }
                Err(err) => {
                    eprintln!(
                        "cloak-desktop: active instance owns {} (pid {:?}), but activation handoff failed: {err}",
                        db_dir.display(),
                        owner_pid
                    );
                    std::process::exit(1);
                }
            }
        }
        Err(err) => {
            eprintln!("cloak-desktop: failed to acquire single-instance lock: {err}");
            std::process::exit(1);
        }
    };

    let service = if fixture_pilot {
        match DesktopService::open_fixture_pilot(&db_dir) {
            Ok(svc) => svc,
            Err(cloak_desktop_service::ServiceError::FixtureDisabled) => {
                eprintln!(
                    "cloak-desktop: --fixture-pilot is disabled in this build (compile with --features fixture-pilot)."
                );
                std::process::exit(2);
            }
            Err(err) => {
                eprintln!("cloak-desktop: failed to open isolated fixture service: {err}");
                std::process::exit(1);
            }
        }
    } else {
        let host_dir = readonly_host_dir.as_deref().or(Some(db_dir.as_path()));
        match DesktopService::open_production(&db_dir, host_dir) {
            Ok(svc) => svc,
            Err(err) => {
                eprintln!(
                    "cloak-desktop: failed to open desktop service in {}: {err}",
                    db_dir.display()
                );
                std::process::exit(1);
            }
        }
    };
    if fixture_pilot
        && let Some(ref host_dir) = readonly_host_dir
        && let Err(err) = service.attach_readonly_host_dir(host_dir)
    {
        eprintln!("cloak-desktop: read-only host inspection warning: {err}");
    }
    if let Err(err) = service.attach_instance_lock(Arc::clone(&instance_lock)) {
        eprintln!("cloak-desktop: failed to start owner-only activation IPC listener: {err}");
    }

    let first_frame_ms = Arc::new(Mutex::new(None::<f64>));
    let first_frame_slot = Arc::clone(&first_frame_ms);
    let window_title = bundle.window_title(fixture_pilot);
    let (open_url_tx, open_url_rx) = smol::channel::unbounded::<String>();
    let app = gpui_kit::application().with_assets(CloakAssets);
    app.on_open_urls(move |urls| {
        for url in urls {
            let _ = open_url_tx.try_send(url);
        }
    });

    let persist_window_frame = !fixture_pilot
        && smoke_json_path.is_none()
        && perf_bench_path.is_none()
        && wait_activation_path.is_none();
    let frame_data_dir = db_dir.clone();

    app.run(move |cx| {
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
        let (initial_display_id, initial_bounds) = if persist_window_frame {
            load_clamped_window_bounds(&frame_data_dir, cx)
        } else {
            default_main_window_bounds(cx)
        };
        let frame_dir_for_win = frame_data_dir.clone();

        let open_task = gpui_kit::open_window(
            WindowOptions {
                display_id: initial_display_id,
                window_bounds: Some(initial_bounds),
                window_min_size: Some(size(px(MAIN_WINDOW_MIN_W), px(MAIN_WINDOW_MIN_H))),
                titlebar: Some(TitlebarOptions {
                    title: Some(window_title.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            cx,
            move |window, cx| {
                let slot = Arc::clone(&frame_slot);
                let win_lock = Arc::clone(&lock_for_win);
                let entity = cx.new(|cx| {
                    WorkspaceWindow::new_with_first_frame_probe(
                        svc_for_win,
                        if fixture_pilot {
                            "main-pilot-window"
                        } else {
                            "main-cloak-window"
                        },
                        Some((process_start, slot)),
                        Some(win_lock),
                        window,
                        cx,
                    )
                });
                if persist_window_frame {
                    let latest_frame = Arc::new(Mutex::new(
                        PersistedWindowFrame::capture_windowed(window, cx),
                    ));
                    let last_saved = Arc::new(Mutex::new(None::<PersistedWindowFrame>));
                    let save_seq = Arc::new(AtomicU64::new(0));
                    let dir_obs = frame_dir_for_win.clone();
                    let latest_obs = Arc::clone(&latest_frame);
                    let saved_obs = Arc::clone(&last_saved);
                    let seq_obs = Arc::clone(&save_seq);
                    entity.update(cx, |_, cx| {
                        cx.observe_window_bounds(window, move |_, window, cx| {
                            if let Some(frame) = PersistedWindowFrame::capture_windowed(window, cx)
                            {
                                if let Ok(mut g) = latest_obs.lock() {
                                    *g = Some(frame.clone());
                                }
                                let my_seq = seq_obs.fetch_add(1, Ordering::SeqCst) + 1;
                                let dir_t = dir_obs.clone();
                                let saved_t = Arc::clone(&saved_obs);
                                let seq_t = Arc::clone(&seq_obs);
                                cx.background_executor()
                                    .spawn(async move {
                                        smol::Timer::after(Duration::from_millis(300)).await;
                                        if seq_t.load(Ordering::SeqCst) != my_seq {
                                            return;
                                        }
                                        persist_window_frame_if_changed(&dir_t, &frame, &saved_t);
                                    })
                                    .detach();
                            }
                        })
                        .detach();
                    });
                    let dir_close = frame_dir_for_win.clone();
                    let saved_close = Arc::clone(&last_saved);
                    let latest_close = Arc::clone(&latest_frame);
                    let seq_close = Arc::clone(&save_seq);
                    window.on_window_should_close(cx, move |window, cx| {
                        seq_close.fetch_add(1, Ordering::SeqCst);
                        let frame = PersistedWindowFrame::capture_windowed(window, cx)
                            .or_else(|| latest_close.lock().ok().and_then(|g| g.clone()));
                        if let Some(frame) = frame {
                            persist_window_frame_if_changed(&dir_close, &frame, &saved_close);
                        }
                        true
                    });
                    let latest_settled = Arc::clone(&latest_frame);
                    window.on_next_frame(move |window, cx| {
                        if let Some(frame) = PersistedWindowFrame::capture_windowed(window, cx)
                            && let Ok(mut g) = latest_settled.lock()
                        {
                            *g = Some(frame);
                        }
                    });
                    let dir_quit = frame_dir_for_win.clone();
                    let latest_quit = Arc::clone(&latest_frame);
                    let saved_quit = Arc::clone(&last_saved);
                    let seq_quit = Arc::clone(&save_seq);
                    cx.on_app_quit(move |_| {
                        seq_quit.fetch_add(1, Ordering::SeqCst);
                        if let Some(frame) = latest_quit.lock().ok().and_then(|g| g.clone()) {
                            persist_window_frame_if_changed(&dir_quit, &frame, &saved_quit);
                        }
                        async {}
                    })
                    .detach();
                    let win_id = window.window_handle().window_id();
                    let dir_closed = frame_dir_for_win.clone();
                    cx.on_window_closed(move |_, closed_id| {
                        if closed_id == win_id {
                            save_seq.fetch_add(1, Ordering::SeqCst);
                            if let Some(frame) = latest_frame.lock().ok().and_then(|g| g.clone()) {
                                persist_window_frame_if_changed(&dir_closed, &frame, &last_saved);
                            }
                        }
                    })
                    .detach();
                }
                entity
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
            let url_view = view_entity.clone();
            cx.spawn(async move |cx| {
                while let Ok(url) = open_url_rx.recv().await {
                    cx.update(|cx| cx.activate(true));
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        window.activate_window();
                        url_view.update(cx, |view, cx| {
                            let _ = view.apply_deep_link(&url, window, cx);
                        });
                    });
                }
            })
            .detach();

            if smoke_path.is_some() || bench_path.is_some() || activation_path.is_some() {
                for _ in 0..80 {
                    smol::Timer::after(Duration::from_millis(25)).await;
                    if first_frame_ms.lock().ok().and_then(|g| *g).is_some() {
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
                cx.update(|cx| cx.activate(true));
                let mut window_was_active = false;
                let _ = cx.update_window(win_handle, |_, window, cx| {
                    window.activate_window();
                    window_was_active = window.is_window_active();
                    view_entity.update(cx, |view, cx| {
                        view.select_sphere(CloakSphere::Chat, window, cx);
                        if !bench_withhold_focus {
                            let inp = view.chat_input_entity();
                            let fh = inp.focus_handle(cx);
                            window.focus(&fh, cx);
                        }
                    });
                    window.refresh();
                });
                let _ = await_one_frame(win_handle, cx).await;

                let _ = cx.update_window(win_handle, |_, window, cx| {
                    if let Ok(ks) = Keystroke::parse("k") {
                        let _ = window.dispatch_keystroke(ks, cx);
                    }
                });
                let (raw_input_ms, raw_post_draw_ms) =
                    measure_input_and_post_draw(win_handle, cx, process_start).await;
                let char_observed =
                    cx.update(|cx| view_entity.read(cx).chat_input_value(cx).contains('k'));
                let input_accepted_ms = if char_observed { raw_input_ms } else { None };
                let post_draw_present_ms = if char_observed {
                    raw_post_draw_ms
                } else {
                    None
                };
                if char_observed {
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        let inp = view_entity.read(cx).chat_input_entity();
                        inp.update(cx, |st, cx| st.set_value("", window, cx));
                    });
                }

                let mem_initial = sample_process_memory_mib();
                let mut sphere_switches = BTreeMap::new();
                let mut sphere_switches_post_draw = BTreeMap::new();
                for sphere in CloakSphere::ALL {
                    let t0 = Instant::now();
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity.update(cx, |view, cx| {
                            view.select_sphere(*sphere, window, cx);
                        });
                    });
                    let (pre_ms, post_ms) = measure_input_and_post_draw(win_handle, cx, t0).await;
                    sphere_switches.insert(sphere.id().to_owned(), pre_ms);
                    sphere_switches_post_draw.insert(sphere.id().to_owned(), post_ms);
                }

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

                // 20 open/switch/close stability cycles yielding a real frame per transition.
                let cycles = 20u32;
                let mut cycles_frames_rendered = 0u32;
                for _ in 0..cycles {
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity
                            .update(cx, |v, cx| v.select_sphere(CloakSphere::Local, window, cx));
                    });
                    if await_one_frame(win_handle, cx).await {
                        cycles_frames_rendered += 1;
                    }
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity
                            .update(cx, |v, cx| v.select_sphere(CloakSphere::Apps, window, cx));
                    });
                    if await_one_frame(win_handle, cx).await {
                        cycles_frames_rendered += 1;
                    }
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity.update(cx, |v, cx| v.open_proposal_review("p3", window, cx));
                    });
                    if await_one_frame(win_handle, cx).await {
                        cycles_frames_rendered += 1;
                    }
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity.update(cx, |v, cx| v.close_review(window, cx));
                    });
                    if await_one_frame(win_handle, cx).await {
                        cycles_frames_rendered += 1;
                    }
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        view_entity
                            .update(cx, |v, cx| v.select_sphere(CloakSphere::Chat, window, cx));
                    });
                    if await_one_frame(win_handle, cx).await {
                        cycles_frames_rendered += 1;
                    }
                }
                smol::Timer::after(Duration::from_millis(50)).await;
                let mem_after = sample_process_memory_mib();
                let rss_delta = match (mem_initial.rss_mib, mem_after.rss_mib) {
                    (Some(a), Some(b)) => Some(round2(b - a)),
                    _ => None,
                };
                let phys_delta =
                    match (mem_initial.phys_footprint_mib, mem_after.phys_footprint_mib) {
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
                    focus_withheld_control: bench_withhold_focus,
                    window_was_active,
                    first_render_entry_ms: elapsed.map(round2),
                    usable_composer_char_observed: char_observed,
                    input_accepted_ms,
                    post_draw_present_ms,
                    usable_composer_ready_ms: post_draw_present_ms,
                    sphere_switches_ms: sphere_switches,
                    sphere_switches_post_draw_ms: sphere_switches_post_draw,
                    chat_stream_40steps_avg_ms: round2(total_stream_ms / 40.0),
                    chat_stream_40steps_max_ms: round2(max_stream_ms),
                    review_open_p1_ms: review_open_ms,
                    review_mutate_rev8_ms: review_mut_ms,
                    cycles_executed: cycles,
                    cycles_frames_rendered,
                    phys_footprint_initial_mib: mem_initial.phys_footprint_mib,
                    phys_footprint_after_cycles_mib: mem_after.phys_footprint_mib,
                    phys_footprint_delta_mib: phys_delta,
                    rss_initial_mib: mem_initial.rss_mib,
                    rss_after_cycles_mib: mem_after.rss_mib,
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
                let mem = sample_process_memory_mib();
                let rss_mib = mem.rss_mib.or_else(current_process_rss_mib);
                let _ = cx.update_window(win_handle, |_, window, _| {
                    window.remove_window();
                });
                let report = NativeWindowSmokeReport {
                    platform: std::env::consts::OS,
                    arch: std::env::consts::ARCH,
                    gpui_kit_version: "1.0.0",
                    fixture_pilot,
                    single_instance_owner_pid: owner_pid,
                    first_render_entry_observed: elapsed.is_some(),
                    first_render_entry_ms: elapsed.map(round2),
                    phys_footprint_mib: mem.phys_footprint_mib,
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
