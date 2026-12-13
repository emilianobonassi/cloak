//! Local-only Clipboard Secret Guard + sequence-number/hash-guarded secret auto-clear.
//! Polls local clipboard every 1,200 ms when opted in, ignores concealed copies,
//! never logs or stores secret text, and provides `AutoClearClipboard` for timed secret copies.

use std::{sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::Duration};
use cloak_core::PrivacyShield;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use crate::{AppError, CloakRuntime, session_log};

pub const EVENT_CLIPBOARD_SECRET: &str = "cloak://clipboard-secret-detected";
const MIN_CLIPBOARD_BYTES: usize = 12;
const MAX_CLIPBOARD_BYTES: usize = 262_144;

fn clipboard_failed<E: std::fmt::Debug>(what: &'static str) -> impl Fn(E) -> AppError {
    move |error| { session_log::note("clipboard", format!("could not {what}: {error:?}")); AppError::Runtime(format!("Cloak couldn't {what}. Try again.")) }
}

camel_struct!(pub struct ClipboardSecretAlertDto { pub kinds: Vec<String> });
camel_struct!(pub struct ClipboardScrubResultDto { pub scrubbed_count: usize });

#[derive(Default)] pub struct ClipboardGuardState { last_hash: Mutex<Option<[u8; 32]>>, key_clipboard: Mutex<Option<Arc<AutoClearClipboard>>> }
impl ClipboardGuardState {
    fn hash_text(text: &str) -> [u8; 32] { Sha256::digest(text.as_bytes()).into() }
    pub fn mark_seen(&self, text: &str) { if let Ok(mut g) = self.last_hash.lock() { *g = Some(Self::hash_text(text)); } }
    pub fn clear_seen(&self) { if let Ok(mut g) = self.last_hash.lock() { *g = None; } }
    fn is_new(&self, text: &str) -> bool {
        let hash = Self::hash_text(text);
        self.last_hash.lock().is_ok_and(|mut g| if *g == Some(hash) { false } else { *g = Some(hash); true })
    }
    fn shared_key_clipboard(self: &Arc<Self>, app: &AppHandle) -> Arc<AutoClearClipboard> {
        let mut g = self.key_clipboard.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(g.get_or_insert_with(|| Arc::new(AutoClearClipboard::new(Arc::new(SystemClipboardBacking::with_guard(app.clone(), Arc::clone(self))), Duration::from_secs(60)))))
    }
}

pub fn detect_clipboard_secret_kinds(text: &str) -> Vec<String> {
    if !(MIN_CLIPBOARD_BYTES..=MAX_CLIPBOARD_BYTES).contains(&text.len()) { return Vec::new(); }
    let mut kinds: Vec<String> = PrivacyShield::detect_secrets(text).into_iter().map(|f| f.kind).collect();
    kinds.sort(); kinds.dedup();
    kinds
}

