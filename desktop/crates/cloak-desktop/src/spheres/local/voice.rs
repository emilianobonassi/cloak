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
    adaptive_row, btn, card_box, col, end_truncate, ensure_global_window_eviction, format_bytes,
    grouped_rows, human_plural, kv_sub, middle_truncate, notice_banner, page_header, pick,
    quiet_value, row_wrap, section_header, status_pill, window_mount_hook, wrap_bar,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, VirtualListScrollHandle, h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::PathBuf;
use uuid::Uuid;

const SAMPLE_TURN_ID: &str = "local-voice-sample";
const SAMPLE_READ_ALOUD_TEXT: &str =
    "Cloak offline voice check passed. Audio synthesis stays completely on this device.";

/// Per-window Voice UI entity state stored cleanly inside `spheres/local/voice.rs`
/// with automatic `on_window_closed` cleanup (zero edits to `local/state.rs`).
struct VoiceUiState {
    last_policy_epoch: u64,
    notes_loaded: bool,
    last_notes_revision: u64,
    notes: Vec<VoiceNote>,
    notes_error: Option<String>,
    selected_note: Option<VoiceNote>,
    summarizing_note_id: Option<Uuid>,
    summary_gen: u64,
    wav_importing: bool,
    wav_import_gen: u64,
    pending_source: VoiceNoteSource,
    pending_duration_secs: f64,
    note_dictation_gen: Option<u64>,
    last_synced_note_draft: String,
    notes_scroll: VirtualListScrollHandle,
    note_title_input: Option<Entity<InputState>>,
    note_transcript_input: Option<Entity<InputState>>,
    note_wav_path_input: Option<Entity<InputState>>,
    note_search_input: Option<Entity<InputState>>,
}

impl Default for VoiceUiState {
    fn default() -> Self {
        Self {
            last_policy_epoch: 0,
            notes_loaded: false,
            last_notes_revision: 0,
            notes: Vec::new(),
            notes_error: None,
            selected_note: None,
            summarizing_note_id: None,
            summary_gen: 1,
            wav_importing: false,
            wav_import_gen: 1,
            pending_source: VoiceNoteSource::LiveMic,
            pending_duration_secs: 0.0,
            note_dictation_gen: None,
            last_synced_note_draft: String::new(),
            notes_scroll: VirtualListScrollHandle::new(),
            note_title_input: None,
            note_transcript_input: None,
            note_wav_path_input: None,
            note_search_input: None,
        }
    }
}

cloak_ui_kit::impl_window_store_global!(VoiceUiGlobal, Entity<VoiceUiState>);

fn voice_ui_entity(window_id: &str, cx: &mut App) -> Entity<VoiceUiState> {
    if let Some(existing) = cx
        .try_global::<VoiceUiGlobal>()
        .and_then(|g| g.inner.windows.get(window_id))
        .cloned()
    {
        return existing;
    }
    let created = cx.new(|_| VoiceUiState::default());
    cx.default_global::<VoiceUiGlobal>()
        .inner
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
    ensure_global_window_eviction::<Entity<VoiceUiState>, VoiceUiGlobal>(window_id, window, cx);
    if service.snapshot().is_ok_and(|s| s.locked) {
        return;
    }
    let ent = voice_ui_entity(window_id, cx);
    if ent.read(cx).note_title_input.is_some() {
        sync_voice_note_dictation_and_notes(&ent, service, window, cx);
        return;
    }

    let mk = |ph: &'static str, max_len: usize, w: &mut Window, cx: &mut App| {
        cx.new(|cx| cloak_ui_kit::capped_input(w, cx, ph, max_len))
    };
    let title_inp = mk("Note title (e.g. Weekly design sync)", 256, window, cx);
    let transcript_inp = mk(
        "Dictate on-device, import a local WAV, or enter transcript text to seal...",
        32_768,
        window,
        cx,
    );
    let wav_inp = mk(
        "Choose a PCM .wav recording (RIFF/WAVE under 32 MB)…",
        4_096,
        window,
        cx,
    );
    let search_inp = mk("Filter encrypted voice notes...", 256, window, cx);

    let snap = service.voice_snapshot();
    let loaded_notes = service.voice_list_notes();
    ent.update(cx, |st, cx| {
        if st.note_title_input.is_none() {
            st.note_title_input = Some(title_inp);
            st.note_transcript_input = Some(transcript_inp);
            st.note_wav_path_input = Some(wav_inp);
            st.note_search_input = Some(search_inp);
            st.notes_loaded = true;
            st.last_notes_revision = snap.notes_revision;
            match loaded_notes {
                Ok(list) => {
                    st.notes = list;
                    st.notes_error = None;
                }
                Err(err) => st.notes_error = Some(err),
            }
            cx.notify();
        }
    });
}

