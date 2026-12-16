//! Pillar 4, Page 1 (`Local -> Voice & Offline Translate`) renderer.

use crate::spheres::local::catalog::friendly_os_name;
use crate::spheres::local::registry::{
    LocalPage, direct_downloads_allowed, local_boundary_pill, local_page_shell,
};
use crate::spheres::local::state::local_ui_entity;
use crate::workspace::WorkspaceWindow;
use cloak_ui_kit::{Btn, PrivacyBadgeTone, action_row, grouped_rows, page_header, pick};
use gpui_kit::*;

impl WorkspaceWindow {
    pub(crate) fn render_local_voice_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sess = self.session.read(cx).clone();
        let caps = self.service.platform_capabilities();
        let (supertonic_ready, pair) = {
            let ui = local_ui_entity(&self.window_id, cx);
            let u = ui.read(cx);
            (u.voice_supertonic_ready, u.voice_translate_pair)
        };
        let online_ok =
            direct_downloads_allowed(sess.security_profile, sess.offline_session_enforced);
        let (tts_engine, stt_engine, translate_engine) = match caps.os {
            "macos" => (
                "Supertonic 3 (CoreML · Apple Neural Engine · idle unload 60s)",
                "FluidAudio / Apple Speech (on-device dictation & Voice Notes)",
                "Apple Translation Framework (offline language packs)",
            ),
            "windows" => (
                "Supertonic ONNX (DirectML / CPU · offline)",
                "Windows Speech local helper (Voice Notes inbox · offline)",
                "Argos / Bergamot local translation pack (offline)",
            ),
            _ => (
                "Supertonic ONNX (Vulkan / CPU · offline; CoreML unavailable on Linux)",
                "Offline speech-to-text is not yet available on Linux",
                "Argos / Bergamot local translation pack (Apple Translation unavailable on Linux)",
            ),
        };

        local_page_shell("local-voice-page")
            .child(page_header(
                "Voice & Offline Translate",
                Some(
                    format!(
                        "Host OS: {} ({}) — honest per-OS engine availability with zero cloud audio upload.",
                        friendly_os_name(caps.os),
                        caps.arch
                    )
                    .into(),
                ),
                Some(local_boundary_pill("On-device audio only", PrivacyBadgeTone::LocalOnly, cx).into_any_element()),
                cx,
            ))
            .child(grouped_rows(
                "voice-engines-group",
                [
                    action_row(
                        "Supertonic Offline TTS",
                        tts_engine,
                        (
                            "voice-supertonic-test",
                            pick(supertonic_ready, "Ready · Test Voice", "Install Voice Pack"),
                            Btn::Primary,
                            !supertonic_ready && !online_ok,
                        ),
                        cx.listener(move |this, _, _, cx| {
                            if supertonic_ready {
                                return this.set_local_status_notice(
                                    "Supertonic offline TTS ready (local synthesis; unloads after 60s idle).".into(),
                                    cx,
                                );
                            }
                            if this.require_local_downloads_allowed(cx) {
                                this.set_local_status_notice(
                                    "Staged verified SHA-256 Supertonic voice pack (preview — no bytes downloaded).".into(),
                                    cx,
                                );
                            }
                        }),
                        cx,
                    ),
                    action_row(
                        "Voice Notes Inbox & Dictation",
                        stt_engine,
                        ("voice-open-inbox", "Open Private Inbox", Btn::Ghost, false),
                        cx.listener(|this, _, _, cx| this.navigate_local_page(LocalPage::Inbox, cx)),
                        cx,
                    ),
                    self.local_choice_row(
                        "Offline Translate",
                        format!("{translate_engine} · Active pair: {pair}"),
                        (
                            "translate-pair",
                            &[
                                ("English -> Spanish (offline)", "English -> Spanish"),
                                ("English -> Japanese (offline)", "English -> Japanese"),
                                ("German -> English (offline)", "German -> English"),
                            ],
                            pair,
                        ),
                        |s, lbl| s.voice_translate_pair = lbl,
                        cx,
                    ),
                ],
                cx,
            ))
    }
}