#[cfg(windows)] fn clipboard_is_concealed() -> bool {
    use windows_sys::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
    let name = crate::platform_io::win_registry::wide("ExcludeClipboardContentFromMonitorProcessing");
    unsafe { let fmt = RegisterClipboardFormatW(name.as_ptr()); fmt != 0 && IsClipboardFormatAvailable(fmt) != 0 }
}
#[cfg(not(windows))] fn clipboard_is_concealed() -> bool { false }
#[cfg(windows)] fn clipboard_change_count() -> u32 { unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() } }
#[cfg(windows)] fn write_text_raw(_app: &AppHandle, text: String, sensitive: bool) -> Result<(), String> {
    use arboard::SetExtWindows;
    arboard::Clipboard::new().and_then(|mut cb| if sensitive { cb.set().exclude_from_monitoring().text(text) } else { cb.set_text(text) }).map_err(|e| e.to_string())
}
#[cfg(target_os = "linux")]
static LINUX_CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
#[cfg(target_os = "linux")]
fn write_text_raw(app: &AppHandle, text: String, sensitive: bool) -> Result<(), String> {
    use arboard::SetExtLinux;
    // Hold the arboard Clipboard handle alive so X11/Wayland selection ownership persists until cleared.
    let res = LINUX_CLIPBOARD.lock().map_err(|_| arboard::Error::Unknown { description: "clipboard lock poisoned".into() }).and_then(|mut slot| {
        if slot.is_none() { *slot = Some(arboard::Clipboard::new()?); }
        let set_res = {
            let cb = slot.as_mut().expect("clipboard initialized");
            if sensitive { cb.set().exclude_from_history().text(text.clone()) } else { cb.set_text(text.clone()) }
        };
        if set_res.is_err() { *slot = None; }
        set_res
    });
    res.or_else(|_| app.clipboard().write_text(text).map_err(|e| e.to_string()))
}
#[cfg(target_os = "linux")]
fn clear_linux_clipboard_holder() {
    if let Ok(mut slot) = LINUX_CLIPBOARD.lock() && let Some(mut cb) = slot.take() { let _ = cb.clear(); }
}
#[cfg(not(any(windows, target_os = "linux")))] fn write_text_raw(app: &AppHandle, text: String, _sensitive: bool) -> Result<(), String> { app.clipboard().write_text(text).map_err(|e| e.to_string()) }
#[cfg(not(windows))] fn hash_marker(text: &str) -> u64 {
    let d = ClipboardGuardState::hash_text(text); u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}
#[cfg(test)] fn should_clear_clipboard_by_hash(current_text: Option<&str>, expected_hash: [u8; 32]) -> bool {
    current_text.is_some_and(|text| ClipboardGuardState::hash_text(text) == expected_hash)
}

// Shared Auto-Clear Clipboard Backing (used by Shielded Wallet & tests)
pub trait ClipboardBacking: Send + Sync {
    fn write_secret(&self, text: &str, sensitive: bool) -> Result<u64, String>;
    fn current_marker(&self) -> u64;
    fn clear(&self) -> Result<(), String>;
}
pub struct SystemClipboardBacking { app: AppHandle, guard_state: Option<Arc<ClipboardGuardState>> }
impl SystemClipboardBacking {
    pub fn with_guard(app: AppHandle, guard_state: Arc<ClipboardGuardState>) -> Self { Self { app, guard_state: Some(guard_state) } }
}
impl ClipboardBacking for SystemClipboardBacking {
    fn write_secret(&self, text: &str, sensitive: bool) -> Result<u64, String> {
        if let Some(g) = &self.guard_state { g.mark_seen(text); }
        write_text_raw(&self.app, text.to_string(), sensitive)?;
        #[cfg(windows)] { Ok(u64::from(clipboard_change_count())) }
        #[cfg(not(windows))] { Ok(hash_marker(text)) }
    }
    fn current_marker(&self) -> u64 {
        #[cfg(windows)] { u64::from(clipboard_change_count()) }
        #[cfg(target_os = "linux")]
        {
            self.app.clipboard().read_text().ok()
                .or_else(|| LINUX_CLIPBOARD.lock().ok().and_then(|mut s| s.as_mut().and_then(|cb| cb.get_text().ok())))
                .map(|t| hash_marker(&t)).unwrap_or(0)
        }
        #[cfg(not(any(windows, target_os = "linux")))] { self.app.clipboard().read_text().map(|t| hash_marker(&t)).unwrap_or(0) }
    }
    fn clear(&self) -> Result<(), String> {
        if let Some(g) = &self.guard_state { g.mark_seen(""); }
        #[cfg(target_os = "linux")] clear_linux_clipboard_holder();
        self.app.clipboard().clear().map_err(|e| e.to_string())
    }
}

