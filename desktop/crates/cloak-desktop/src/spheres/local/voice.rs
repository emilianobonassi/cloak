//! Pillar 4, Page 1 (`Local -> Voice & Offline Translate`) renderer.
//!
//! Strictly separates four on-device capabilities with honest 3-OS availability:
//! 1. Speech Output — Supertonic 3 offline neural TTS (7-file SHA-256 verified pack,
//!    Memory Governor admission, 60-second idle unload, policy-downgrade teardown).
//! 2. On-Device Dictation — macOS FluidAudio/Apple Speech, Windows Speech local helper,
//!    or honest Linux unavailability (zero cloud speech).
//! 3. Encrypted Voice Notes — `voice-inbox.sqlite3` encrypted via `SecretStore`
//!    (`regents-cloak/voice/v1/{id}`), local WAV import, and `127.0.0.1` loopback summarization.
//! 4. Offline Translate — per-OS offline translation engine selector.

use crate::spheres::local::catalog::friendly_os_name;
use crate::spheres::local::registry::{
    direct_downloads_allowed, local_boundary_pill, local_page_shell, render_inline_mode_switch_bar,
    render_virtual_or_empty, vrow_line,
};
use crate::spheres::local::state::local_ui_entity;
use crate::state::CloakSphere;
use crate::workspace::WorkspaceWindow;
use cloak_desktop_service::DesktopService;
use cloak_desktop_service::domains::voice::{
    DictationState, PlaybackState, SUPERTONIC_REVISION, SUPERTONIC_VOICE_NAME, VoiceDomainSnapshot,
    VoiceNote, VoiceNoteSource, VoicePackState,
};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, PrivacyBadgeTone, WORST_CJK_RTL, WORST_NAME, act_btn,
    adaptive_row, btn, card_box, col, end_truncate, format_bytes, grouped_rows, human_plural,
    kv_sub, middle_truncate, notice_banner, page_header, pick, quiet_value, row_wrap,
    section_header, status_pill, window_mount_hook, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, VirtualListScrollHandle, h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use uuid::Uuid;

const SAMPLE_READ_ALOUD_TEXT: &str =
    "Cloak offline voice check passed. Audio synthesis stays completely on this device.";

/// Per-window Voice UI entity state stored cleanly inside `spheres/local/voice.rs`
/// with automatic `on_window_closed` cleanup (zero edits to `local/state.rs`).
struct VoiceUiState {
    bound_window_id: Option<WindowId>,
    _window_close_sub: Option<Subscription>,
    last_policy_epoch: u64,
    notes_loaded: bool,
    notes: Vec<VoiceNote>,
    notes_error: Option<String>,
    selected_note: Option<VoiceNote>,
    summarizing_note_id: Option<Uuid>,
    summary_gen: u64,
    wav_importing: bool,
    wav_import_gen: u64,
    pending_source: VoiceNoteSource,
    notes_scroll: VirtualListScrollHandle,
    note_title_input: Option<Entity<InputState>>,
    note_transcript_input: Option<Entity<InputState>>,
    note_wav_path_input: Option<Entity<InputState>>,
    note_search_input: Option<Entity<InputState>>,
}

impl Default for VoiceUiState {
    fn default() -> Self {
        Self {
            bound_window_id: None,
            _window_close_sub: None,
            last_policy_epoch: 0,
            notes_loaded: false,
            notes: Vec::new(),
            notes_error: None,
            selected_note: None,
            summarizing_note_id: None,
            summary_gen: 1,
            wav_importing: false,
            wav_import_gen: 1,
            pending_source: VoiceNoteSource::LiveMic,
            notes_scroll: VirtualListScrollHandle::new(),
            note_title_input: None,
            note_transcript_input: None,
            note_wav_path_input: None,
            note_search_input: None,
        }
    }
}

#[derive(Default)]
struct VoiceUiGlobal {
    windows: BTreeMap<String, Entity<VoiceUiState>>,
}

impl Global for VoiceUiGlobal {}

fn voice_ui_entity(window_id: &str, cx: &mut App) -> Entity<VoiceUiState> {
    if !cx.has_global::<VoiceUiGlobal>() {
        cx.set_global(VoiceUiGlobal::default());
    }
    if let Some(existing) = cx.global::<VoiceUiGlobal>().windows.get(window_id).cloned() {
        return existing;
    }
    let created = cx.new(|_| VoiceUiState::default());
    cx.global_mut::<VoiceUiGlobal>()
        .windows
        .insert(window_id.to_owned(), created.clone());
    created
}

fn ensure_voice_ui_mounted(
    window_id: &str,
    service: &DesktopService,
    window: &mut Window,
    cx: &mut App,
) {
    let live_win_id = window.window_handle().window_id();
    let mut ent = voice_ui_entity(window_id, cx);
    let (rebound, uninit) = {
        let st = ent.read(cx);
        (
            st.bound_window_id.is_some_and(|prev| prev != live_win_id),
            st.note_title_input.is_none(),
        )
    };
    if rebound {
        ent = cx.new(|_| VoiceUiState::default());
        cx.global_mut::<VoiceUiGlobal>()
            .windows
            .insert(window_id.to_owned(), ent.clone());
    } else if !uninit {
        return;
    }

    let mk = |ph: &'static str, w: &mut Window, cx: &mut App| {
        cx.new(|cx| InputState::new(w, cx).placeholder(ph))
    };
    let title_inp = mk("Note title (e.g. Weekly design sync)", window, cx);
    let transcript_inp = mk(
        "Dictate on-device, import a local WAV, or enter transcript text to seal...",
        window,
        cx,
    );
    let wav_inp = mk(
        "/path/to/local-recording.wav (PCM RIFF/WAVE under 32 MB)",
        window,
        cx,
    );
    let search_inp = mk("Filter encrypted voice notes...", window, cx);

    let win_key = window_id.to_owned();
    let close_sub = cx.on_window_closed(move |cx, closed_id| {
        if closed_id == live_win_id && cx.has_global::<VoiceUiGlobal>() {
            let matches = cx
                .global::<VoiceUiGlobal>()
                .windows
                .get(&win_key)
                .is_some_and(|e| e.read(cx).bound_window_id == Some(closed_id));
            if matches {
                cx.global_mut::<VoiceUiGlobal>().windows.remove(&win_key);
            }
        }
    });

    let loaded_notes = service.voice_list_notes();
    ent.update(cx, |st, cx| {
        if st.note_title_input.is_none() {
            st.bound_window_id = Some(live_win_id);
            st._window_close_sub = Some(close_sub);
            st.note_title_input = Some(title_inp);
            st.note_transcript_input = Some(transcript_inp);
            st.note_wav_path_input = Some(wav_inp);
            st.note_search_input = Some(search_inp);
            st.notes_loaded = true;
            match loaded_notes {
                Ok(list) => {
                    st.notes = list;
                    st.notes_error = None;
                }
                Err(err) => {
                    st.notes_error = Some(err);
                }
            }
            cx.notify();
        }
    });
}