/// Syncs live Voice Note dictation (preserving manual edits & fast one-shot completions) and
/// automatically reloads `voice-inbox.sqlite3` whenever `notes_revision` advances.
fn sync_voice_note_dictation_and_notes(
    ent: &Entity<VoiceUiState>,
    service: &DesktopService,
    window: &mut Window,
    cx: &mut App,
) {
    if service.snapshot().is_ok_and(|s| s.locked) {
        return;
    }
    let snap = service.voice_snapshot();
    let (needs_reload, active_gen, transcript_inp, last_synced) = {
        let st = ent.read(cx);
        (
            st.notes_loaded && st.last_notes_revision != snap.notes_revision,
            st.note_dictation_gen,
            st.note_transcript_input.clone(),
            st.last_synced_note_draft.clone(),
        )
    };
    if needs_reload {
        let list_res = service.voice_list_notes();
        ent.update(cx, |st, cx| {
            st.last_notes_revision = snap.notes_revision;
            match list_res {
                Ok(items) => {
                    st.notes = items;
                    st.notes_error = None;
                    if let Some(sel) = st.selected_note.as_ref() {
                        let id = sel.id;
                        st.selected_note = st.notes.iter().find(|n| n.id == id).cloned();
                    }
                }
                Err(err) => st.notes_error = Some(err),
            }
            cx.notify();
        });
    }
    let (Some(dict_gen), Some(tr_inp)) = (active_gen, transcript_inp) else {
        return;
    };
    let current = tr_inp.read(cx).value().to_string();
    match &snap.dictation_state {
        DictationState::Listening {
            composed_draft,
            generation,
            ..
        } if *generation == dict_gen => {
            if current != last_synced {
                service.voice_sync_live_draft(dict_gen, &current);
                ent.update(cx, |st, _| st.last_synced_note_draft = current);
            } else if composed_draft != &last_synced {
                let next = composed_draft.clone();
                tr_inp.update(cx, |inp, cx| inp.set_value(next.clone(), window, cx));
                ent.update(cx, |st, _| st.last_synced_note_draft = next);
            }
        }
        DictationState::Idle => {
            if let Some((done_gen, final_draft)) = &snap.dictation_last_completed
                && *done_gen == dict_gen
                && current == last_synced
                && final_draft != &last_synced
            {
                let next = final_draft.clone();
                tr_inp.update(cx, |inp, cx| inp.set_value(next.clone(), window, cx));
                ent.update(cx, |st, _| st.last_synced_note_draft = next);
            }
            ent.update(cx, |st, _| st.note_dictation_gen = None);
        }
        DictationState::Error { .. } | DictationState::Listening { .. } => {
            ent.update(cx, |st, _| st.note_dictation_gen = None);
        }
    }
}

fn format_duration_secs(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        secs.min(359_999.0).round() as u64
    } else {
        0
    };
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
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

fn progress_bar(percent: u64, tone: NoticeTone, cx: &App) -> Div {
    let pct_f = (percent.min(100) as f32) / 100.0;
    div()
        .w_full()
        .h(px(4.))
        .rounded_full()
        .bg(cx.theme().secondary)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(pct_f))
                .rounded_full()
                .bg(rgb(tone.border_hex(cx.theme().is_dark()))),
        )
}

fn dismissible_notice_row(
    tone: NoticeTone,
    title: &'static str,
    msg: String,
    dismiss_id: Option<&'static str>,
    on_dismiss: Option<impl Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
    cx: &App,
) -> Div {
    let row = h_flex().w_full().min_w_0().gap_2().items_start().child(
        div()
            .flex_1()
            .min_w_0()
            .child(notice_banner(tone, title, Some(msg.into()), cx)),
    );
    if let (Some(id), Some(cb)) = (dismiss_id, on_dismiss) {
        row.child(act_btn(id, "Dismiss", Btn::Ghost, cb))
    } else {
        row
    }
}

struct VoiceNoteComposerArgs<'a> {
    snap: &'a VoiceDomainSnapshot,
    wav_importing: bool,
    is_note_dictating: bool,
    break_mode: BreakUiMode,
    title_inp: Option<Entity<InputState>>,
    transcript_inp: Option<Entity<InputState>>,
    wav_inp: Option<Entity<InputState>>,
}