struct TrackedCopy { generation: u64, marker: u64 }
pub struct AutoClearClipboard { backing: Arc<dyn ClipboardBacking>, clear_delay: Duration, generation: AtomicU64, tracked: Mutex<Option<TrackedCopy>> }
impl AutoClearClipboard {
    pub fn new(backing: Arc<dyn ClipboardBacking>, clear_delay: Duration) -> Self {
        Self { backing, clear_delay, generation: AtomicU64::new(0), tracked: Mutex::new(None) }
    }
    pub fn copy_with_auto_clear(self: &Arc<Self>, text: &str, sensitive: bool) -> Result<u64, AppError> {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut g) = self.tracked.lock() { *g = None; }
        let marker = self.backing.write_secret(text, sensitive).map_err(AppError::Runtime)?;
        if self.generation.load(Ordering::SeqCst) == generation && let Ok(mut g) = self.tracked.lock() {
            *g = Some(TrackedCopy { generation, marker });
        }
        let (this, delay) = (Arc::clone(self), self.clear_delay);
        tokio::spawn(async move { tokio::time::sleep(delay).await; let _ = tokio::task::spawn_blocking(move || this.clear_if_match(generation)).await; });
        Ok(self.clear_delay.as_secs())
    }
    pub fn clear_now_if_owned(&self) -> bool {
        self.tracked.lock().ok().and_then(|mut g| g.take()).is_some_and(|e| self.backing.current_marker() == e.marker && { let _ = self.backing.clear(); true })
    }
    fn clear_if_match(&self, expected_gen: u64) {
        let entry = self.tracked.lock().ok().and_then(|mut g| g.as_ref().is_some_and(|c| c.generation == expected_gen).then(|| g.take()).flatten());
        if let Some(e) = entry && self.backing.current_marker() == e.marker { let _ = self.backing.clear(); }
    }
}

pub(crate) fn poll_step(enabled: bool, was_enabled: &mut bool, concealed: bool, text: Option<&str>, guard: &ClipboardGuardState) -> Vec<String> {
    if !enabled { if *was_enabled { guard.clear_seen(); *was_enabled = false; } return Vec::new(); }
    if !*was_enabled {
        *was_enabled = true;
        match (!concealed).then_some(text).flatten() { Some(t) => guard.mark_seen(t), None => guard.clear_seen() }
        return Vec::new();
    }
    if concealed { return Vec::new(); }
    let Some(t) = text else { return Vec::new(); };
    if !guard.is_new(t) { return Vec::new(); }
    detect_clipboard_secret_kinds(t)
}