fn format_duration_secs(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        secs.min(359_999.0).round() as u64
    } else {
        0
    };
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn notes_for_break_mode(live: &[VoiceNote], mode: BreakUiMode) -> Vec<VoiceNote> {
    match mode {
        BreakUiMode::Normal => live.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => live.first().cloned().into_iter().collect(),
        BreakUiMode::WorstCase => vec![VoiceNote {
            id: Uuid::from_u128(0x1111_2222_3333_4444_5555_6666_7777_8888),
            title: format!("{WORST_NAME} · {WORST_CJK_RTL}"),
            created: "2026-12-16T14:21:03Z".into(),
            duration_seconds: 3_725.0,
            source: VoiceNoteSource::ImportedAudio,
            transcript: format!(
                "{WORST_CJK_RTL} — Reviewed offline encryption boundaries and zero-egress storage."
            ),
            local_summary: Some(
                "All voice transcripts remain encrypted in voice-inbox.sqlite3 with zero cloud calls."
                    .into(),
            ),
            action_items: vec![
                "Verify SecretStore encryption on voice-inbox.sqlite3".into(),
                "Confirm 127.0.0.1 loopback summarization".into(),
            ],
            model_used: Some("qwen3.5-4b-local".into()),
        }],
        BreakUiMode::Huge => (0..1_000usize)
            .map(|ix| VoiceNote {
                id: Uuid::from_u128((ix as u128) + 1),
                title: format!("Encrypted Voice Note #{:04}", ix + 1),
                created: "2026-12-16T14:00:00Z".into(),
                duration_seconds: ((ix % 600) + 15) as f64,
                source: if ix.is_multiple_of(2) {
                    VoiceNoteSource::LiveMic
                } else {
                    VoiceNoteSource::ImportedAudio
                },
                transcript: format!(
                    "Virtualized encrypted voice memo #{:04} stored in voice-inbox.sqlite3.",
                    ix + 1
                ),
                local_summary: None,
                action_items: Vec::new(),
                model_used: None,
            })
            .collect(),
    }
}

struct VoiceNotesSectionArgs<'a> {
    snap: &'a VoiceDomainSnapshot,
    live_notes: &'a [VoiceNote],
    notes_error: Option<&'a str>,
    selected_note: Option<&'a VoiceNote>,
    summarizing_id: Option<Uuid>,
    wav_importing: bool,
    notes_scroll: &'a VirtualListScrollHandle,
    title_inp: Option<Entity<InputState>>,
    transcript_inp: Option<Entity<InputState>>,
    wav_inp: Option<Entity<InputState>>,
    search_inp: Option<Entity<InputState>>,
    break_mode: BreakUiMode,
    narrow_320: bool,
}

impl WorkspaceWindow {
    fn reload_voice_notes_state(&mut self, select_id: Option<Uuid>, cx: &mut Context<Self>) {
        let list_res = self.service.voice_list_notes();
        let reopened = select_id.and_then(|id| self.service.voice_reopen_note(id).ok());
        let ent = voice_ui_entity(&self.window_id, cx);
        ent.update(cx, |st, cx| {
            st.notes_loaded = true;
            match list_res {
                Ok(items) => {
                    st.notes = items;
                    st.notes_error = None;
                }
                Err(err) => {
                    st.notes_error = Some(err);
                }
            }
            if let Some(note) = reopened {
                st.selected_note = Some(note);
            } else if let Some(sel) = st.selected_note.as_ref() {
                let sel_id = sel.id;
                st.selected_note = st.notes.iter().find(|n| n.id == sel_id).cloned();
            }
            cx.notify();
        });
        cx.notify();
    }