struct VoiceNotesSectionArgs<'a> {
    snap: &'a VoiceDomainSnapshot,
    live_notes: &'a [VoiceNote],
    notes_error: Option<&'a str>,
    selected_note: Option<&'a VoiceNote>,
    summarizing_id: Option<Uuid>,
    wav_importing: bool,
    note_dictation_gen: Option<u64>,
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
        if self.service.snapshot().is_ok_and(|s| s.locked) {
            return;
        }
        let rev = self.service.voice_snapshot().notes_revision;
        let list_res = self.service.voice_list_notes();
        let reopened = select_id.and_then(|id| self.service.voice_reopen_note(id).ok());
        let ent = voice_ui_entity(&self.window_id, cx);
        ent.update(cx, |st, cx| {
            st.notes_loaded = true;
            st.last_notes_revision = rev;
            match list_res {
                Ok(items) => {
                    st.notes = items;
                    st.notes_error = None;
                }
                Err(err) => st.notes_error = Some(err),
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
            let break_mode = self.break_ui_mode(cx);
            let local_ui = local_ui_entity(&self.window_id, cx);
            let u = local_ui.read(cx);
            (break_mode, u.narrow_320_preview, u.voice_translate_pair)
        };

        let voice_ui = voice_ui_entity(&self.window_id, cx);
        if voice_ui.read(cx).last_policy_epoch != sess.policy_epoch {
            let _ = self.service.voice_enforce_policy_teardown();
            voice_ui.update(cx, |st, _| st.last_policy_epoch = sess.policy_epoch);
        }

        let snap = self.service.voice_snapshot();

        let (
            notes_raw,
            notes_error,
            selected_note,
            summarizing_id,
            wav_importing,
            note_dictation_gen,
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
                st.note_dictation_gen,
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
        let win_id_mount = self.window_id.clone();
        let svc_mount = self.service.clone();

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
            .child(self.render_speech_output_section(&snap, &sess, online_ok, cx))
            .child(self.render_dictation_section(&snap, note_dictation_gen, &transcript_inp, cx))
            .child(self.render_voice_notes_section(
                VoiceNotesSectionArgs {
                    snap: &snap,
                    live_notes: &notes_raw,
                    notes_error: notes_error.as_deref(),
                    selected_note: selected_note.as_ref(),
                    summarizing_id,
                    wav_importing,
                    note_dictation_gen,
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
            .child(self.render_offline_translate_section(translate_engine, translate_pair, cx))
    }

    fn render_speech_output_section(
        &self,
        snap: &VoiceDomainSnapshot,
        sess: &crate::state::AppSession,
        online_ok: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pack_ready = snap.pack_installed;
        let (pack_badge, pack_tone, pack_detail, bar_pct) = match &snap.pack_state {
            VoicePackState::NotInstalled => (
                "Not installed".to_owned(),
                NoticeTone::Neutral,
                format!(
                    "{} · {} pinned SHA-256 files ({}) · Voice {SUPERTONIC_VOICE_NAME}",
                    snap.speech_output_capability.engine_label,
                    snap.pack_file_count,
                    format_bytes(snap.pack_total_bytes),
                ),
                None,
            ),
            VoicePackState::Downloading {
                downloaded_bytes,
                total_bytes,
                current_file,
            } => {
                let pct = if *total_bytes > 0 {
                    (((u128::from(*downloaded_bytes)) * 100) / u128::from(*total_bytes)).min(100)
                        as u64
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
                    Some((pct, NoticeTone::InfoBlue)),
                )
            }
            VoicePackState::Paused {
                downloaded_bytes,
                total_bytes,
            } => {
                let pct = if *total_bytes > 0 {
                    (((u128::from(*downloaded_bytes)) * 100) / u128::from(*total_bytes)).min(100)
                        as u64
                } else {
                    0
                };
                (
                    format!("Paused ({pct}%)"),
                    NoticeTone::SecurityOrange,
                    format!(
                        "{} / {} saved on disk — resume anytime when online.",
                        format_bytes(*downloaded_bytes),
                        format_bytes(*total_bytes)
                    ),
                    Some((pct, NoticeTone::SecurityOrange)),
                )
            }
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
                None,
            ),
            VoicePackState::Failed { reason } => (
                "Install failed".to_owned(),
                NoticeTone::ErrorRed,
                end_truncate(reason, 120),
                None,
            ),
        };

        let sample_active = matches!(
            &snap.playback_state,
            PlaybackState::Synthesizing { turn_id } | PlaybackState::Playing { turn_id }
            if turn_id == SAMPLE_TURN_ID
        );
        let audio_backend_label = snap
            .speech_output_capability
            .audio_backend
            .clone()
            .unwrap_or_else(|| "No local audio player found".to_owned());
        let runtime_status = if snap.speech_output_capability.synthesis_runtime_ready {
            if snap.speech_output_capability.audio_backend.is_some() {
                "Built-in ONNX Runtime ready (in-process · offline)"
            } else {
                "Built-in ONNX Runtime ready; no local audio player detected"
            }
        } else {
            "Offline synthesis runtime unavailable"
        };

        let controls =
            self.render_pack_controls(snap, pack_badge, pack_tone, online_ok, sample_active, cx);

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
                    "Verified 7-file SHA-256 neural read-aloud pack. Already-installed packs \
                     keep working 100% offline in Local only and Offline Session."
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
            .when_some(bar_pct, |el, (pct, tone)| {
                el.child(progress_bar(pct, tone, cx))
            })
            .when(pack_ready && !snap.synthesis_available, |el| {
                let msg = snap
                    .speech_output_capability
                    .unavailable_reason
                    .clone()
                    .unwrap_or_else(|| {
                        "Offline synthesis playback is not ready on this host yet.".to_owned()
                    });
                el.child(notice_banner(
                    NoticeTone::Neutral,
                    "Local Audio Output Unavailable",
                    Some(msg.into()),
                    cx,
                ))
            })
            .when_some(playback_notice, |el, (tone, msg, dismissible)| {
                el.child(dismissible_notice_row(
                    tone,
                    "Speech Output Status",
                    msg,
                    dismissible.then_some("voice-playback-err-dismiss"),
                    dismissible.then(|| {
                        cx.listener(|this, _, _, cx| {
                            this.service.voice_dismiss_playback_error();
                            cx.notify();
                        })
                    }),
                    cx,
                ))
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

    fn render_pack_controls(
        &self,
        snap: &VoiceDomainSnapshot,
        pack_badge: String,
        pack_tone: NoticeTone,
        online_ok: bool,
        sample_active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let base = row_wrap()
            .flex_shrink_0()
            .child(status_pill(pack_badge, pack_tone, cx));
        match &snap.pack_state {
            VoicePackState::NotInstalled => base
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
            VoicePackState::Downloading { .. } => base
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
                            "Cancelled Supertonic 3 download and removed incomplete files.".into(),
                            cx,
                        );
                    }),
                ))
                .into_any_element(),
            VoicePackState::Paused { .. } => base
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
                            "Cleared incomplete Supertonic 3 download files.".into(),
                            cx,
                        );
                    }),
                ))
                .into_any_element(),
            VoicePackState::Ready { .. } => base
                .child(btn(
                    "voice-supertonic-sample",
                    if sample_active {
                        "Stop Sample"
                    } else if snap.synthesis_available {
                        "Play Sample"
                    } else {
                        "Audio Backend Missing"
                    },
                    Btn::Primary,
                    !sample_active && !snap.synthesis_available,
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
                                .voice_speak_text(SAMPLE_TURN_ID, SAMPLE_READ_ALOUD_TEXT)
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
                        if this.service.voice_verify_and_update_pack_state() {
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
            VoicePackState::Failed { .. } => base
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
        }
    }

    fn render_dictation_section(
        &self,
        snap: &VoiceDomainSnapshot,
        note_dictation_gen: Option<u64>,
        transcript_inp: &Option<Entity<InputState>>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let cap = &snap.dictation_capability;
        let (listening, live_preview, is_note_owned) = match &snap.dictation_state {
            DictationState::Listening {
                live_transcript,
                generation,
                ..
            } => (
                true,
                (!live_transcript.is_empty()).then(|| live_transcript.clone()),
                note_dictation_gen == Some(*generation),
            ),
            _ => (false, None, false),
        };
        let (pill_label, pill_tone) = if listening {
            ("Listening on device", NoticeTone::InfoBlue)
        } else if snap.live_mic_available {
            ("Ready on this device", NoticeTone::LiveGreen)
        } else if cap.os == "linux" {
            ("Unavailable on Linux", NoticeTone::SecurityOrange)
        } else {
            ("Runtime not bundled", NoticeTone::Neutral)
        };
        let unavailable_btn_label = if cap.os == "linux" {
            "Unavailable on Linux"
        } else {
            "Runtime not bundled"
        };

        let tr_for_start = transcript_inp.clone();
        let tr_for_stop = transcript_inp.clone();
        let tr_for_cancel = transcript_inp.clone();
        let controls = row_wrap()
            .flex_shrink_0()
            .child(status_pill(pill_label, pill_tone, cx))
            .when(listening, |row| {
                row.child(act_btn(
                    "voice-dictation-stop",
                    "Stop",
                    Btn::Primary,
                    cx.listener(move |this, _, window, cx| {
                        let final_draft = this.service.voice_stop_dictation();
                        if is_note_owned && let Some(tr) = &tr_for_stop {
                            tr.update(cx, |i, cx| i.set_value(final_draft.clone(), window, cx));
                        }
                        voice_ui_entity(&this.window_id, cx).update(cx, |st, _| {
                            if is_note_owned {
                                st.last_synced_note_draft = final_draft.clone();
                            }
                            st.note_dictation_gen = None;
                        });
                        this.set_local_status_notice("On-device dictation stopped.".into(), cx);
                    }),
                ))
                .child(act_btn(
                    "voice-dictation-cancel",
                    "Cancel",
                    Btn::Ghost,
                    cx.listener(move |this, _, window, cx| {
                        let restored = this.service.voice_cancel_dictation();
                        if is_note_owned && let Some(tr) = &tr_for_cancel {
                            tr.update(cx, |i, cx| i.set_value(restored, window, cx));
                        }
                        voice_ui_entity(&this.window_id, cx).update(cx, |st, _| {
                            st.note_dictation_gen = None;
                            st.last_synced_note_draft.clear();
                        });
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
                    pick(
                        snap.live_mic_available,
                        "Dictate Note",
                        unavailable_btn_label,
                    ),
                    Btn::Ghost,
                    !snap.live_mic_available,
                    cx.listener(move |this, _, _, cx| {
                        let prefix = tr_for_start
                            .as_ref()
                            .map(|i| i.read(cx).value().to_string())
                            .unwrap_or_default();
                        match this.service.voice_start_dictation(&prefix) {
                            Ok(DictationState::Listening {
                                generation,
                                composed_draft,
                                ..
                            }) => {
                                voice_ui_entity(&this.window_id, cx).update(cx, |st, _| {
                                    st.note_dictation_gen = Some(generation);
                                    st.last_synced_note_draft = composed_draft;
                                    st.pending_source = VoiceNoteSource::LiveMic;
                                });
                                this.set_local_status_notice(
                                    "Listening on device — streaming into Voice Note transcript."
                                        .into(),
                                    cx,
                                );
                            }
                            Ok(_) => {}
                            Err(err) => this.set_local_status_notice(err, cx),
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
                "2. On-Device Dictation · Chat Composer & Voice Notes",
                Some(
                    "Captures your active draft before listening so dictated text appends \
                     cleanly and never clobbers existing text."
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
            .when_some(live_preview, |el, preview| {
                el.child(notice_banner(
                    NoticeTone::InfoBlue,
                    "Live On-Device Transcript",
                    Some(end_truncate(&preview, 180).into()),
                    cx,
                ))
            })
            .when(cap.os == "linux" && dictation_err.is_none(), |el| {
                let reason = cap.unavailable_reason.clone().unwrap_or_else(|| {
                    "On-device dictation is not yet available on Linux.".to_owned()
                });
                el.child(notice_banner(
                    NoticeTone::SecurityOrange,
                    "Linux On-Device Dictation Status",
                    Some(reason.into()),
                    cx,
                ))
            })
            .when_some(dictation_err, |el, err| {
                el.child(dismissible_notice_row(
                    NoticeTone::SecurityOrange,
                    "On-Device Dictation Notice",
                    err,
                    Some("voice-dictation-err-dismiss"),
                    Some(cx.listener(|this, _, _, cx| {
                        this.service.voice_dismiss_dictation_error();
                        cx.notify();
                    })),
                    cx,
                ))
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
            note_dictation_gen,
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
        let filtered: Vec<VoiceNote> = notes_for_break_mode(live_notes, break_mode)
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
        let synthesis_ready = snap.synthesis_available;
        let is_note_dictating = matches!(
            snap.dictation_state,
            DictationState::Listening { generation, .. } if note_dictation_gen == Some(generation)
        );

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
            .child(self.render_voice_note_composer_card(
                VoiceNoteComposerArgs {
                    snap,
                    wav_importing,
                    is_note_dictating,
                    break_mode,
                    title_inp,
                    transcript_inp,
                    wav_inp,
                },
                cx,
            ))
            .when_some(search_inp, |el, inp| {
                el.child(Input::new(&inp).id("voice-notes-search-input").w_full())
            })
            .child(render_virtual_or_empty(
                filtered,
                (
                    "voice-notes-empty",
                    "No encrypted voice notes saved yet",
                    "Save a dictated memo or imported WAV transcript above. \
                     Notes are encrypted with SecretStore before writing to voice-inbox.sqlite3.",
                    None,
                ),
                "voice-notes-virtual-list",
                (if narrow_320 { 148.0 } else { 86.0 }, 300.0),
                notes_scroll,
                cx,
                move |_this, note, _ix, _win, cx| {
                    let note_clone = note.clone();
                    let note_id = note.id;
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
                        end_truncate(&note.title, if narrow_320 { 28 } else { 58 }),
                        meta,
                        row_wrap()
                            .flex_shrink_0()
                            .child(act_btn(
                                format!("voice-note-open-{note_id}"),
                                pick(is_selected, "Reopened", "Open"),
                                if is_selected {
                                    Btn::Primary
                                } else {
                                    Btn::Ghost
                                },
                                cx.listener(move |this, _, _, cx| {
                                    if break_mode != BreakUiMode::Normal {
                                        let preview = note_clone.clone();
                                        voice_ui_entity(&this.window_id, cx).update(
                                            cx,
                                            |st, cx| {
                                                st.selected_note = Some(preview);
                                                cx.notify();
                                            },
                                        );
                                        return;
                                    }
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
                                if is_speaking {
                                    Btn::Primary
                                } else {
                                    Btn::Ghost
                                },
                                !synthesis_ready && !is_speaking,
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
            .when_some(selected_note.cloned(), |el, note| {
                el.child(self.render_selected_voice_note_card(note, summarizing_id, break_mode, cx))
            })
    }

    fn render_voice_note_composer_card(
        &self,
        args: VoiceNoteComposerArgs<'_>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let VoiceNoteComposerArgs {
            snap,
            wav_importing,
            is_note_dictating,
            break_mode,
            title_inp,
            transcript_inp,
            wav_inp,
        } = args;
        let locked = self.session.read(cx).locked;
        let tr_for_dictate = transcript_inp.clone();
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
            .when_some(wav_inp, |c, inp| {
                let wav_inp_click = inp.clone();
                let wav_inp_browse = inp.clone();
                let title_for_wav = title_inp.clone();
                let trans_for_wav = transcript_inp.clone();
                let browse_disabled = wav_importing || locked || break_mode != BreakUiMode::Normal;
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
                            "voice-note-browse-wav-btn",
                            "Browse…",
                            Btn::Ghost,
                            browse_disabled,
                            cx.listener(move |this, _, window, cx| {
                                if this.service.snapshot().is_ok_and(|s| s.locked)
                                    || this.is_any_break_ui_active(cx)
                                {
                                    return;
                                }
                                let inp_c = wav_inp_browse.clone();
                                let win_handle = window.window_handle();
                                let rx = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some("Choose a PCM WAV recording".into()),
                                });
                                cx.spawn(async move |weak, cx| {
                                    let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
                                    let Some(path) = picked.and_then(|mut v| v.pop()) else {
                                        return;
                                    };
                                    let display = path.to_string_lossy().into_owned();
                                    let _ = cx.update_window(win_handle, |_, window, cx| {
                                        let allowed = weak
                                            .update(cx, |w, cx| {
                                                !w.session.read(cx).locked
                                                    && !w.is_any_break_ui_active(cx)
                                            })
                                            .unwrap_or(false);
                                        if allowed {
                                            inp_c.update(cx, |st, cx| {
                                                st.set_value(display, window, cx);
                                            });
                                        }
                                    });
                                    let _ = weak.update(cx, |_, cx| cx.notify());
                                })
                                .detach();
                            }),
                        ))
                        .child(btn(
                            "voice-note-import-wav-btn",
                            if wav_importing {
                                "Transcribing WAV..."
                            } else if snap.local_wav_import_available {
                                "Import Local WAV"
                            } else if snap.dictation_capability.os == "linux" {
                                "WAV Import (Linux N/A)"
                            } else {
                                "WAV Import (Runtime N/A)"
                            },
                            Btn::Ghost,
                            wav_importing
                                || !snap.local_wav_import_available
                                || self.session.read(cx).locked
                                || self.is_any_break_ui_active(cx),
                            cx.listener(move |this, _, window, cx| {
                                if this.service.snapshot().is_ok_and(|s| s.locked)
                                    || this.is_any_break_ui_active(cx)
                                {
                                    return;
                                }
                                let raw_path = wav_inp_click.read(cx).value().trim().to_owned();
                                if raw_path.is_empty() {
                                    return this.set_local_status_notice(
                                        "Choose or enter a local PCM WAV file path to import."
                                            .into(),
                                        cx,
                                    );
                                }
                                this.trigger_local_wav_import(
                                    PathBuf::from(raw_path),
                                    title_for_wav.clone(),
                                    trans_for_wav.clone(),
                                    window,
                                    cx,
                                );
                            }),
                        )),
                )
            })
            .child(
                wrap_bar()
                    .child({
                        let t_save = title_inp;
                        let tr_save = transcript_inp;
                        act_btn(
                            "voice-note-save-btn",
                            "Save Encrypted Note",
                            Btn::Primary,
                            cx.listener(move |this, _, window, cx| {
                                if this.service.snapshot().is_ok_and(|s| s.locked)
                                    || this.is_any_break_ui_active(cx)
                                {
                                    return;
                                }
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
                                let (source, duration) = {
                                    let ent = voice_ui_entity(&this.window_id, cx);
                                    let st = ent.read(cx);
                                    (st.pending_source, st.pending_duration_secs)
                                };
                                match this
                                    .service
                                    .voice_save_note(None, title, duration, source, transcript)
                                {
                                    Ok(saved) => {
                                        let _ = this.service.voice_stop_dictation();
                                        if let Some(i) = &t_save {
                                            i.update(cx, |s, cx| s.set_value("", window, cx));
                                        }
                                        if let Some(i) = &tr_save {
                                            i.update(cx, |s, cx| s.set_value("", window, cx));
                                        }
                                        voice_ui_entity(&this.window_id, cx).update(cx, |st, _| {
                                            st.pending_source = VoiceNoteSource::LiveMic;
                                            st.pending_duration_secs = 0.0;
                                            st.note_dictation_gen = None;
                                            st.last_synced_note_draft.clear();
                                            st.wav_import_gen = st.wav_import_gen.saturating_add(1);
                                            st.wav_importing = false;
                                        });
                                        let saved_title = saved.title.clone();
                                        this.reload_voice_notes_state(Some(saved.id), cx);
                                        this.set_local_status_notice(
                                            format!(
                                                "Encrypted and saved '{saved_title}' to \
                                                 voice-inbox.sqlite3."
                                            ),
                                            cx,
                                        );
                                    }
                                    Err(err) => this.set_local_status_notice(err, cx),
                                }
                            }),
                        )
                    })
                    .child(btn(
                        "voice-note-dictate-btn",
                        if is_note_dictating {
                            "Stop Dictating"
                        } else if snap.live_mic_available {
                            "Dictate Note"
                        } else if snap.dictation_capability.os == "linux" {
                            "Dictate (Linux N/A)"
                        } else {
                            "Dictate (Runtime N/A)"
                        },
                        if is_note_dictating {
                            Btn::Primary
                        } else {
                            Btn::Ghost
                        },
                        !snap.live_mic_available && !is_note_dictating,
                        cx.listener(move |this, _, window, cx| {
                            if is_note_dictating {
                                let final_draft = this.service.voice_stop_dictation();
                                if let Some(tr) = &tr_for_dictate {
                                    tr.update(cx, |i, cx| {
                                        i.set_value(final_draft.clone(), window, cx);
                                    });
                                }
                                voice_ui_entity(&this.window_id, cx).update(cx, |st, _| {
                                    st.last_synced_note_draft = final_draft.clone();
                                    st.note_dictation_gen = None;
                                });
                                this.set_local_status_notice(
                                    "Stopped note dictation; transcript preserved.".into(),
                                    cx,
                                );
                                return;
                            }
                            let prefix = tr_for_dictate
                                .as_ref()
                                .map(|i| i.read(cx).value().to_string())
                                .unwrap_or_default();
                            match this.service.voice_start_dictation(&prefix) {
                                Ok(DictationState::Listening {
                                    generation,
                                    composed_draft,
                                    ..
                                }) => {
                                    voice_ui_entity(&this.window_id, cx).update(cx, |st, _| {
                                        st.note_dictation_gen = Some(generation);
                                        st.last_synced_note_draft = composed_draft;
                                        st.pending_source = VoiceNoteSource::LiveMic;
                                    });
                                    this.set_local_status_notice(
                                        "Listening on device for encrypted Voice Note...".into(),
                                        cx,
                                    );
                                }
                                Ok(_) => {}
                                Err(err) => this.set_local_status_notice(err, cx),
                            }
                        }),
                    ))
                    .child(act_btn(
                        "voice-note-reload-btn",
                        "Reload from Disk",
                        Btn::Ghost,
                        cx.listener(|this, _, _, cx| {
                            this.reload_voice_notes_state(None, cx);
                            this.set_local_status_notice(
                                "Reloaded encrypted voice notes from voice-inbox.sqlite3.".into(),
                                cx,
                            );
                        }),
                    )),
            )
    }

    fn render_selected_voice_note_card(
        &self,
        note: VoiceNote,
        summarizing_id: Option<Uuid>,
        break_mode: BreakUiMode,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let note_id = note.id;
        let note_for_chat = format!(
            "Here is my offline voice note (\"{}\"):\n\n{}",
            note.title, note.transcript
        );
        let is_sum = summarizing_id == Some(note_id);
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
                                    .child(note.title),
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
                            .child(btn(
                                "voice-note-detail-summarize",
                                pick(is_sum, "Summarizing...", "Summarize (127.0.0.1)"),
                                Btn::Primary,
                                is_sum || break_mode != BreakUiMode::Normal,
                                cx.listener(move |this, _, _, cx| {
                                    this.trigger_local_voice_note_summary(note_id, cx);
                                }),
                            ))
                            .child(act_btn(
                                "voice-note-detail-open-chat",
                                "Open in Chat",
                                Btn::Ghost,
                                cx.listener(move |this, _, window, cx| {
                                if this.service.snapshot().is_ok_and(|s| s.locked)
                                    || this.is_any_break_ui_active(cx)
                                {
                                    return;
                                }
                                    let draft = note_for_chat.clone();
                                    this.set_chat_draft(draft, window, cx);
                                    this.select_sphere(CloakSphere::Chat, window, cx);
                                }),
                            ))
                            .child(act_btn(
                                "voice-note-detail-close",
                                "Close",
                                Btn::Ghost,
                                cx.listener(|this, _, _, cx| {
                                    voice_ui_entity(&this.window_id, cx).update(cx, |st, cx| {
                                        st.selected_note = None;
                                        cx.notify();
                                    });
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .when_some(note.local_summary, |card, summary| {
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
                    c.child(col().children(
                        note.action_items
                            .iter()
                            .map(|item| quiet_value(format!("• {item}"), cx)),
                    ))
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
            )
    }

    pub(crate) fn on_voice_ui_session_locked(&self, cx: &mut App) {
        let Some(ent) = cx
            .try_global::<VoiceUiGlobal>()
            .and_then(|g| g.inner.windows.get(&self.window_id).cloned())
        else {
            return;
        };
        ent.update(cx, |st, cx| {
            st.wav_import_gen = st.wav_import_gen.saturating_add(1);
            st.summary_gen = st.summary_gen.saturating_add(1);
            st.wav_importing = false;
            st.summarizing_note_id = None;
            st.notes.clear();
            st.selected_note = None;
            st.notes_error = None;
            st.last_synced_note_draft.clear();
            st.note_dictation_gen = None;
            st.notes_loaded = false;
            st.note_title_input = None;
            st.note_transcript_input = None;
            st.note_wav_path_input = None;
            st.note_search_input = None;
            cx.notify();
        });
    }

    fn trigger_local_wav_import(
        &mut self,
        path: PathBuf,
        title_inp: Option<Entity<InputState>>,
        transcript_inp: Option<Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (locked, expected_sgen) = {
            let s = self.session.read(cx);
            (s.locked, s.service_generation)
        };
        if locked || self.is_any_break_ui_active(cx) {
            return;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Imported Voice Note")
            .to_owned();
        let ent = voice_ui_entity(&self.window_id, cx);
        let wav_gen = ent.update(cx, |st, cx| {
            st.wav_import_gen = st.wav_import_gen.saturating_add(1);
            st.wav_importing = true;
            cx.notify();
            st.wav_import_gen
        });
        let rx = self.service.voice_spawn_transcribe_local_wav(path);
        let win_handle = window.window_handle();
        cx.spawn(async move |weak_self, cx| {
            let recv_res = rx.recv().await;
            let _ = cx.update_window(win_handle, |_, w, cx| {
                let _ = weak_self.update(cx, |this, cx| {
                    let ent = voice_ui_entity(&this.window_id, cx);
                    if ent.read(cx).wav_import_gen != wav_gen {
                        return;
                    }
                    ent.update(cx, |st, _| st.wav_importing = false);
                    let now_ok = {
                        let s = this.session.read(cx);
                        !s.locked
                            && s.service_generation == expected_sgen
                            && !this.is_any_break_ui_active(cx)
                    };
                    if !now_ok {
                        cx.notify();
                        return;
                    }
                    let Ok(res) = recv_res else {
                        this.set_local_status_notice(
                            "Local WAV transcription ended unexpectedly.".into(),
                            cx,
                        );
                        return;
                    };
                    match res {
                        Ok(done) => {
                            if let Some(ti) = &title_inp
                                && ti.read(cx).value().trim().is_empty()
                            {
                                ti.update(cx, |i, cx| i.set_value(stem, w, cx));
                            }
                            if let Some(tri) = &transcript_inp {
                                tri.update(cx, |i, cx| i.set_value(done.transcript, w, cx));
                            }
                            ent.update(cx, |st, _| {
                                st.pending_source = VoiceNoteSource::ImportedAudio;
                                st.pending_duration_secs = done.duration_seconds;
                            });
                            this.set_local_status_notice(
                                "Transcribed local WAV on this device. Click Save Encrypted \
                                 Note to store it."
                                    .into(),
                                cx,
                            );
                        }
                        Err(err) => this.set_local_status_notice(err, cx),
                    }
                });
            });
        })
        .detach();
    }

    fn trigger_local_voice_note_summary(&mut self, note_id: Uuid, cx: &mut Context<Self>) {
        let (locked, expected_sgen) = {
            let s = self.session.read(cx);
            (s.locked, s.service_generation)
        };
        if locked || self.is_any_break_ui_active(cx) {
            return;
        }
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
            let recv_res = rx.recv().await;
            let _ = weak_self.update(cx, |this, cx| {
                let ent = voice_ui_entity(&this.window_id, cx);
                if ent.read(cx).summary_gen != sum_gen {
                    return;
                }
                ent.update(cx, |st, _| st.summarizing_note_id = None);
                let now_ok = {
                    let s = this.session.read(cx);
                    !s.locked
                        && s.service_generation == expected_sgen
                        && !this.is_any_break_ui_active(cx)
                };
                if !now_ok {
                    cx.notify();
                    return;
                }
                let Ok(res) = recv_res else {
                    this.set_local_status_notice(
                        "Local voice note summary ended unexpectedly.".into(),
                        cx,
                    );
                    return;
                };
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
                    Err(err) => this.set_local_status_notice(err, cx),
                }
            });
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