#[tauri::command]
pub async fn copy_private_key(private_key_hex: String, app: AppHandle, guard_state: State<'_, Arc<ClipboardGuardState>>) -> Result<(), AppError> {
    let cb = guard_state.shared_key_clipboard(&app);
    tokio::task::spawn_blocking(move || cb.copy_with_auto_clear(&private_key_hex, true)).await?.map_err(clipboard_failed("copy the key"))?;
    Ok(())
}
pub fn spawn_clipboard_secret_guard(app: AppHandle, runtime: Arc<CloakRuntime>, guard_state: Arc<ClipboardGuardState>) {
    tauri::async_runtime::spawn(async move {
        let (mut was_enabled, mut interval) = (false, tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_secs(3), Duration::from_millis(1_200)));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            let enabled = runtime.door_state.config().firewall_snapshot.clipboard_secret_guard;
            if !enabled { poll_step(false, &mut was_enabled, false, None, &guard_state); continue; }
            let concealed = clipboard_is_concealed();
            let text = if concealed { None } else { let a = app.clone(); tokio::task::spawn_blocking(move || a.clipboard().read_text().ok()).await.ok().flatten() };
            let kinds = poll_step(true, &mut was_enabled, concealed, text.as_deref(), &guard_state);
            if !kinds.is_empty() { let _ = app.emit(EVENT_CLIPBOARD_SECRET, ClipboardSecretAlertDto { kinds }); }
        }
    });
}
#[tauri::command]
pub async fn scrub_clipboard_secrets(app: AppHandle, guard_state: State<'_, Arc<ClipboardGuardState>>) -> Result<ClipboardScrubResultDto, AppError> {
    let gs = Arc::clone(&guard_state);
    tokio::task::spawn_blocking(move || {
        let text = app.clipboard().read_text().map_err(clipboard_failed("read the clipboard"))?;
        let (scrubbed, scrubbed_count) = PrivacyShield::scrub_secrets(&text);
        if scrubbed_count > 0 { gs.mark_seen(&scrubbed); app.clipboard().write_text(scrubbed).map_err(clipboard_failed("change the clipboard"))?; }
        Ok(ClipboardScrubResultDto { scrubbed_count })
    }).await?
}
#[tauri::command]
pub async fn clear_clipboard(app: AppHandle, guard_state: State<'_, Arc<ClipboardGuardState>>) -> Result<(), AppError> {
    let gs = Arc::clone(&guard_state);
    tokio::task::spawn_blocking(move || {
        gs.mark_seen("");
        #[cfg(target_os = "linux")] clear_linux_clipboard_holder();
        app.clipboard().clear().map_err(clipboard_failed("clear the clipboard"))
    }).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_bounds_redacted_alerts_and_hash_auto_clear() {
        assert!(detect_clipboard_secret_kinds("short").is_empty() && detect_clipboard_secret_kinds(&"a".repeat(MAX_CLIPBOARD_BYTES + 1)).is_empty());
        let ghp = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        assert!(!detect_clipboard_secret_kinds(&ghp).is_empty());
        let state = ClipboardGuardState::default();
        state.mark_seen(&ghp); assert!(!state.is_new(&ghp) && state.is_new("different text value"));
        for secret in [ghp, "AKIAIOSFODNN7EXAMPLE".into(), format!("sk-{}", "Zx9Yw8Vu7Ts6Rq5Po4Nm3Lk2Ji1Hg0Fe")] {
            let kinds = detect_clipboard_secret_kinds(&format!("deploy with {secret} tonight"));
            assert!(!kinds.is_empty(), "{secret} was not detected");
            let sent = serde_json::to_value(ClipboardSecretAlertDto { kinds }).unwrap();
            let text = sent.to_string();
            assert!(sent.as_object().unwrap().keys().collect::<Vec<_>>() == ["kinds"] && !text.contains(secret.as_str()) && !text.contains(&secret[secret.len() - 8..]));
        }
        let key_hex = format!("0x{}", "ab".repeat(32));
        let expected_hash = ClipboardGuardState::hash_text(&key_hex);
        assert!(should_clear_clipboard_by_hash(Some(&key_hex), expected_hash) && !should_clear_clipboard_by_hash(Some("user copied something else within 60 seconds"), expected_hash) && !should_clear_clipboard_by_hash(None, expected_hash));
        state.mark_seen(&key_hex); assert!(!state.is_new(&key_hex));
        // Empty-start poll_step must catch the very first copied secret; pre-existing text is suppressed once.
        let (g_empty, mut armed) = (ClipboardGuardState::default(), false);
        assert!(poll_step(true, &mut armed, false, None, &g_empty).is_empty() && armed);
        let first = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
        assert!(!poll_step(true, &mut armed, false, Some(&first), &g_empty).is_empty());
        assert!(poll_step(true, &mut armed, false, Some(&first), &g_empty).is_empty());
        let (g_pre, mut pre_armed) = (ClipboardGuardState::default(), false);
        assert!(poll_step(true, &mut pre_armed, false, Some(&first), &g_pre).is_empty());
        assert!(poll_step(true, &mut pre_armed, true, Some("AKIAIOSFODNN7EXAMPLE"), &g_pre).is_empty());
        assert!(!poll_step(true, &mut pre_armed, false, Some("AKIAIOSFODNN7EXAMPLE"), &g_pre).is_empty());
    }
}