    pub(crate) fn render_local_voice_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let host_link = self.host_readonly.read(cx).last_deep_link.clone();
        let caps = self.service.platform_capabilities();
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);

        let (break_mode, narrow_320, translate_pair) = {
            let local_ui = local_ui_entity(&self.window_id, cx);
            let u = local_ui.read(cx);
            (
                u.break_ui_mode,
                u.narrow_320_preview,
                u.voice_translate_pair,
            )
        };

        let voice_ui = voice_ui_entity(&self.window_id, cx);
        let policy_changed = voice_ui.read(cx).last_policy_epoch != sess.policy_epoch;
        if policy_changed {
            let _ = self.service.voice_enforce_policy_teardown();
            voice_ui.update(cx, |st, _| st.last_policy_epoch = sess.policy_epoch);
        }

        let snap = self.service.voice_snapshot();
        // Keep the legacy `LocalUiState` mirror bit aligned with the live `domains/voice.rs`
        // snapshot without mutating `local/state.rs` (owned by sibling Wave 3 branches).
        let pack_ready_now = matches!(snap.pack_state, VoicePackState::Ready { .. });
        let local_ui = local_ui_entity(&self.window_id, cx);
        if local_ui.read(cx).voice_supertonic_ready != pack_ready_now {
            local_ui.update(cx, |u, _| u.voice_supertonic_ready = pack_ready_now);
        }
        let win_id_mount = self.window_id.clone();
        let svc_mount = self.service.clone();

        let (
            notes_raw,
            notes_error,
            selected_note,
            summarizing_id,
            wav_importing,
            notes_scroll,
            title_inp,
            transcript_inp,
            wav_inp,
            search_inp,
        ) = {
            let st = voice_ui.read(cx);
            (
                st.notes.clone(),
                st.notes_error.clone(),
                st.selected_note.clone(),
                st.summarizing_note_id,
                st.wav_importing,
                st.notes_scroll.clone(),
                st.note_title_input.clone(),
                st.note_transcript_input.clone(),
                st.note_wav_path_input.clone(),
                st.note_search_input.clone(),
            )
        };

        let routed_to_notes = host_link
            .as_deref()
            .is_some_and(|l| l.to_ascii_lowercase().contains("voice"));
        let translate_engine = match caps.os {
            "macos" => "Apple Translation Framework (offline language packs)",
            "windows" => "Argos / Bergamot local translation pack (offline)",
            _ => "Argos / Bergamot local translation pack (Apple Translation unavailable on Linux)",
        };

        local_page_shell("local-voice-page")
            .child(window_mount_hook(move |window, cx| {
                ensure_voice_ui_mounted(&win_id_mount, &svc_mount, window, cx);
            }))
            .child(page_header(
                "Local Voice & Offline Translate",
                Some(
                    format!(
                        "Host OS: {} ({}) — Speech Output, On-Device Dictation, \
                         Encrypted Voice Notes, and Offline Translate stay on this device.",
                        friendly_os_name(caps.os),
                        caps.arch
                    )
                    .into(),
                ),
                Some(
                    row_wrap()
                        .child(local_boundary_pill(
                            "On-device audio only",
                            PrivacyBadgeTone::LocalOnly,
                            cx,
                        ))
                        .when(routed_to_notes, |row| {
                            row.child(status_pill("Voice Notes ready", NoticeTone::InfoBlue, cx))
                        })
                        .into_any_element(),
                ),
                cx,
            ))
            // Section 1: Speech Output (Supertonic 3 Offline TTS)
            .child(self.render_speech_output_section(&snap, &sess, online_ok, cx))
            // Section 2: On-Device Dictation (Chat Composer)
            .child(self.render_dictation_section(&snap, cx))
            // Section 3: Encrypted Voice Notes (`voice-inbox.sqlite3`)
            .child(self.render_voice_notes_section(
                VoiceNotesSectionArgs {
                    snap: &snap,
                    live_notes: &notes_raw,
                    notes_error: notes_error.as_deref(),
                    selected_note: selected_note.as_ref(),
                    summarizing_id,
                    wav_importing,
                    notes_scroll: &notes_scroll,
                    title_inp,
                    transcript_inp,
                    wav_inp,
                    search_inp,
                    break_mode,
                    narrow_320,
                },
                cx,
            ))
            // Section 4: Offline Translate (strictly separate from Voice capabilities)
            .child(self.render_offline_translate_section(translate_engine, translate_pair, cx))
    }

    fn render_speech_output_section(
        &self,
        snap: &VoiceDomainSnapshot,
        sess: &crate::state::AppSession,
        online_ok: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pack_ready = matches!(snap.pack_state, VoicePackState::Ready { .. });
        let (pack_badge, pack_tone, pack_detail) = match &snap.pack_state {
            VoicePackState::NotInstalled => (
                "Not installed".to_owned(),
                NoticeTone::Neutral,
                format!(
                    "{} · {} pinned SHA-256 files ({}) · Voice {SUPERTONIC_VOICE_NAME}",
                    snap.speech_output_capability.engine_label,
                    snap.pack_file_count,
                    format_bytes(snap.pack_total_bytes),
                ),
            ),
            VoicePackState::Downloading {
                downloaded_bytes,
                total_bytes,
                current_file,
            } => {
                let pct = if *total_bytes > 0 {
                    (((u128::from(*downloaded_bytes)) * 100) / u128::from(*total_bytes)).min(100)
                } else {
                    0
                };
                let cur = current_file
                    .as_deref()
                    .map(|f| format!(" · {}", middle_truncate(f, 34)))
                    .unwrap_or_default();
                (
                    format!("Downloading {pct}%"),
                    NoticeTone::InfoBlue,
                    format!(
                        "{} / {} verified SHA-256{cur}",
                        format_bytes(*downloaded_bytes),
                        format_bytes(*total_bytes)
                    ),
                )
            }
            VoicePackState::Paused {
                downloaded_bytes,
                total_bytes,
            } => (
                "Paused".to_owned(),
                NoticeTone::SecurityOrange,
                format!(
                    "{} / {} saved on disk — resume anytime when online.",
                    format_bytes(*downloaded_bytes),
                    format_bytes(*total_bytes)
                ),
            ),
            VoicePackState::Ready { loaded } => (
                pick(*loaded, "Ready · Loaded", "Ready · Verified").to_owned(),
                NoticeTone::LiveGreen,
                format!(
                    "{} · {} ({}s idle unload; works 100% offline)",
                    snap.speech_output_capability.engine_label,
                    pick(
                        *loaded,
                        "Resident in Memory Governor",
                        "Unloaded until read-aloud"
                    ),
                    snap.idle_unload_secs,
                ),
            ),
            VoicePackState::Failed { reason } => (
                "Install failed".to_owned(),
                NoticeTone::ErrorRed,
                end_truncate(reason, 120),
            ),
        };

        let sample_active = matches!(
            &snap.playback_state,
            PlaybackState::Synthesizing { .. } | PlaybackState::Playing { .. }
        );
        let audio_backend_label = snap
            .speech_output_capability
            .audio_backend
            .clone()
            .unwrap_or_else(|| "No local audio player found".to_owned());
        let runtime_status = if snap.speech_output_capability.synthesis_runtime_staged {
            "Local runtime binary staged"
        } else {
            "Weights verified locally; synthesis binary not staged in this build"
        };

        let controls = match &snap.pack_state {
            VoicePackState::NotInstalled => row_wrap()
                .flex_shrink_0()
                .child(status_pill(pack_badge, pack_tone, cx))
                .child(btn(
                    "voice-supertonic-install",
                    "Install Voice Pack",
                    Btn::Primary,
                    !online_ok,
                    cx.listener(|this, _, _, cx| {
                        if !this.require_local_downloads_allowed(cx) {
                            return;
                        }
                        match this.service.voice_start_supertonic_download() {
                            Ok(_) => this.set_local_status_notice(
                                "Started verified SHA-256 Supertonic 3 voice pack download.".into(),
                                cx,
                            ),
                            Err(err) => this.set_local_status_notice(err, cx),
                        }
                    }),
                ))
                .into_any_element(),
            VoicePackState::Downloading { .. } => row_wrap()
                .flex_shrink_0()
                .child(status_pill(pack_badge, pack_tone, cx))
                .child(act_btn(
                    "voice-supertonic-pause",
                    "Pause",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        let _ = this.service.voice_pause_supertonic_download();
                        this.set_local_status_notice(
                            "Paused Supertonic 3 download; partial files preserved on disk.".into(),
                            cx,
                        );
                    }),
                ))
                .child(act_btn(
                    "voice-supertonic-cancel",
                    "Cancel",
                    Btn::Danger,
                    cx.listener(|this, _, _, cx| {
                        let _ = this.service.voice_cancel_supertonic_download();
                        this.set_local_status_notice(
                            "Cancelled Supertonic 3 download and removed partial files.".into(),
                            cx,
                        );
                    }),
                ))
                .into_any_element(),
            VoicePackState::Paused { .. } => row_wrap()
                .flex_shrink_0()
                .child(status_pill(pack_badge, pack_tone, cx))
                .child(btn(
                    "voice-supertonic-resume",
                    "Resume",
                    Btn::Primary,
                    !online_ok,
                    cx.listener(|this, _, _, cx| {
                        if !this.require_local_downloads_allowed(cx) {
                            return;
                        }
                        match this.service.voice_start_supertonic_download() {
                            Ok(_) => this.set_local_status_notice(
                                "Resumed verified SHA-256 Supertonic 3 download.".into(),
                                cx,
                            ),
                            Err(err) => this.set_local_status_notice(err, cx),
                        }
                    }),
                ))
                .child(act_btn(
                    "voice-supertonic-cancel",
                    "Cancel",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        let _ = this.service.voice_cancel_supertonic_download();
                        this.set_local_status_notice(
                            "Cleared partial Supertonic 3 download files.".into(),
                            cx,
                        );
                    }),
                ))
                .into_any_element(),
            VoicePackState::Ready { .. } => row_wrap()
                .flex_shrink_0()
                .child(status_pill(pack_badge, pack_tone, cx))
                .child(act_btn(
                    "voice-supertonic-sample",
                    pick(sample_active, "Stop Sample", "Play Sample"),
                    Btn::Primary,
                    cx.listener(move |this, _, _, cx| {
                        if sample_active {
                            let _ = this.service.voice_stop_playback();
                            this.set_local_status_notice(
                                "Stopped offline Supertonic playback.".into(),
                                cx,
                            );
                        } else {
                            match this
                                .service
                                .voice_speak_text("local-voice-sample", SAMPLE_READ_ALOUD_TEXT)
                            {
                                Ok(_) => this.set_local_status_notice(
                                    "Synthesizing offline Supertonic 3 sample...".into(),
                                    cx,
                                ),
                                Err(err) => this.set_local_status_notice(err, cx),
                            }
                        }
                    }),
                ))
                .child(act_btn(
                    "voice-supertonic-verify",
                    "Verify SHA-256",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        if this.service.voice_verify_installed_pins() {
                            this.set_local_status_notice(
                                "All 7 Supertonic 3 files passed SHA-256 verification.".into(),
                                cx,
                            );
                        } else {
                            this.set_local_status_notice(
                                "SHA-256 verification failed: reinstall Supertonic 3.".into(),
                                cx,
                            );
                        }
                    }),
                ))
                .child(act_btn(
                    "voice-supertonic-remove",
                    "Remove",
                    Btn::Danger,
                    cx.listener(|this, _, _, cx| {
                        let _ = this.service.voice_remove_supertonic_pack();
                        this.set_local_status_notice(
                            "Removed Supertonic 3 voice pack and released memory reservation."
                                .into(),
                            cx,
                        );
                    }),
                ))
                .into_any_element(),
            VoicePackState::Failed { .. } => row_wrap()
                .flex_shrink_0()
                .child(status_pill(pack_badge, pack_tone, cx))
                .child(btn(
                    "voice-supertonic-retry",
                    "Retry Install",
                    Btn::Primary,
                    !online_ok,
                    cx.listener(|this, _, _, cx| {
                        if !this.require_local_downloads_allowed(cx) {
                            return;
                        }
                        if let Err(err) = this.service.voice_start_supertonic_download() {
                            this.set_local_status_notice(err, cx);
                        }
                    }),
                ))
                .child(act_btn(
                    "voice-supertonic-clear-failed",
                    "Clear Partial",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        let _ = this.service.voice_cancel_supertonic_download();
                        cx.notify();
                    }),
                ))
                .into_any_element(),
        };

        let playback_notice = match &snap.playback_state {
            PlaybackState::Idle => None,
            PlaybackState::Synthesizing { turn_id } => Some((
                NoticeTone::InfoBlue,
                format!("Synthesizing offline audio ({turn_id})..."),
                false,
            )),
            PlaybackState::Playing { turn_id } => Some((
                NoticeTone::LiveGreen,
                format!("Playing offline Supertonic 3 audio ({turn_id})."),
                false,
            )),
            PlaybackState::Error { reason } => {
                Some((NoticeTone::SecurityOrange, reason.clone(), true))
            }
        };

        v_flex()
            .id("voice-section-tts")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "1. Speech Output · Supertonic 3 Offline TTS",
                Some(
                    concat!(
                        "Verified 7-file SHA-256 neural read-aloud pack. Already-installed packs ",
                        "keep working 100% offline in Local only and Offline Session."
                    )
                    .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "voice-tts-group",
                [
                    adaptive_row(
                        "Supertonic 3 Voice Pack",
                        Some(pack_detail.into()),
                        controls,
                        cx,
                    )
                    .into_any_element(),
                    kv_sub(
                        "Audio Backend & Synthesis Runtime",
                        format!(
                            "Revision {} · Audio output: {audio_backend_label}",
                            &SUPERTONIC_REVISION[..10]
                        ),
                        runtime_status,
                        cx,
                    ),
                ],
                cx,
            ))
            .when_some(playback_notice, |el, (tone, msg, dismissible)| {
                el.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_start()
                        .child(div().flex_1().min_w_0().child(notice_banner(
                            tone,
                            "Speech Output Status",
                            Some(msg.into()),
                            cx,
                        )))
                        .when(dismissible, |row| {
                            row.child(act_btn(
                                "voice-playback-err-dismiss",
                                "Dismiss",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.service.voice_dismiss_playback_error();
                                    cx.notify();
                                }),
                            ))
                        }),
                )
            })
            .when(!online_ok && !pack_ready, |el| {
                el.child(render_inline_mode_switch_bar(
                    "voice-supertonic-mode-switch",
                    "Supertonic 3 voice pack download",
                    sess.security_profile,
                    sess.offline_session_enforced,
                    cx,
                ))
            })
    }

    fn render_dictation_section(
        &self,
        snap: &VoiceDomainSnapshot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let cap = &snap.dictation_capability;
        let listening = matches!(snap.dictation_state, DictationState::Listening { .. });
        let (pill_label, pill_tone) = if listening {
            ("Listening on device", NoticeTone::InfoBlue)
        } else if cap.available {
            ("Supported on this OS", NoticeTone::LiveGreen)
        } else {
            ("Unavailable on Linux", NoticeTone::SecurityOrange)
        };

        let controls = row_wrap()
            .flex_shrink_0()
            .child(status_pill(pill_label, pill_tone, cx))
            .when(listening, |row| {
                row.child(act_btn(
                    "voice-dictation-stop",
                    "Stop",
                    Btn::Primary,
                    cx.listener(|this, _, _, cx| {
                        let _ = this.service.voice_stop_dictation();
                        this.set_local_status_notice("On-device dictation stopped.".into(), cx);
                    }),
                ))
                .child(act_btn(
                    "voice-dictation-cancel",
                    "Cancel",
                    Btn::Ghost,
                    cx.listener(|this, _, _, cx| {
                        let _ = this.service.voice_cancel_dictation();
                        this.set_local_status_notice(
                            "Dictation cancelled; draft prefix restored.".into(),
                            cx,
                        );
                    }),
                ))
            })
            .when(!listening, |row| {
                row.child(btn(
                    "voice-dictation-test",
                    pick(cap.available, "Start Dictation", "Unavailable"),
                    Btn::Ghost,
                    !cap.available,
                    cx.listener(|this, _, _, cx| {
                        if let Err(err) = this.service.voice_start_dictation("") {
                            this.set_local_status_notice(err, cx);
                        }
                    }),
                ))
            });

        let dictation_err = match &snap.dictation_state {
            DictationState::Error { reason } => Some(reason.clone()),
            _ => None,
        };

        v_flex()
            .id("voice-section-dictation")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "2. On-Device Dictation · Chat Composer",
                Some(
                    concat!(
                        "Captures your active Chat draft before listening so dictated text ",
                        "appends cleanly and never clobbers existing text."
                    )
                    .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "voice-dictation-group",
                [adaptive_row(
                    cap.engine_name.clone(),
                    Some(cap.detail.clone().into()),
                    controls,
                    cx,
                )
                .into_any_element()],
                cx,
            ))
            .when_some(dictation_err, |el, err| {
                el.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_start()
                        .child(div().flex_1().min_w_0().child(notice_banner(
                            NoticeTone::SecurityOrange,
                            "On-Device Dictation Notice",
                            Some(err.into()),
                            cx,
                        )))
                        .child(act_btn(
                            "voice-dictation-err-dismiss",
                            "Dismiss",
                            Btn::Ghost,
                            cx.listener(|this, _, _, cx| {
                                this.service.voice_dismiss_dictation_error();
                                cx.notify();
                            }),
                        )),
                )
            })
    }

    fn render_voice_notes_section(
        &self,
        args: VoiceNotesSectionArgs<'_>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let VoiceNotesSectionArgs {
            snap,
            live_notes,
            notes_error,
            selected_note,
            summarizing_id,
            wav_importing,
            notes_scroll,
            title_inp,
            transcript_inp,
            wav_inp,
            search_inp,
            break_mode,
            narrow_320,
        } = args;
        let query = search_inp
            .as_ref()
            .map(|inp| inp.read(cx).value().trim().to_ascii_lowercase())
            .unwrap_or_default();
        let all_notes = notes_for_break_mode(live_notes, break_mode);
        let filtered: Vec<VoiceNote> = all_notes
            .into_iter()
            .filter(|n| {
                query.is_empty()
                    || n.title.to_ascii_lowercase().contains(&query)
                    || n.transcript.to_ascii_lowercase().contains(&query)
                    || n.local_summary
                        .as_deref()
                        .is_some_and(|s| s.to_ascii_lowercase().contains(&query))
            })
            .collect();
        let selected_id = selected_note.map(|n| n.id);
        let active_playback_turn = match &snap.playback_state {
            PlaybackState::Synthesizing { turn_id } | PlaybackState::Playing { turn_id } => {
                Some(turn_id.clone())
            }
            _ => None,
        };
        let pack_ready = matches!(snap.pack_state, VoicePackState::Ready { .. });

        v_flex()
            .id("voice-section-notes")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                format!(
                    "3. Encrypted Voice Notes ({})",
                    human_plural(filtered.len(), "note", "notes")
                ),
                Some(
                    format!(
                        "Encrypted at rest in {} using SecretStore (zero plaintext in SQLite). \
                         Local summaries run strictly on 127.0.0.1.",
                        middle_truncate(&snap.voice_notes_db_path.to_string_lossy(), 54)
                    )
                    .into(),
                ),
                cx,
            ))
            .when_some(notes_error, |el, err| {
                el.child(notice_banner(
                    NoticeTone::ErrorRed,
                    "Voice Notes Storage Error",
                    Some(err.to_owned().into()),
                    cx,
                ))
            })
            // Create / Import encrypted Voice Note card
            .child(
                card_box("voice-note-create-card", cx)
                    .child(
                        wrap_bar()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child("New Encrypted Voice Note"),
                            )
                            .child(status_pill(
                                "SecretStore · regents-cloak/voice/v1",
                                NoticeTone::LiveGreen,
                                cx,
                            )),
                    )
                    .when_some(title_inp.clone(), |c, inp| {
                        c.child(Input::new(&inp).id("voice-note-title-input").w_full())
                    })
                    .when_some(transcript_inp.clone(), |c, inp| {
                        c.child(Input::new(&inp).id("voice-note-transcript-input").w_full())
                    })
                    .when_some(wav_inp.clone(), |c, inp| {
                        let wav_inp_click = inp.clone();
                        let title_for_wav = title_inp.clone();
                        let trans_for_wav = transcript_inp.clone();
                        c.child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(160.))
                                        .child(Input::new(&inp).id("voice-note-wav-path-input").w_full()),
                                )
                                .child(btn(
                                    "voice-note-import-wav-btn",
                                    pick(wav_importing, "Transcribing WAV...", "Import Local WAV"),
                                    Btn::Ghost,
                                    wav_importing || !snap.dictation_capability.available,
                                    cx.listener(move |this, _, window, cx| {
                                        let raw_path = wav_inp_click
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_owned();
                                        if raw_path.is_empty() {
                                            return this.set_local_status_notice(
                                                "Enter a local PCM WAV file path to import.".into(),
                                                cx,
                                            );
                                        }
                                        let path = PathBuf::from(&raw_path);
                                        let stem = path
                                            .file_stem()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("Imported Voice Note")
                                            .to_owned();
                                        let ent = voice_ui_entity(&this.window_id, cx);
                                        let wav_gen = ent.update(cx, |st, cx| {
                                            st.wav_import_gen = st.wav_import_gen.saturating_add(1);
                                            st.wav_importing = true;
                                            cx.notify();
                                            st.wav_import_gen
                                        });
                                        let rx = this
                                            .service
                                            .voice_spawn_transcribe_local_wav(path);
                                        let t_inp = title_for_wav.clone();
                                        let tr_inp = trans_for_wav.clone();
                                        let win_handle = window.window_handle();
                                        cx.spawn(async move |weak_self, cx| {
                                            if let Ok(res) = rx.recv().await {
                                                let _ = cx.update_window(win_handle, |_, w, cx| {
                                                    let _ = weak_self.update(cx, |this, cx| {
                                                        let ent = voice_ui_entity(&this.window_id, cx);
                                                        if ent.read(cx).wav_import_gen != wav_gen {
                                                            return;
                                                        }
                                                        ent.update(cx, |st, _| {
                                                            st.wav_importing = false;
                                                        });
                                                        match res {
                                                            Ok(transcript) => {
                                                                if let Some(ti) = &t_inp
                                                                    && ti.read(cx).value().trim().is_empty()
                                                                {
                                                                    ti.update(cx, |i, cx| {
                                                                        i.set_value(stem, w, cx);
                                                                    });
                                                                }
                                                                if let Some(tri) = &tr_inp {
                                                                    tri.update(cx, |i, cx| {
                                                                        i.set_value(transcript, w, cx);
                                                                    });
                                                                }
                                                                ent.update(cx, |st, _| {
                                                                    st.pending_source =
                                                                        VoiceNoteSource::ImportedAudio;
                                                                });
                                                                this.set_local_status_notice(
                                                                    concat!(
                                                                        "Transcribed local WAV on this device. ",
                                                                        "Click Save Encrypted Note to store it."
                                                                    )
                                                                    .into(),
                                                                    cx,
                                                                );
                                                            }
                                                            Err(err) => {
                                                                this.set_local_status_notice(err, cx);
                                                            }
                                                        }
                                                    });
                                                });
                                            }
                                        })
                                        .detach();
                                    }),
                                )),
                        )
                    })
                    .child(
                        wrap_bar()
                            .child({
                                let t_save = title_inp.clone();
                                let tr_save = transcript_inp.clone();
                                act_btn(
                                    "voice-note-save-btn",
                                    "Save Encrypted Note",
                                    Btn::Primary,
                                    cx.listener(move |this, _, window, cx| {
                                        let title = t_save
                                            .as_ref()
                                            .map(|i| i.read(cx).value().trim().to_owned())
                                            .unwrap_or_default();
                                        let transcript = tr_save
                                            .as_ref()
                                            .map(|i| i.read(cx).value().to_string())
                                            .unwrap_or_default();
                                        let title = if title.is_empty() {
                                            format!(
                                                "Voice Note · {}",
                                                chrono::Utc::now().format("%Y-%m-%d %H:%M")
                                            )
                                        } else {
                                            title
                                        };
                                        let source = voice_ui_entity(&this.window_id, cx)
                                            .read(cx)
                                            .pending_source;
                                        match this.service.voice_save_note(
                                            None, title, 0.0, source, transcript,
                                        ) {
                                            Ok(saved) => {
                                                if let Some(i) = &t_save {
                                                    i.update(cx, |s, cx| s.set_value("", window, cx));
                                                }
                                                if let Some(i) = &tr_save {
                                                    i.update(cx, |s, cx| s.set_value("", window, cx));
                                                }
                                                voice_ui_entity(&this.window_id, cx)
                                                    .update(cx, |st, _| {
                                                        st.pending_source =
                                                            VoiceNoteSource::LiveMic;
                                                    });
                                                let saved_title = saved.title.clone();
                                                this.reload_voice_notes_state(Some(saved.id), cx);
                                                this.set_local_status_notice(
                                                    format!(
                                                        "Encrypted and saved '{saved_title}' to voice-inbox.sqlite3."
                                                    ),
                                                    cx,
                                                );
                                            }
                                            Err(err) => this.set_local_status_notice(err, cx),
                                        }
                                    }),
                                )
                            })
                            .child(act_btn(
                                "voice-note-reload-btn",
                                "Reload from Disk",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    this.reload_voice_notes_state(None, cx);
                                    this.set_local_status_notice(
                                        "Reloaded encrypted voice notes from voice-inbox.sqlite3."
                                            .into(),
                                        cx,
                                    );
                                }),
                            )),
                    ),
            )
            .when_some(search_inp, |el, inp| {
                el.child(Input::new(&inp).id("voice-notes-search-input").w_full())
            })
            // Virtualized encrypted Voice Notes list
            .child(render_virtual_or_empty(
                filtered,
                (
                    "voice-notes-empty",
                    "No encrypted voice notes saved yet",
                    concat!(
                        "Save a dictated memo or imported WAV transcript above. ",
                        "Notes are encrypted with SecretStore before writing to voice-inbox.sqlite3."
                    ),
                    None,
                ),
                "voice-notes-virtual-list",
                (if narrow_320 { 120.0 } else { 86.0 }, 300.0),
                notes_scroll,
                cx,
                move |_this, note, _ix, _win, cx| {
                    let note_id = note.id;
                    let note_title = note.title.clone();
                    let note_transcript = note.transcript.clone();
                    let is_selected = selected_id == Some(note_id);
                    let is_summarizing = summarizing_id == Some(note_id);
                    let turn_key = format!("voice-note:{note_id}");
                    let is_speaking = active_playback_turn.as_deref() == Some(turn_key.as_str());
                    let summary_tag = if note.local_summary.is_some() {
                        " · Summarized locally"
                    } else {
                        ""
                    };
                    let meta = format!(
                        "{} · {} · {}{summary_tag}",
                        note.source.label(),
                        format_duration_secs(note.duration_seconds),
                        end_truncate(&note.transcript, if narrow_320 { 42 } else { 88 })
                    );
                    vrow_line(
                        format!("voice-note-row-{note_id}"),
                        end_truncate(&note_title, if narrow_320 { 28 } else { 58 }),
                        meta,
                        row_wrap()
                            .flex_shrink_0()
                            .child(act_btn(
                                format!("voice-note-open-{note_id}"),
                                pick(is_selected, "Reopened", "Open"),
                                if is_selected { Btn::Primary } else { Btn::Ghost },
                                cx.listener(move |this, _, _, cx| {
                                    match this.service.voice_reopen_note(note_id) {
                                        Ok(reopened) => {
                                            let t = reopened.title.clone();
                                            voice_ui_entity(&this.window_id, cx).update(
                                                cx,
                                                |st, cx| {
                                                    st.selected_note = Some(reopened);
                                                    cx.notify();
                                                },
                                            );
                                            this.set_local_status_notice(
                                                format!(
                                                    "Decrypted and reopened '{t}' \
                                                     from voice-inbox.sqlite3."
                                                ),
                                                cx,
                                            );
                                        }
                                        Err(err) => this.set_local_status_notice(err, cx),
                                    }
                                }),
                            ))
                            .child(btn(
                                format!("voice-note-summarize-{note_id}"),
                                pick(is_summarizing, "Summarizing...", "Summarize"),
                                Btn::Ghost,
                                is_summarizing || break_mode != BreakUiMode::Normal,
                                cx.listener(move |this, _, _, cx| {
                                    this.trigger_local_voice_note_summary(note_id, cx);
                                }),
                            ))
                            .child(btn(
                                format!("voice-note-speak-{note_id}"),
                                pick(is_speaking, "Stop", "Read Aloud"),
                                if is_speaking { Btn::Primary } else { Btn::Ghost },
                                !pack_ready && !is_speaking,
                                cx.listener(move |this, _, _, cx| {
                                    if let Err(err) =
                                        this.service.voice_toggle_speak(&turn_key, &note_transcript)
                                    {
                                        this.set_local_status_notice(err, cx);
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(btn(
                                format!("voice-note-delete-{note_id}"),
                                "Delete",
                                Btn::Danger,
                                break_mode != BreakUiMode::Normal,
                                cx.listener(move |this, _, _, cx| {
                                    match this.service.voice_delete_note(note_id) {
                                        Ok(()) => {
                                            this.reload_voice_notes_state(None, cx);
                                            this.set_local_status_notice(
                                                "Permanently deleted voice note from \
                                                 voice-inbox.sqlite3."
                                                    .into(),
                                                cx,
                                            );
                                        }
                                        Err(err) => this.set_local_status_notice(err, cx),
                                    }
                                }),
                            )),
                        cx,
                    )
                },
            ))
            // Selected / reopened Voice Note inspector panel
            .when_some(selected_note.cloned(), |el, note| {
                let note_id = note.id;
                let note_for_chat = format!(
                    "Here is my offline voice note (\"{}\"):\n\n{}",
                    note.title, note.transcript
                );
                let is_sum = summarizing_id == Some(note_id);
                el.child(
                    card_box("voice-note-detail-card", cx)
                        .child(
                            wrap_bar()
                                .justify_between()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(cx.theme().foreground)
                                                .text_ellipsis()
                                                .overflow_hidden()
                                                .child(note.title.clone()),
                                        )
                                        .child(quiet_value(
                                            format!(
                                                "{} · {} · Unlocked via SecretStore (regents-cloak/voice/v1/{})",
                                                note.source.label(),
                                                note.created,
                                                end_truncate(&note.id.to_string(), 12)
                                            ),
                                            cx,
                                        )),
                                )
                                .child(
                                    row_wrap()
                                        .flex_shrink_0()
                                        .child(btn(
                                            "voice-note-detail-summarize",
                                            pick(is_sum, "Summarizing...", "Summarize (127.0.0.1)"),
                                            Btn::Primary,
                                            is_sum,
                                            cx.listener(move |this, _, _, cx| {
                                                this.trigger_local_voice_note_summary(note_id, cx);
                                            }),
                                        ))
                                        .child(act_btn(
                                            "voice-note-detail-open-chat",
                                            "Open in Chat",
                                            Btn::Ghost,
                                            cx.listener(move |this, _, window, cx| {
                                                let draft = note_for_chat.clone();
                                                this.chat_input.update(cx, |inp, cx| {
                                                    inp.set_value(draft, window, cx);
                                                });
                                                this.select_sphere(CloakSphere::Chat, window, cx);
                                            }),
                                        ))
                                        .child(act_btn(
                                            "voice-note-detail-close",
                                            "Close",
                                            Btn::Ghost,
                                            cx.listener(|this, _, _, cx| {
                                                voice_ui_entity(&this.window_id, cx)
                                                    .update(cx, |st, cx| {
                                                        st.selected_note = None;
                                                        cx.notify();
                                                    });
                                                cx.notify();
                                            }),
                                        )),
                                ),
                        )
                        .when_some(note.local_summary.clone(), |card, summary| {
                            let model_lbl = note
                                .model_used
                                .as_deref()
                                .map(|m| format!("Local Summary · {m} (127.0.0.1)"))
                                .unwrap_or_else(|| "Local Summary (127.0.0.1)".to_owned());
                            card.child(notice_banner(
                                NoticeTone::LiveGreen,
                                model_lbl,
                                Some(summary.into()),
                                cx,
                            ))
                            .when(!note.action_items.is_empty(), |c| {
                                c.child(col().children(note.action_items.iter().map(|item| {
                                    quiet_value(format!("• {item}"), cx)
                                })))
                            })
                        })
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(cx.theme().background)
                                .border_1()
                                .border_color(cx.theme().border)
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(note.transcript),
                        ),
                )
            })
    }

    fn trigger_local_voice_note_summary(&mut self, note_id: Uuid, cx: &mut Context<Self>) {
        let ent = voice_ui_entity(&self.window_id, cx);
        let sum_gen = ent.update(cx, |st, cx| {
            st.summary_gen = st.summary_gen.saturating_add(1);
            st.summarizing_note_id = Some(note_id);
            cx.notify();
            st.summary_gen
        });
        cx.notify();

        let rx = self
            .service
            .voice_spawn_summarize_note_loopback(note_id, None, None);
        cx.spawn(async move |weak_self, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = weak_self.update(cx, |this, cx| {
                    let ent = voice_ui_entity(&this.window_id, cx);
                    if ent.read(cx).summary_gen != sum_gen {
                        return;
                    }
                    ent.update(cx, |st, _| {
                        st.summarizing_note_id = None;
                    });
                    match res {
                        Ok(updated) => {
                            let model = updated
                                .model_used
                                .clone()
                                .unwrap_or_else(|| "local model".to_owned());
                            this.reload_voice_notes_state(Some(updated.id), cx);
                            this.set_local_status_notice(
                                format!(
                                    "Summarized voice note locally via {model} \
                                     (127.0.0.1 · 0 bytes out)."
                                ),
                                cx,
                            );
                        }
                        Err(err) => {
                            this.set_local_status_notice(err, cx);
                        }
                    }
                });
            }
        })
        .detach();
    }

    fn render_offline_translate_section(
        &self,
        translate_engine: &'static str,
        translate_pair: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        v_flex()
            .id("voice-section-translate")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(section_header(
                "4. Offline Translate",
                Some(
                    "Separate from speech output and voice notes — uses on-device language packs."
                        .into(),
                ),
                cx,
            ))
            .child(grouped_rows(
                "voice-translate-group",
                [self.local_choice_row(
                    "Offline Translate Engine",
                    format!("{translate_engine} · Active pair: {translate_pair}"),
                    (
                        "translate-pair",
                        &[
                            ("English -> Spanish (offline)", "English -> Spanish"),
                            ("English -> Japanese (offline)", "English -> Japanese"),
                            ("German -> English (offline)", "German -> English"),
                        ],
                        translate_pair,
                    ),
                    |s, lbl| s.voice_translate_pair = lbl,
                    cx,
                )],
                cx,
            ))
    }
}
