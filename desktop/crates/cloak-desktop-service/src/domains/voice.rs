//! 3-OS Local Voice service domain:
//! - Capability A: Speech Output (Supertonic 3 offline TTS, 7-file SHA-256 pins,
//!   `MemoryGovernor` admission, 60-second idle unload, policy-downgrade download teardown,
//!   and narrow per-OS audio playback adapter).
//! - Capability B: On-Device Dictation (honest per-OS availability, `initial_prefix` draft
//!   preservation, live-edit sync, generation-token fencing, zero cloud speech).
//! - Capability C: Encrypted Voice Notes (`voice-inbox.sqlite3` encrypted at rest with
//!   `cloak_core::SecretStore` and `"regents-cloak/voice/v1/{id}"`, strictly `127.0.0.1`
//!   loopback local summarization).

use chrono::Utc;
use cloak_core::memory_governor::{AuxiliaryRuntimeKind, LeasePriority};
use cloak_core::models::{
    DEFAULT_HUGGINGFACE_BASE_URL, ModelError, ModelFileSpec, PARALLEL_DOWNLOAD_THRESHOLD_BYTES,
    download_files_with_cancel, local_weight_search_roots, partial_downloaded_bytes,
};
use cloak_core::security_profile::{DoorRoute, SecurityProfile, check_provisioning_allowed};
use cloak_core::state::CloakConfig;
use cloak_core::storage::{
    PathKeyedCache, ProcessJobObject, SecretStore, configure_child_death_signal,
    make_owner_only_dir, open_regular_file_no_follow, reject_symlink_path,
    set_owner_only_file_permissions,
};
use cloak_core::{DEFAULT_AUXILIARY_IDLE_TIMEOUT, sha256_file_hex};
use cloak_door::{
    LoopbackUpstreamAdapter, StreamEvent, UpstreamAdapter, canonicalize_loopback_to_numeric,
    discover_loopback_servers, is_loopback_url,
};
use ort::{session::Session, value::Tensor};
use rand::Rng;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::domains::workspace_agent::runtime::OffRuntimeServiceHandle;
use crate::service::{DesktopService, wire_to_profile};

/// Hugging Face repository pinned for Supertonic 3 offline neural read-aloud.
pub const SUPERTONIC_REPO: &str = "Supertone/supertonic-3";
/// Exact immutable Git revision pinned for Supertonic 3.
pub const SUPERTONIC_REVISION: &str = "3cadd1ee6394adea1bd021217a0e650ede09a323";
/// Stable local model folder identifier under `<data_dir>/models/`.
pub const SUPERTONIC_MODEL_ID: &str = "supertonic-3";
/// Default Supertonic 3 speaker voice style.
pub const SUPERTONIC_VOICE_NAME: &str = "F1";
/// Default diffusion denoising steps for Supertonic 3 offline synthesis.
pub const SUPERTONIC_DEFAULT_STEPS: usize = 8;
/// Default read-aloud speech speed multiplier.
pub const SUPERTONIC_READ_ALOUD_SPEED: f32 = 1.5;
/// Inter-chunk silence inserted between synthesized text chunks (seconds).
pub const SUPERTONIC_SILENCE_SECONDS: f32 = 0.05;
/// Maximum Latin character chunk length fed per Supertonic 3 inference pass.
pub const SUPERTONIC_MAX_CHUNK_LATIN: usize = 70;
/// Default auxiliary idle eviction timeout (60 seconds).
pub const SUPERTONIC_IDLE_UNLOAD_TIMEOUT: Duration = DEFAULT_AUXILIARY_IDLE_TIMEOUT;
/// Estimated resident memory footprint reserved through `MemoryGovernor` (260 MiB).
pub const SUPERTONIC_ESTIMATED_BYTES: u64 = 260 << 20;
/// Exact byte sum across all 7 pinned Supertonic 3 files.
pub const SUPERTONIC_TOTAL_BYTES: u64 = 398_653_248;

const VOICE_NOTES_DB_FILE: &str = "voice-inbox.sqlite3";
const MAX_WAV_IMPORT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TRANSCRIPT_BYTES: usize = 128_000;
const MAX_TITLE_CHARS: usize = 256;
const WAV_TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(240);
const SYNTH_TIMEOUT: Duration = Duration::from_secs(120);
const DICTATION_STOP_GRACE: Duration = Duration::from_millis(350);
const MAX_CHUNK_DURATION_SECS: f32 = 60.0;

const NO_LOCAL_MODEL_MSG: &str =
    "Download or start a local model on 127.0.0.1 to summarize offline.";
const NOTES_UNREADABLE_MSG: &str =
    "Cloak could not read your voice notes. Restart Cloak, then try again.";
const NOTE_UNSAVED_MSG: &str = "Cloak could not save this voice note. Try again.";
const SUMMARY_UNSAVED_MSG: &str = "Cloak could not save the summary. Try again.";
const TAMPERED_PACK_MSG: &str = "The downloaded Supertonic 3 files changed or failed SHA-256 \
    verification. Download Supertonic 3 again in Local -> Voice.";

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
const WINDOWS_TRANSCRIBE_PS1: &str = concat!(
    "$ErrorActionPreference = 'Stop'\n",
    "try {\n",
    "  Add-Type -AssemblyName System.Speech\n",
    "  [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)\n",
    "  $audio = New-Object System.IO.MemoryStream\n",
    "  [Console]::OpenStandardInput().CopyTo($audio)\n",
    "  $audio.Position = 0\n",
    "  $english = [System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers() |\n",
    "    Where-Object { $_.Culture.TwoLetterISOLanguageName -eq 'en' } | Select-Object -First 1\n",
    "  if (-not $english) { exit 2 }\n",
    "  $engine = New-Object System.Speech.Recognition.SpeechRecognitionEngine($english)\n",
    "  $engine.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar))\n",
    "  $engine.SetInputToWaveStream($audio)\n",
    "  Register-ObjectEvent -InputObject $engine -EventName SpeechRecognized -SourceIdentifier 'CloakPhrase' | Out-Null\n",
    "  Register-ObjectEvent -InputObject $engine -EventName RecognizeCompleted -SourceIdentifier 'CloakFinished' | Out-Null\n",
    "  $engine.RecognizeAsync([System.Speech.Recognition.RecognizeMode]::Multiple)\n",
    "  do {\n",
    "    $event = Wait-Event\n",
    "    Remove-Event -EventIdentifier $event.EventIdentifier\n",
    "    if ($event.SourceIdentifier -eq 'CloakPhrase') {\n",
    "      [Console]::WriteLine($event.SourceEventArgs.Result.Text)\n",
    "    }\n",
    "  } until ($event.SourceIdentifier -eq 'CloakFinished')\n",
    "  if ($event.SourceEventArgs.Error -or $event.SourceEventArgs.Cancelled) { exit 1 }\n",
    "  $engine.Dispose()\n",
    "  $audio.Dispose()\n",
    "} catch { exit 1 }\n"
);

/// Pinned SHA-256 manifest entry for one Supertonic 3 artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupertonicFilePin {
    pub rel_path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Static compile-time pin specification for the authoritative 7-file Supertonic 3 bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticSupertonicPin {
    pub rel_path: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

impl StaticSupertonicPin {
    pub fn to_owned_pin(self) -> SupertonicFilePin {
        SupertonicFilePin {
            rel_path: self.rel_path.to_owned(),
            bytes: self.bytes,
            sha256: self.sha256.to_owned(),
        }
    }
}

const fn pin(rel_path: &'static str, bytes: u64, sha256: &'static str) -> StaticSupertonicPin {
    StaticSupertonicPin {
        rel_path,
        bytes,
        sha256,
    }
}

/// Authoritative 7-file SHA-256 manifest matching `windows/src-tauri/src/supertonic.rs`.
pub const SUPERTONIC_PINS: [StaticSupertonicPin; 7] = [
    pin(
        "onnx/duration_predictor.onnx",
        3_700_147,
        "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db",
    ),
    pin(
        "onnx/text_encoder.onnx",
        36_416_150,
        "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff",
    ),
    pin(
        "onnx/vector_estimator.onnx",
        256_534_781,
        "883ac868ea0275ef0e991524dc64f16b3c0376efd7c320af6b53f5b780d7c61c",
    ),
    pin(
        "onnx/vocoder.onnx",
        101_424_195,
        "085de76dd8e8d5836d6ca66826601f615939218f90e519f70ee8a36ed2a4c4ba",
    ),
    pin(
        "onnx/tts.json",
        8_253,
        "42078d3aef1cd43ab43021f3c54f47d2d75ceb4e75f627f118890128b06a0d09",
    ),
    pin(
        "onnx/unicode_indexer.json",
        277_676,
        "9bf7346e43883a81f8645c81224f786d43c5b57f3641f6e7671a7d6c493cb24f",
    ),
    pin(
        "voice_styles/F1.json",
        292_046,
        "bbdec6ee00231c2c742ad05483df5334cab3b52fda3ba38e6a07059c4563dbc2",
    ),
];

/// Converts Supertonic file pins into `cloak_core::models::ModelFileSpec` download entries.
pub fn supertonic_file_specs(pins: &[SupertonicFilePin]) -> Vec<ModelFileSpec> {
    pins.iter()
        .map(|p| ModelFileSpec {
            path: p.rel_path.clone(),
            remote_path: p.rel_path.clone(),
            source_repo: SUPERTONIC_REPO.to_owned(),
            source_revision: SUPERTONIC_REVISION.to_owned(),
            size: p.bytes,
            sha256: p.sha256.clone(),
        })
        .collect()
}

/// Capability A — Supertonic 3 offline TTS pack installation state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum VoicePackState {
    NotInstalled,
    Downloading {
        downloaded_bytes: u64,
        total_bytes: u64,
        current_file: Option<String>,
    },
    Paused {
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    Ready {
        loaded: bool,
    },
    Failed {
        reason: String,
    },
}

/// Capability A — Active speech synthesis & local audio playback state (fenced by `turn_id`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum PlaybackState {
    Idle,
    Synthesizing { turn_id: String },
    Playing { turn_id: String },
    Error { reason: String },
}

/// Honest per-OS capability summary for Speech Output (Supertonic 3 + local audio playback).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechOutputCapability {
    pub os: String,
    pub engine_label: String,
    pub audio_backend: Option<String>,
    /// True out of the box via the built-in in-process `ort` ONNX Runtime engine (or explicit
    /// `CLOAK_SUPERTONIC_BIN` override if configured).
    pub synthesis_runtime_ready: bool,
    pub unavailable_reason: Option<String>,
}

impl SpeechOutputCapability {
    pub fn for_os(os: &str, _data_dir: &Path) -> Self {
        let engine_label = if explicit_supertonic_override_bin().is_some() {
            "Supertonic 3 (CLOAK_SUPERTONIC_BIN override · offline · 60s idle unload)"
        } else {
            "Supertonic 3 ONNX (in-process · CPU · offline · 60s idle unload)"
        };
        let audio_backend = detect_audio_playback_backend(os);
        let synthesis_runtime_ready = true;
        let unavailable_reason = if audio_backend.is_none() {
            Some(
                "No local audio output backend was detected on this host \
                 (macOS afplay, Windows SoundPlayer, or Linux paplay/aplay required)."
                    .to_owned(),
            )
        } else {
            None
        };
        Self {
            os: os.to_owned(),
            engine_label: engine_label.to_owned(),
            audio_backend,
            synthesis_runtime_ready,
            unavailable_reason,
        }
    }
}

/// Capability B — Honest per-OS on-device dictation capability (never cloud speech).
///
/// Strictly separates OS support, live microphone helper readiness (`live_mic_available`),
/// and offline local WAV import readiness (`local_wav_import_available`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationCapability {
    pub os: String,
    pub os_supported: bool,
    pub live_mic_available: bool,
    pub local_wav_import_available: bool,
    pub engine_name: String,
    pub detail: String,
    pub unavailable_reason: Option<String>,
    pub helper_staged: bool,
}

impl DictationCapability {
    pub fn for_os(os: &str) -> Self {
        Self::for_os_with_data_dir(os, None)
    }

    pub fn for_os_with_data_dir(os: &str, data_dir: Option<&Path>) -> Self {
        let helper_staged = locate_dictation_helper(data_dir).is_some();
        match os {
            "macos" => {
                let unavailable_reason = (!helper_staged).then(|| {
                    "On-device Apple Speech dictation helper (`cloak-dictate`) is not bundled in \
                     this GPUI build yet. Your active draft stays untouched."
                        .to_owned()
                });
                Self {
                    os: os.to_owned(),
                    os_supported: true,
                    live_mic_available: helper_staged,
                    local_wav_import_available: helper_staged,
                    engine_name: "Apple Speech (on-device)".to_owned(),
                    detail: if helper_staged {
                        "On-device macOS dictation via Apple Speech (`cloak-dictate` · \
                         zero cloud audio upload)."
                    } else {
                        "On-device macOS Apple Speech helper (`cloak-dictate`) not bundled yet \
                         (zero cloud speech)."
                    }
                    .to_owned(),
                    unavailable_reason,
                    helper_staged,
                }
            }
            "windows" => {
                let unavailable_reason = (!helper_staged).then(|| {
                    "Live microphone dictation runtime is not bundled in this GPUI build yet \
                     (offline local WAV import via Windows Speech is available in Local -> Voice)."
                        .to_owned()
                });
                Self {
                    os: os.to_owned(),
                    os_supported: true,
                    live_mic_available: helper_staged,
                    local_wav_import_available: true,
                    engine_name: "Windows Speech (local helper)".to_owned(),
                    detail: if helper_staged {
                        "On-device Windows Speech live mic + local WAV transcription \
                         (voice-transcribe.ps1 · zero cloud audio upload)."
                    } else {
                        "Offline local WAV transcription via Windows Speech (voice-transcribe.ps1) \
                         is ready; live microphone dictation runtime is not bundled yet."
                    }
                    .to_owned(),
                    unavailable_reason,
                    helper_staged,
                }
            }
            _ => Self {
                os: os.to_owned(),
                os_supported: false,
                live_mic_available: false,
                local_wav_import_available: false,
                engine_name: "Unavailable on Linux".to_owned(),
                detail: "On-device offline speech-to-text is not yet available on Linux \
                    (no local offline STT worker is staged)."
                    .to_owned(),
                unavailable_reason: Some(
                    "On-device dictation is not yet available on Linux. Cloak waits for a local \
                     offline STT worker and never uses cloud speech."
                        .to_owned(),
                ),
                helper_staged: false,
            },
        }
    }
}

/// Capability B — Live on-device dictation state preserving `initial_prefix`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum DictationState {
    Idle,
    Listening {
        initial_prefix: String,
        live_transcript: String,
        composed_draft: String,
        generation: u64,
    },
    Error {
        reason: String,
    },
}

/// Capability C — Voice Note capture origin (interoperable with `workspace_voice.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceNoteSource {
    LiveMic,
    ImportedAudio,
}

impl VoiceNoteSource {
    pub const fn label(self) -> &'static str {
        match self {
            Self::LiveMic => "Live Mic",
            Self::ImportedAudio => "Imported Audio",
        }
    }
}

/// Capability C — Encrypted Voice Note record stored in `voice-inbox.sqlite3`.
///
/// Field names and serde casing match `windows/src-tauri/src/workspace_voice.rs` exactly so
/// encrypted records are interoperable between `0.11.5` Windows/Linux and GPUI desktop builds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceNote {
    pub id: Uuid,
    pub title: String,
    pub created: String,
    pub duration_seconds: f64,
    pub source: VoiceNoteSource,
    pub transcript: String,
    pub local_summary: Option<String>,
    pub action_items: Vec<String>,
    pub model_used: Option<String>,
}

/// Output of on-device PCM WAV transcription including parsed audio duration.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscribedWav {
    pub transcript: String,
    pub duration_seconds: f64,
}

/// Read-only, strictly side-effect-free snapshot of all 3 Local Voice capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDomainSnapshot {
    pub pack_state: VoicePackState,
    pub playback_state: PlaybackState,
    /// Verified 7-file Supertonic 3 weights present on disk.
    pub pack_installed: bool,
    /// True ONLY when verified weights, local synthesis runtime, and OS audio backend are all ready.
    pub synthesis_available: bool,
    /// True ONLY when an on-device live-microphone dictation helper is actually present on this host.
    pub live_mic_available: bool,
    /// True when offline local PCM WAV transcription is available (distinct from live microphone).
    pub local_wav_import_available: bool,
    pub speech_output_capability: SpeechOutputCapability,
    pub dictation_capability: DictationCapability,
    pub dictation_state: DictationState,
    /// Most recent cleanly completed dictation `(generation, composed_draft)` so fast
    /// one-shot dictation helpers never drop their final transcript before the next UI frame.
    pub dictation_last_completed: Option<(u64, String)>,
    pub pack_total_bytes: u64,
    pub pack_file_count: usize,
    pub idle_unload_secs: u64,
    pub voice_notes_db_path: PathBuf,
    pub notes_revision: u64,
}

/// Appends dictated `transcript` cleanly onto `initial_prefix` without ever clobbering the user's
/// active Chat draft (exact parity with `VoiceText.swift::merge(prefix:transcript:)`).
pub fn compose_dictated_draft(initial_prefix: &str, transcript: &str) -> String {
    let cleaned = transcript.trim();
    if cleaned.is_empty() {
        return initial_prefix.to_owned();
    }
    if initial_prefix.is_empty() {
        return cleaned.to_owned();
    }
    if initial_prefix
        .chars()
        .last()
        .is_some_and(char::is_whitespace)
    {
        format!("{initial_prefix}{cleaned}")
    } else {
        format!("{initial_prefix} {cleaned}")
    }
}

/// Strips markdown, fenced code blocks, and `<think>` blocks for natural offline read-aloud.
pub fn spoken_text_from_markdown(markdown: &str) -> String {
    let trimmed = markdown.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let no_think = strip_delimited_blocks(trimmed, "<think>", "</think>", " ");
    let no_fences = strip_fenced_code_blocks(&no_think);
    let mut lines_out = Vec::new();
    for raw_line in no_fences.lines() {
        let line = raw_line.trim();
        if line.is_empty() || is_horizontal_rule(line) {
            continue;
        }
        let inline = clean_inline_markdown(strip_heading_or_quote_or_bullet(line));
        let collapsed = inline.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() && collapsed != "." {
            lines_out.push(collapsed);
        }
    }
    let normalized = lines_out.join(". ").replace("..", ".").replace(". .", ".");
    let final_txt = normalized.trim();
    if final_txt == "." {
        String::new()
    } else {
        final_txt.to_owned()
    }
}

fn strip_delimited_blocks(input: &str, open: &str, close: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find(open) {
        out.push_str(&rest[..start]);
        let after = &rest[start + open.len()..];
        if let Some(end) = after.find(close) {
            out.push_str(replacement);
            rest = &after[end + close.len()..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn strip_fenced_code_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_fence = false;
    for line in input.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            if in_fence {
                out.push_str("\nCode block omitted.\n");
            }
            continue;
        }
        if !in_fence {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn is_horizontal_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3 && compact.chars().all(|c| matches!(c, '-' | '*' | '_'))
}

fn strip_heading_or_quote_or_bullet(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix('>') {
            line = rest.trim_start();
            continue;
        }
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            line = trimmed[hashes + 1..].trim_start();
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            line = rest.trim_start();
            continue;
        }
        return line;
    }
}

fn clean_inline_markdown(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '!' && chars.get(i + 1) == Some(&'[') {
            i += 1;
        }
        if chars[i] == '['
            && let Some((label, next_i)) = parse_md_link(&chars, i)
        {
            out.push_str(&label);
            i = next_i;
            continue;
        }
        if matches!(chars[i], 'h' | 'H')
            && let Some(next_i) = parse_http_url(&chars, i)
        {
            out.push_str("link");
            i = next_i;
            continue;
        }
        if matches!(chars[i], '`' | '*' | '~')
            || (chars[i] == '_'
                && (chars.get(i + 1) == Some(&'_')
                    || i == 0
                    || chars
                        .get(i.saturating_sub(1))
                        .is_some_and(|c| !c.is_alphanumeric())
                    || chars.get(i + 1).is_none_or(|c| !c.is_alphanumeric())))
        {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn parse_md_link(chars: &[char], start: usize) -> Option<(String, usize)> {
    let j = (start + 1..chars.len()).find(|&idx| chars[idx] == ']')?;
    if chars.get(j + 1) != Some(&'(') {
        return None;
    }
    let k = (j + 2..chars.len()).find(|&idx| chars[idx] == ')')?;
    Some((chars[start + 1..j].iter().collect(), k + 1))
}

fn parse_http_url(chars: &[char], start: usize) -> Option<usize> {
    let rem: String = chars[start..chars.len().min(start + 8)].iter().collect();
    let lower = rem.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return None;
    }
    Some(
        (start..chars.len())
            .find(|&idx| chars[idx].is_whitespace())
            .unwrap_or(chars.len()),
    )
}

/// Parses duration in seconds from a validated RIFF/WAVE PCM buffer.
pub fn parse_pcm_wav_duration_secs(data: &[u8]) -> Option<f64> {
    if data.len() < 44 || !data.starts_with(b"RIFF") || data.get(8..12) != Some(b"WAVE") {
        return None;
    }
    let mut pos = 12usize;
    let (mut byte_rate, mut data_bytes) = (None::<u32>, None::<u32>);
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().ok()?);
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(size as usize);
        if id == b"fmt " && body_start + 12 <= data.len() {
            byte_rate = Some(u32::from_le_bytes(
                data[body_start + 8..body_start + 12].try_into().ok()?,
            ));
        } else if id == b"data" {
            let actual = (data.len().saturating_sub(body_start)).min(size as usize) as u32;
            data_bytes = Some(actual);
        }
        let padded = (size as usize).saturating_add((size as usize) & 1);
        pos = body_start.saturating_add(padded);
        if body_end > data.len() {
            break;
        }
    }
    let rate = byte_rate.filter(|&r| r > 0)? as f64;
    let bytes = data_bytes? as f64;
    let secs = bytes / rate;
    (secs.is_finite() && secs >= 0.0).then_some(secs)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VoiceDownloadStop {
    Pause,
    Cancel,
}

struct PackRuntime {
    state: VoicePackState,
    download_gen: u64,
    pending_stop: Option<VoiceDownloadStop>,
    loaded: bool,
    last_used: Option<Instant>,
    stop_tx: Option<oneshot::Sender<VoiceDownloadStop>>,
    cancel_flag: Option<Arc<AtomicBool>>,
    abort_handle: Option<tokio::task::AbortHandle>,
    idle_task_abort: Option<tokio::task::AbortHandle>,
    pins: Vec<SupertonicFilePin>,
}

struct PlaybackRuntime {
    state: PlaybackState,
    playback_gen: u64,
    governor_in_flight: bool,
    synth_cancel: Option<Arc<AtomicBool>>,
    child: Option<Child>,
    child_job: Option<ProcessJobObject>,
    task_abort: Option<tokio::task::AbortHandle>,
    temp_wav: Option<PathBuf>,
}

struct DictationRuntime {
    state: DictationState,
    dictation_gen: u64,
    stopping: bool,
    original_prefix: String,
    prefix_text: String,
    finalized_text: String,
    last_emitted_draft: String,
    last_completed: Option<(u64, String)>,
    child_stdin: Option<ChildStdin>,
    child: Option<Child>,
    child_job: Option<ProcessJobObject>,
    task_abort: Option<tokio::task::AbortHandle>,
}

struct VoiceDomainManager {
    data_dir: PathBuf,
    supertonic_root: PathBuf,
    pack: Mutex<PackRuntime>,
    engine: Mutex<Option<LoadedSupertonicEngine>>,
    playback: Mutex<PlaybackRuntime>,
    dictation: Mutex<DictationRuntime>,
    dictation_stream_done: Arc<(Mutex<u64>, Condvar)>,
    download_gate: Arc<tokio::sync::Mutex<()>>,
    notes_revision: AtomicU64,
}

static VOICE_MANAGERS: PathKeyedCache<VoiceDomainManager> = PathKeyedCache::new();

impl VoiceDomainManager {
    fn new(data_dir: PathBuf) -> Self {
        let supertonic_root = data_dir.join("models").join(SUPERTONIC_MODEL_ID);
        let pins: Vec<SupertonicFilePin> =
            SUPERTONIC_PINS.iter().map(|p| p.to_owned_pin()).collect();
        let initial_state = scan_disk_state_with_pins(&supertonic_root, &pins, false);
        Self {
            data_dir,
            supertonic_root,
            pack: Mutex::new(PackRuntime {
                state: initial_state,
                download_gen: 1,
                pending_stop: None,
                loaded: false,
                last_used: None,
                stop_tx: None,
                cancel_flag: None,
                abort_handle: None,
                idle_task_abort: None,
                pins,
            }),
            engine: Mutex::new(None),
            playback: Mutex::new(PlaybackRuntime {
                state: PlaybackState::Idle,
                playback_gen: 1,
                governor_in_flight: false,
                synth_cancel: None,
                child: None,
                child_job: None,
                task_abort: None,
                temp_wav: None,
            }),
            dictation: Mutex::new(DictationRuntime {
                state: DictationState::Idle,
                dictation_gen: 1,
                stopping: false,
                original_prefix: String::new(),
                prefix_text: String::new(),
                finalized_text: String::new(),
                last_emitted_draft: String::new(),
                last_completed: None,
                child_stdin: None,
                child: None,
                child_job: None,
                task_abort: None,
            }),
            dictation_stream_done: Arc::new((Mutex::new(0), Condvar::new())),
            download_gate: Arc::new(tokio::sync::Mutex::new(())),
            notes_revision: AtomicU64::new(1),
        }
    }

    fn lock_pack(&self) -> MutexGuard<'_, PackRuntime> {
        self.pack.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_engine(&self) -> MutexGuard<'_, Option<LoadedSupertonicEngine>> {
        self.engine.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_playback(&self) -> MutexGuard<'_, PlaybackRuntime> {
        self.playback.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_dictation(&self) -> MutexGuard<'_, DictationRuntime> {
        self.dictation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn drop_loaded_engine(&self) {
        *self.lock_engine() = None;
    }

    fn cancel_active_playback_locked(pb: &mut PlaybackRuntime) -> bool {
        pb.playback_gen = pb.playback_gen.saturating_add(1);
        if let Some(flag) = pb.synth_cancel.take() {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(abort) = pb.task_abort.take() {
            abort.abort();
        }
        if let Some(job) = pb.child_job.take() {
            job.terminate_all();
        }
        if let Some(mut child) = pb.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(wav) = pb.temp_wav.take() {
            let _ = fs::remove_file(wav);
        }
        std::mem::take(&mut pb.governor_in_flight)
    }

    fn cancel_active_dictation_locked(dc: &mut DictationRuntime) {
        dc.dictation_gen = dc.dictation_gen.saturating_add(1);
        dc.stopping = false;
        drop(dc.child_stdin.take());
        if let Some(abort) = dc.task_abort.take() {
            abort.abort();
        }
        if let Some(job) = dc.child_job.take() {
            job.terminate_all();
        }
        if let Some(mut child) = dc.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn mark_dictation_stream_done(&self, finished_gen: u64) {
        let (lock, cvar) = &*self.dictation_stream_done;
        let mut done = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if finished_gen > *done {
            *done = finished_gen;
        }
        cvar.notify_all();
    }
}

fn part_path_for(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

fn ckpt_path_for(part: &Path) -> PathBuf {
    let mut os = part.as_os_str().to_os_string();
    os.push(".json");
    PathBuf::from(os)
}

/// Removes partial checkpoints and any incomplete pack artifacts (never deletes a complete pack).
fn remove_incomplete_download_files(root: &Path, pins: &[SupertonicFilePin]) {
    let all_present =
        !pins.is_empty() && pins.iter().all(|p| file_matches_size_no_symlink(root, p));
    for p in pins {
        let dest = root.join(&p.rel_path);
        let part = part_path_for(&dest);
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(ckpt_path_for(&part));
        if !all_present {
            let _ = fs::remove_file(&dest);
        }
    }
    if !all_present && root.is_dir() {
        let _ = fs::remove_dir_all(root);
    }
}

fn file_matches_size_no_symlink(root: &Path, pin: &SupertonicFilePin) -> bool {
    let path = root.join(&pin.rel_path);
    reject_symlink_path(&path).is_ok()
        && fs::symlink_metadata(&path)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file() && m.len() == pin.bytes)
}

fn pins_total_bytes(pins: &[SupertonicFilePin]) -> u64 {
    pins.iter().map(|p| p.bytes).sum()
}

/// Strictly side-effect-free disk inspection of Supertonic pack state.
fn scan_disk_state_with_pins(
    root: &Path,
    pins: &[SupertonicFilePin],
    loaded: bool,
) -> VoicePackState {
    if pins.is_empty() || !root.exists() {
        return VoicePackState::NotInstalled;
    }
    let total = pins_total_bytes(pins);
    let (mut downloaded, mut all_present, mut has_any) = (0u64, true, false);
    for p in pins {
        if file_matches_size_no_symlink(root, p) {
            downloaded = downloaded.saturating_add(p.bytes);
            has_any = true;
            continue;
        }
        all_present = false;
        let part = part_path_for(&root.join(&p.rel_path));
        if part.is_file() {
            let got = partial_downloaded_bytes(&part, p.bytes);
            downloaded = downloaded.saturating_add(got);
            has_any |= got > 0;
        }
    }
    if all_present {
        VoicePackState::Ready { loaded }
    } else if has_any {
        VoicePackState::Paused {
            downloaded_bytes: downloaded.min(total),
            total_bytes: total,
        }
    } else {
        VoicePackState::NotInstalled
    }
}

/// Verifies every pinned file exists as a regular non-symlink file with exact size and SHA-256.
pub fn verify_supertonic_pins_in_dir(root: &Path, pins: &[SupertonicFilePin]) -> bool {
    !pins.is_empty()
        && pins.iter().all(|p| {
            file_matches_size_no_symlink(root, p)
                && sha256_file_hex(&root.join(&p.rel_path))
                    .is_ok_and(|hex| hex.eq_ignore_ascii_case(&p.sha256))
        })
}

fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|d| d.join(binary))
        .find(|p| p.is_file())
}

#[cfg(windows)]
fn system_powershell() -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

fn detect_audio_playback_backend(os: &str) -> Option<String> {
    match os {
        "macos" => (Path::new("/usr/bin/afplay").is_file() || find_in_path("afplay").is_some())
            .then(|| "afplay (CoreAudio)".to_owned()),
        "windows" => Some("PowerShell SoundPlayer (WAV)".to_owned()),
        _ => {
            if find_in_path("paplay").is_some() {
                Some("paplay (PulseAudio / PipeWire)".to_owned())
            } else if find_in_path("aplay").is_some() {
                Some("aplay (ALSA)".to_owned())
            } else {
                None
            }
        }
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let is_reg = !meta.file_type().is_symlink() && meta.file_type().is_file();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        is_reg && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        is_reg
    }
}

fn explicit_supertonic_override_bin() -> Option<PathBuf> {
    let path = cloak_core::env_override_binary("CLOAK_SUPERTONIC_BIN")?;
    is_executable_file(&path).then_some(path)
}

/// Returns ordered bundle-relative candidate locations for a companion helper binary alongside
/// `exe_path`, checking the executable directory plus macOS bundle `../Helpers/` and `../MacOS/`.
pub fn candidate_bundle_helper_paths(exe_path: &Path, bin_name: &str) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(3);
    let Some(exe_dir) = exe_path.parent() else {
        return out;
    };
    let mut push_unique = |candidate: PathBuf| {
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    };
    if let Some(contents_dir) = exe_dir.parent() {
        push_unique(contents_dir.join("Helpers").join(bin_name));
        push_unique(contents_dir.join("MacOS").join(bin_name));
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            push_unique(contents_dir.join("lib/regents-cloak").join(bin_name));
            push_unique(contents_dir.join("lib/Regents Cloak").join(bin_name));
        }
    }
    #[cfg(windows)]
    push_unique(exe_dir.join("binaries").join(bin_name));
    push_unique(exe_dir.join(bin_name));
    out
}

fn is_non_symlink_executable(path: &Path) -> bool {
    is_executable_file(path) && cloak_core::storage::reject_symlink_path(path).is_ok()
}

fn verify_dictation_helper(path: &Path) -> Result<(), String> {
    cloak_core::storage::reject_symlink_path(path)
        .map_err(|e| format!("On-device dictation helper rejected: {e}"))?;
    cloak_core::verify_sidecar_before_spawn(path)
        .map_err(|e| format!("On-device dictation helper integrity check failed: {e}"))
}

/// Locates an on-device dictation helper (`cloak-dictate`) using an explicit executable path for
/// deterministic bundle discovery (debug env/`<data_dir>/bin/` -> installed bundle dirs).
pub fn locate_dictation_helper_from(
    exe_path: Option<&Path>,
    data_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(p) = cloak_core::env_override_binary("CLOAK_DICTATION_BIN")
        && is_non_symlink_executable(&p)
    {
        return Some(p);
    }
    let bin_name = if cfg!(windows) {
        "cloak-dictate.exe"
    } else {
        "cloak-dictate"
    };
    if cfg!(debug_assertions)
        && let Some(dir) = data_dir
    {
        let in_data = dir.join("bin").join(bin_name);
        if is_non_symlink_executable(&in_data) {
            return Some(in_data);
        }
    }
    let exe = exe_path?;
    candidate_bundle_helper_paths(exe, bin_name)
        .into_iter()
        .find(|p| is_non_symlink_executable(p))
}

fn locate_dictation_helper(data_dir: Option<&Path>) -> Option<PathBuf> {
    let current_exe = std::env::current_exe().ok();
    locate_dictation_helper_from(current_exe.as_deref(), data_dir)
}

fn spawn_os_audio_player(wav_path: &Path) -> Result<(Child, Option<ProcessJobObject>), String> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let bin = if Path::new("/usr/bin/afplay").is_file() {
            PathBuf::from("/usr/bin/afplay")
        } else {
            find_in_path("afplay").ok_or_else(|| {
                "macOS audio playback backend (`afplay`) was not found.".to_owned()
            })?
        };
        let mut c = Command::new(bin);
        c.arg(wav_path);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let script = "$ErrorActionPreference='Stop';\
            $p=New-Object System.Media.SoundPlayer($args[0]);\
            $p.PlaySync();$p.Dispose();";
        let mut c = Command::new(system_powershell());
        c.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ])
        .arg(wav_path)
        .creation_flags(CREATE_NO_WINDOW);
        c
    };
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    let mut cmd = {
        let bin = find_in_path("paplay")
            .or_else(|| find_in_path("aplay"))
            .ok_or_else(|| {
                "No local Linux audio playback backend found. Install `paplay` \
                 (PulseAudio/PipeWire) or `aplay` (ALSA)."
                    .to_owned()
            })?;
        let mut c = Command::new(bin);
        c.arg(wav_path);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure_child_death_signal(&mut cmd);
    let child = cmd
        .spawn()
        .map_err(|e| format!("Could not start local audio playback: {e}"))?;
    let job = ProcessJobObject::attach_pid(child.id()).ok();
    Ok((child, job))
}

/// Runs a local helper process with optional stdin payload, `ProcessJobObject` confinement,
/// and a strict wall-clock kill timeout (preventing hung child processes on any OS).
fn run_command_bounded(
    mut cmd: Command,
    stdin_payload: Option<&[u8]>,
    timeout: Duration,
    label: &str,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), String> {
    cmd.stdin(if stdin_payload.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    configure_child_death_signal(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("{label} failed: {e}"))?;
    let job = ProcessJobObject::attach_pid(child.id()).ok();

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_thr = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(r) = stdout_pipe {
            let _ = r.take(1024 * 1024).read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thr = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(r) = stderr_pipe {
            let _ = r.take(64 * 1024).read_to_end(&mut buf);
        }
        buf
    });

    if let Some(bytes) = stdin_payload
        && let Some(mut stdin) = child.stdin.take()
    {
        let write_res = stdin.write_all(bytes);
        drop(stdin);
        if write_res.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(j) = job {
                j.terminate_all();
            }
            return Err(format!("{label} did not accept input audio."));
        }
    }

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() >= deadline => {
                if let Some(j) = job {
                    j.terminate_all();
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{label} timed out after {} seconds. Try a shorter recording.",
                    timeout.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => {
                if let Some(j) = job {
                    j.terminate_all();
                }
                let _ = child.kill();
                return Err(format!("{label} stopped unexpectedly: {e}"));
            }
        }
    };
    let stdout = stdout_thr.join().unwrap_or_default();
    let stderr = stderr_thr.join().unwrap_or_default();
    Ok((status, stdout, stderr))
}

fn open_voice_notes_db_for_write(root: &Path) -> Result<Connection, String> {
    let db_path = root.join(VOICE_NOTES_DB_FILE);
    reject_symlink_path(&db_path).map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    make_owner_only_dir(root).map_err(|_| NOTE_UNSAVED_MSG.to_owned())?;
    let db = Connection::open(&db_path).map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    db.execute_batch(
        "PRAGMA secure_delete = ON;
         CREATE TABLE IF NOT EXISTS voice_notes (
             id TEXT PRIMARY KEY,
             sealed BLOB NOT NULL
         );",
    )
    .map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    let _ = set_owner_only_file_permissions(&db_path);
    Ok(db)
}

fn open_voice_notes_db_readonly(root: &Path) -> Result<Option<Connection>, String> {
    let db_path = root.join(VOICE_NOTES_DB_FILE);
    if !db_path.exists() {
        return Ok(None);
    }
    reject_symlink_path(&db_path).map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    let db = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    let has_table: bool = db
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='voice_notes'",
            [],
            |_| Ok(true),
        )
        .optional()
        .map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?
        .unwrap_or(false);
    Ok(has_table.then_some(db))
}

fn voice_note_aad(id: Uuid) -> String {
    format!("regents-cloak/voice/v1/{id}")
}

fn unseal_voice_note(store: &SecretStore, id: Uuid, sealed: &[u8]) -> Result<VoiceNote, String> {
    let bytes = store
        .unprotect(sealed, voice_note_aad(id).as_bytes())
        .map_err(|_| "Cloak could not unlock this voice note.".to_owned())?;
    serde_json::from_slice(&bytes).map_err(|_| "The saved voice note is unreadable.".to_owned())
}

fn seal_voice_note(root: &Path, note: &VoiceNote) -> Result<Vec<u8>, String> {
    let plain = serde_json::to_vec(note).map_err(|_| NOTE_UNSAVED_MSG.to_owned())?;
    SecretStore::new(root)
        .protect(&plain, voice_note_aad(note.id).as_bytes())
        .map_err(|_| "Cloak could not protect this voice note.".to_owned())
}

fn read_saved_note(db: &Connection, root: &Path, id: Uuid) -> Result<VoiceNote, String> {
    let sealed: Vec<u8> = db
        .query_row(
            "SELECT sealed FROM voice_notes WHERE id=?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .map_err(|_| "This voice note is unavailable.".to_owned())?;
    unseal_voice_note(&SecretStore::new(root), id, &sealed)
}

fn with_voice_tx<T>(
    root: &Path,
    err_msg: &'static str,
    f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let mut db = open_voice_notes_db_for_write(root)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| err_msg.to_owned())?;
    let out = f(&tx)?;
    tx.commit().map_err(|_| err_msg.to_owned())?;
    Ok(out)
}

/// Exact prompt format matching `windows/src-tauri/src/workspace_voice.rs`.
pub fn voice_note_summary_prompt(transcript: &str, title: &str) -> String {
    let capped: String = transcript.trim().chars().take(32_000).collect();
    format!(
        "Summarize the following offline voice note / meeting transcript (\"{title}\") \
         strictly from the text provided.\n\
         Respond in exactly this format:\n\n\
         Summary:\n<2-4 concise sentences capturing key decisions and points>\n\n\
         Action Items:\n- <action item 1>\n- <action item 2>\n\
         (If there are no action items, write \"- None\".)\n\n\
         Transcript:\n{capped}"
    )
}

/// Parses structured summary and action items matching `workspace_voice.rs::parse_summary`.
pub fn parse_voice_note_summary(response: &str) -> (String, Vec<String>) {
    let trimmed = response.trim();
    if trimmed.is_empty() {
        return (String::new(), Vec::new());
    }
    let clean_bullet = |l: &str| {
        ["- [ ] ", "- [x] ", "- ", "* ", "• "]
            .iter()
            .find_map(|p| l.trim().strip_prefix(p))
            .unwrap_or(l.trim())
            .trim()
            .to_owned()
    };
    let (mut summary, mut items, mut in_actions) = (Vec::new(), Vec::new(), false);
    for line in trimmed.lines().map(str::trim) {
        let lower = line.to_lowercase();
        let trailing = line.split_once(':').map_or("", |(_, r)| r.trim());
        if lower.starts_with("action items:")
            || matches!(
                lower.as_str(),
                "## action items" | "**action items:**" | "**action items**"
            )
        {
            in_actions = true;
            if !trailing.is_empty() && !trailing.eq_ignore_ascii_case("none") && trailing != "-" {
                items.push(clean_bullet(trailing));
            }
        } else if lower.starts_with("summary:")
            || matches!(
                lower.as_str(),
                "## summary" | "**summary:**" | "**summary**"
            )
        {
            in_actions = false;
            if !trailing.is_empty() {
                summary.push(trailing);
            }
        } else if in_actions {
            let item = clean_bullet(line);
            if !item.is_empty() && !matches!(item.to_lowercase().as_str(), "none" | "none.") {
                items.push(item);
            }
        } else if !line.is_empty() {
            summary.push(line);
        }
    }
    let joined = summary.join(" ");
    let summary_text = if joined.trim().is_empty() {
        trimmed
    } else {
        joined.trim()
    };
    (summary_text.to_owned(), items)
}

fn load_readonly_cloak_config(data_dir: &Path, readonly_host_dir: Option<&Path>) -> CloakConfig {
    for dir in [readonly_host_dir, Some(data_dir)].into_iter().flatten() {
        if let Ok(bytes) = fs::read(dir.join("config.json"))
            && let Ok(cfg) = serde_json::from_slice::<CloakConfig>(&bytes)
        {
            return cfg;
        }
    }
    CloakConfig::default()
}

impl DesktopService {
    fn voice_manager(&self) -> Arc<VoiceDomainManager> {
        let dir = self.data_dir();
        VOICE_MANAGERS.get_or_init(&dir, || VoiceDomainManager::new(dir.clone()))
    }

    fn current_download_policy(&self) -> (SecurityProfile, bool) {
        let g = self.inner.lock().expect("service lock");
        (
            wire_to_profile(&g.meta.security_profile),
            g.meta.offline_session_enforced,
        )
    }

    /// Returns the live, strictly side-effect-free snapshot across all 3 Local Voice capabilities.
    /// Never mutates pack state or performs filesystem scans during reads.
    pub fn voice_snapshot(&self) -> VoiceDomainSnapshot {
        let mgr = self.voice_manager();
        let os = self.platform_capabilities().os;
        let (pack_state, pack_total_bytes, pack_file_count) = {
            let g = mgr.lock_pack();
            (g.state.clone(), pins_total_bytes(&g.pins), g.pins.len())
        };
        let playback_state = mgr.lock_playback().state.clone();
        let (dictation_state, dictation_last_completed) = {
            let dc = mgr.lock_dictation();
            (dc.state.clone(), dc.last_completed.clone())
        };
        let speech_output_capability = SpeechOutputCapability::for_os(os, &mgr.data_dir);
        let dictation_capability =
            DictationCapability::for_os_with_data_dir(os, Some(&mgr.data_dir));
        let pack_installed = matches!(pack_state, VoicePackState::Ready { .. });
        let synthesis_available = pack_installed
            && speech_output_capability.synthesis_runtime_ready
            && speech_output_capability.audio_backend.is_some();
        let live_mic_available = dictation_capability.live_mic_available;
        let local_wav_import_available = dictation_capability.local_wav_import_available;
        VoiceDomainSnapshot {
            pack_state,
            playback_state,
            pack_installed,
            synthesis_available,
            live_mic_available,
            local_wav_import_available,
            speech_output_capability,
            dictation_capability,
            dictation_state,
            dictation_last_completed,
            pack_total_bytes,
            pack_file_count,
            idle_unload_secs: SUPERTONIC_IDLE_UNLOAD_TIMEOUT.as_secs(),
            voice_notes_db_path: mgr.data_dir.join(VOICE_NOTES_DB_FILE),
            notes_revision: mgr.notes_revision.load(Ordering::Relaxed),
        }
    }

    /// Verifies all 7 pinned Supertonic 3 SHA-256 digests on disk without mutating state.
    pub fn voice_verify_installed_pins(&self) -> bool {
        let mgr = self.voice_manager();
        let pins = mgr.lock_pack().pins.clone();
        verify_supertonic_pins_in_dir(&mgr.supertonic_root, &pins)
    }

    /// Explicitly verifies installed Supertonic 3 SHA-256 digests and updates `VoicePackState`
    /// honestly (`Failed` if tampered, `Ready` if valid, `NotInstalled`/`Paused` if absent).
    pub fn voice_verify_and_update_pack_state(&self) -> bool {
        let mgr = self.voice_manager();
        let (pins, is_downloading) = {
            let g = mgr.lock_pack();
            (
                g.pins.clone(),
                matches!(g.state, VoicePackState::Downloading { .. }),
            )
        };
        if is_downloading {
            return false;
        }
        let verified = verify_supertonic_pins_in_dir(&mgr.supertonic_root, &pins);
        if verified {
            let mut g = mgr.lock_pack();
            g.state = VoicePackState::Ready { loaded: g.loaded };
        } else {
            let disk = scan_disk_state_with_pins(&mgr.supertonic_root, &pins, false);
            let mut g = mgr.lock_pack();
            g.loaded = false;
            g.last_used = None;
            if let Some(abort) = g.idle_task_abort.take() {
                abort.abort();
            }
            g.state = match disk {
                VoicePackState::Ready { .. } => VoicePackState::Failed {
                    reason: TAMPERED_PACK_MSG.to_owned(),
                },
                other => other,
            };
            drop(g);
            mgr.drop_loaded_engine();
            self.zero_supertonic_governor_bytes();
        }
        self.notify_workspace_updated(None);
        verified
    }

    /// Unconditionally cancels any active Supertonic download when posture disallows downloads.
    /// Already-installed offline TTS weights remain ready for 100% offline synthesis/playback.
    fn is_voice_session_locked(&self) -> bool {
        self.inner.lock().expect("service lock").meta.locked
    }

    pub fn voice_enforce_policy_teardown(&self) -> bool {
        let locked = self.is_voice_session_locked();
        if locked {
            let _ = self.voice_stop_dictation();
            let _ = self.voice_stop_playback();
        }
        let (profile, offline) = self.current_download_policy();
        if !locked
            && check_provisioning_allowed(profile, offline, "Supertonic 3 offline voice download")
                .is_ok()
        {
            return false;
        }
        let mgr = self.voice_manager();
        let was_downloading = matches!(mgr.lock_pack().state, VoicePackState::Downloading { .. });
        if was_downloading {
            let _ = self.voice_cancel_supertonic_download();
        }
        locked || was_downloading
    }

    /// Starts or resumes a verified SHA-256 download of the 7-file Supertonic 3 voice pack.
    pub fn voice_start_supertonic_download(&self) -> Result<VoiceDomainSnapshot, String> {
        let pins = SUPERTONIC_PINS.iter().map(|p| p.to_owned_pin()).collect();
        self.voice_start_supertonic_download_with_pins_from_base(
            pins,
            DEFAULT_HUGGINGFACE_BASE_URL.to_owned(),
            PARALLEL_DOWNLOAD_THRESHOLD_BYTES,
            true,
        )
    }

    /// Starts a verified download using explicit pins & base URL (used for loopback verification).
    pub fn voice_start_supertonic_download_with_pins_from_base(
        &self,
        pins: Vec<SupertonicFilePin>,
        base_url: String,
        parallel_threshold: u64,
        include_host_reuse_roots: bool,
    ) -> Result<VoiceDomainSnapshot, String> {
        let (profile, offline) = self.current_download_policy();
        check_provisioning_allowed(profile, offline, "Supertonic 3 offline voice download")?;
        if pins.is_empty() {
            return Err("Supertonic voice manifest has no pinned files.".to_owned());
        }
        let mgr = self.voice_manager();
        let total_bytes = pins_total_bytes(&pins);
        let (stop_tx, mut stop_rx) = oneshot::channel::<VoiceDownloadStop>();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let next_gen = {
            let mut g = mgr.lock_pack();
            if matches!(g.state, VoicePackState::Downloading { .. }) {
                return Err("Supertonic 3 is already downloading.".to_owned());
            }
            g.pins = pins.clone();
            g.pending_stop = None;
            g.download_gen = g.download_gen.saturating_add(1);
            let existing_bytes =
                match scan_disk_state_with_pins(&mgr.supertonic_root, &g.pins, g.loaded) {
                    VoicePackState::Ready { .. } => total_bytes,
                    VoicePackState::Paused {
                        downloaded_bytes, ..
                    } => downloaded_bytes,
                    _ => 0,
                };
            g.state = VoicePackState::Downloading {
                downloaded_bytes: existing_bytes,
                total_bytes,
                current_file: pins.first().map(|p| p.rel_path.clone()),
            };
            g.stop_tx = Some(stop_tx);
            g.cancel_flag = Some(Arc::clone(&cancel_flag));
            g.download_gen
        };

        let models_dir = mgr.data_dir.join("models");
        let mut reuse_roots = if include_host_reuse_roots {
            local_weight_search_roots(&models_dir)
        } else {
            Vec::new()
        };
        if include_host_reuse_roots
            && let Some(ro) = self
                .inner
                .lock()
                .expect("service lock")
                .readonly_host_dir
                .clone()
        {
            let ro_models = ro.join("models");
            if ro_models.is_dir() {
                reuse_roots.push(ro_models);
            }
        }
        let files = supertonic_file_specs(&pins);
        let svc_bg = OffRuntimeServiceHandle::new(self.clone());
        let mgr_bg = Arc::clone(&mgr);
        let cancel_bg = Arc::clone(&cancel_flag);
        let sub = self.subscribe(16);
        let wake_rx = sub.lock().expect("subscriber lock").wakeup_receiver();

        let handle = self.runtime_bridge().spawn(async move {
            let _keep_sub = sub;
            let _gate = mgr_bg.download_gate.lock().await;
            {
                let g = mgr_bg.lock_pack();
                if g.download_gen != next_gen || g.pending_stop.is_some() {
                    return;
                }
            }
            let mut last_emit = Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now);

            let dl_fut = download_files_with_cancel(
                &models_dir,
                SUPERTONIC_MODEL_ID,
                &files,
                &base_url,
                &reuse_roots,
                parallel_threshold,
                Some(Arc::clone(&cancel_bg)),
                |prog| {
                    let mut should_notify = false;
                    {
                        let mut g = mgr_bg.lock_pack();
                        if g.download_gen == next_gen && g.pending_stop.is_none() {
                            g.state = VoicePackState::Downloading {
                                downloaded_bytes: prog.overall_bytes_downloaded.min(total_bytes),
                                total_bytes,
                                current_file: Some(prog.file_path.clone()),
                            };
                            let boundary = prog.file_bytes_downloaded == 0
                                || prog.file_bytes_downloaded >= prog.file_total_bytes
                                || prog.overall_bytes_downloaded >= total_bytes;
                            if boundary || last_emit.elapsed() >= Duration::from_millis(120) {
                                last_emit = Instant::now();
                                should_notify = true;
                            }
                        }
                    }
                    if should_notify {
                        svc_bg.get().notify_workspace_updated(None);
                    }
                },
            );

            let policy_watch = async {
                loop {
                    let (prof, off) = svc_bg.get().current_download_policy();
                    if check_provisioning_allowed(prof, off, "Supertonic 3 offline voice download")
                        .is_err()
                    {
                        break;
                    }
                    if wake_rx.recv().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
            };

            let outcome: Result<Result<(), ModelError>, VoiceDownloadStop> = tokio::select! {
                biased;
                () = policy_watch => {
                    cancel_bg.store(true, Ordering::SeqCst);
                    Err(VoiceDownloadStop::Cancel)
                }
                stop = &mut stop_rx => {
                    cancel_bg.store(true, Ordering::SeqCst);
                    Err(stop.unwrap_or(VoiceDownloadStop::Pause))
                }
                res = dl_fut => Ok(res),
            };

            {
                let mut g = mgr_bg.lock_pack();
                if g.download_gen != next_gen {
                    return;
                }
                let stop_intent = g.pending_stop.take();
                g.stop_tx = None;
                g.cancel_flag = None;
                g.abort_handle = None;
                let effective = match outcome {
                    Ok(Err(ModelError::Cancelled)) => {
                        Err(stop_intent.unwrap_or(VoiceDownloadStop::Pause))
                    }
                    other => other,
                };
                match effective {
                    Err(VoiceDownloadStop::Pause) => {
                        let disk =
                            scan_disk_state_with_pins(&mgr_bg.supertonic_root, &g.pins, g.loaded);
                        g.state = match disk {
                            VoicePackState::Ready { loaded } => VoicePackState::Ready { loaded },
                            VoicePackState::Paused {
                                downloaded_bytes,
                                total_bytes,
                            } => VoicePackState::Paused {
                                downloaded_bytes,
                                total_bytes,
                            },
                            _ => VoicePackState::Paused {
                                downloaded_bytes: 0,
                                total_bytes,
                            },
                        };
                    }
                    Err(VoiceDownloadStop::Cancel) => {
                        remove_incomplete_download_files(&mgr_bg.supertonic_root, &g.pins);
                        g.state =
                            scan_disk_state_with_pins(&mgr_bg.supertonic_root, &g.pins, g.loaded);
                    }
                    Ok(Ok(())) => {
                        g.state = if verify_supertonic_pins_in_dir(&mgr_bg.supertonic_root, &g.pins)
                        {
                            VoicePackState::Ready { loaded: g.loaded }
                        } else {
                            VoicePackState::Failed {
                                reason: "Downloaded Supertonic 3 files did not match pinned \
                                         SHA-256 checksums."
                                    .to_owned(),
                            }
                        };
                    }
                    Ok(Err(err)) => {
                        g.state = VoicePackState::Failed {
                            reason: err.to_string(),
                        };
                    }
                }
            }
            svc_bg.get().notify_workspace_updated(None);
        });

        {
            let mut g = mgr.lock_pack();
            if g.download_gen == next_gen && matches!(g.state, VoicePackState::Downloading { .. }) {
                g.abort_handle = Some(handle.abort_handle());
            }
        }
        self.notify_workspace_updated(None);
        Ok(self.voice_snapshot())
    }

    /// Pauses an active Supertonic 3 download, preserving partial & completed files for resume.
    pub fn voice_pause_supertonic_download(&self) -> VoiceDomainSnapshot {
        let mgr = self.voice_manager();
        {
            let mut g = mgr.lock_pack();
            if let VoicePackState::Downloading {
                downloaded_bytes,
                total_bytes,
                ..
            } = g.state
            {
                g.pending_stop = Some(VoiceDownloadStop::Pause);
                if let Some(flag) = g.cancel_flag.as_ref() {
                    flag.store(true, Ordering::SeqCst);
                }
                if let Some(tx) = g.stop_tx.take() {
                    let _ = tx.send(VoiceDownloadStop::Pause);
                }
                g.state = VoicePackState::Paused {
                    downloaded_bytes,
                    total_bytes,
                };
            }
        }
        self.notify_workspace_updated(None);
        self.voice_snapshot()
    }

    /// Cancels an active, paused, or failed Supertonic 3 download and cleans incomplete files.
    /// Never deletes an already-complete `Ready` pack (use `voice_remove_supertonic_pack`).
    pub fn voice_cancel_supertonic_download(&self) -> VoiceDomainSnapshot {
        let mgr = self.voice_manager();
        let (pins, cancel_gen, was_ready) = {
            let mut g = mgr.lock_pack();
            let ready = matches!(g.state, VoicePackState::Ready { .. });
            g.pending_stop = Some(VoiceDownloadStop::Cancel);
            g.download_gen = g.download_gen.saturating_add(1);
            if let Some(flag) = g.cancel_flag.take() {
                flag.store(true, Ordering::SeqCst);
            }
            if let Some(tx) = g.stop_tx.take() {
                let _ = tx.send(VoiceDownloadStop::Cancel);
            }
            if let Some(abort) = g.abort_handle.take() {
                abort.abort();
            }
            if !ready {
                g.state = VoicePackState::NotInstalled;
            }
            (g.pins.clone(), g.download_gen, ready)
        };
        if !was_ready {
            remove_incomplete_download_files(&mgr.supertonic_root, &pins);
            // Post-gate sweep ensures no aborting parallel worker leaves straggling `.part` files.
            let mgr_bg = Arc::clone(&mgr);
            self.runtime_bridge().spawn(async move {
                let _gate = mgr_bg.download_gate.lock().await;
                let g = mgr_bg.lock_pack();
                if g.download_gen == cancel_gen && !matches!(g.state, VoicePackState::Ready { .. })
                {
                    remove_incomplete_download_files(&mgr_bg.supertonic_root, &g.pins);
                }
            });
        }
        self.notify_workspace_updated(None);
        self.voice_snapshot()
    }

    /// Stops playback, releases Supertonic from RAM/MemoryGovernor, and removes installed files.
    pub fn voice_remove_supertonic_pack(&self) -> VoiceDomainSnapshot {
        if self.is_voice_session_locked() {
            return self.voice_snapshot();
        }
        self.voice_stop_playback();
        let mgr = self.voice_manager();
        let remove_gen = {
            let mut g = mgr.lock_pack();
            g.pending_stop = Some(VoiceDownloadStop::Cancel);
            g.download_gen = g.download_gen.saturating_add(1);
            if let Some(flag) = g.cancel_flag.take() {
                flag.store(true, Ordering::SeqCst);
            }
            if let Some(tx) = g.stop_tx.take() {
                let _ = tx.send(VoiceDownloadStop::Cancel);
            }
            if let Some(abort) = g.abort_handle.take() {
                abort.abort();
            }
            if let Some(idle_abort) = g.idle_task_abort.take() {
                idle_abort.abort();
            }
            g.loaded = false;
            g.last_used = None;
            let _ = fs::remove_dir_all(&mgr.supertonic_root);
            g.state = VoicePackState::NotInstalled;
            g.download_gen
        };
        let mgr_bg = Arc::clone(&mgr);
        mgr.drop_loaded_engine();
        self.runtime_bridge().spawn(async move {
            let _gate = mgr_bg.download_gate.lock().await;
            let g = mgr_bg.lock_pack();
            if g.download_gen == remove_gen {
                let _ = fs::remove_dir_all(&mgr_bg.supertonic_root);
            }
        });
        self.zero_supertonic_governor_bytes();
        self.notify_workspace_updated(None);
        self.voice_snapshot()
    }

    /// Releases ONLY `SupertonicVoice`'s byte reservation in `MemoryGovernor` without ever
    /// calling `sweep_idle_all(future)` (so unrelated auxiliary runtimes stay untouched).
    fn zero_supertonic_governor_bytes(&self) {
        let g = self.inner.lock().expect("service lock");
        let now = Instant::now();
        if g.governor
            .snapshot()
            .active_auxiliaries
            .contains(&AuxiliaryRuntimeKind::SupertonicVoice)
        {
            let _ = g.governor.try_acquire_auxiliary(
                AuxiliaryRuntimeKind::SupertonicVoice,
                0,
                LeasePriority::ExplicitCompute,
                now,
            );
            let _ = g
                .governor
                .release_auxiliary(AuxiliaryRuntimeKind::SupertonicVoice, now);
        }
    }

    fn release_governor_in_flight(&self, now: Instant) {
        let g = self.inner.lock().expect("service lock");
        let _ = g
            .governor
            .release_auxiliary(AuxiliaryRuntimeKind::SupertonicVoice, now);
    }

    /// Releases Supertonic 3 buffers & `MemoryGovernor` reservation if idle for at least `max_idle`.
    pub fn voice_unload_if_idle(&self, max_idle: Duration) -> bool {
        self.voice_unload_if_idle_at(Instant::now(), max_idle)
    }

    /// Deterministic clock-injected idle unload helper (for exact 60-second verification).
    pub fn voice_unload_if_idle_at(&self, now: Instant, max_idle: Duration) -> bool {
        let mgr = self.voice_manager();
        if matches!(
            mgr.lock_playback().state,
            PlaybackState::Synthesizing { .. } | PlaybackState::Playing { .. }
        ) {
            return false;
        }
        let unloaded = {
            let mut g = mgr.lock_pack();
            let Some(used) = g.last_used else {
                return false;
            };
            if !g.loaded || now.saturating_duration_since(used) < max_idle {
                return false;
            }
            g.loaded = false;
            g.last_used = None;
            if let Some(abort) = g.idle_task_abort.take() {
                abort.abort();
            }
            if matches!(g.state, VoicePackState::Ready { .. }) {
                g.state = VoicePackState::Ready { loaded: false };
            }
            true
        };
        if unloaded {
            mgr.drop_loaded_engine();
            self.zero_supertonic_governor_bytes();
            self.notify_workspace_updated(None);
        }
        unloaded
    }

    /// Returns whether the in-process ONNX `LoadedSupertonicEngine` sessions are currently resident.
    pub fn voice_in_process_engine_resident(&self) -> bool {
        let mgr = self.voice_manager();
        mgr.engine.try_lock().map(|g| g.is_some()).unwrap_or(true)
    }

    fn schedule_supertonic_idle_unload(&self, expected_last_used: Instant) {
        let mgr = self.voice_manager();
        let svc_bg = OffRuntimeServiceHandle::new(self.clone());
        let mgr_bg = Arc::clone(&mgr);
        let handle = self.runtime_bridge().spawn(async move {
            tokio::time::sleep(SUPERTONIC_IDLE_UNLOAD_TIMEOUT).await;
            if mgr_bg.lock_pack().last_used == Some(expected_last_used) {
                let _ = svc_bg
                    .get()
                    .voice_unload_if_idle(SUPERTONIC_IDLE_UNLOAD_TIMEOUT);
            }
        });
        let mut g = mgr.lock_pack();
        if let Some(prev) = g.idle_task_abort.replace(handle.abort_handle()) {
            prev.abort();
        }
    }

    /// Toggles offline Supertonic read-aloud for `(turn_id, text)`.
    pub fn voice_toggle_speak(&self, turn_id: &str, text: &str) -> Result<PlaybackState, String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak before using voice playback.".to_owned());
        }
        let mgr = self.voice_manager();
        let same_active = matches!(
            &mgr.lock_playback().state,
            PlaybackState::Synthesizing { turn_id: cur } | PlaybackState::Playing { turn_id: cur }
            if cur == turn_id
        );
        if same_active {
            return Ok(self.voice_stop_playback());
        }
        self.voice_speak_text(turn_id, text)
    }

    /// Synthesizes and plays `text` completely offline using verified Supertonic 3 weights.
    ///
    /// Enforces:
    /// 1. Installed 7-file SHA-256 verification before loading.
    /// 2. Honest per-OS audio backend & staged runtime binary checks BEFORE leasing memory.
    /// 3. 1-to-1 `MemoryGovernor` auxiliary admission (`AuxiliaryRuntimeKind::SupertonicVoice`).
    /// 4. Immediate child termination on stop/remove/replace & 60-second idle unload.
    pub fn voice_speak_text(&self, turn_id: &str, text: &str) -> Result<PlaybackState, String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak before using voice playback.".to_owned());
        }
        let spoken = spoken_text_from_markdown(text);
        if spoken.is_empty() {
            return Err("There is nothing to read aloud.".to_owned());
        }
        let mgr = self.voice_manager();
        let pins = mgr.lock_pack().pins.clone();
        if !pins
            .iter()
            .all(|p| file_matches_size_no_symlink(&mgr.supertonic_root, p))
        {
            let msg = "Download Supertonic 3 in Local -> Voice to use offline read-aloud.";
            self.set_playback_error(msg);
            return Err(msg.to_owned());
        }
        if !verify_supertonic_pins_in_dir(&mgr.supertonic_root, &pins) {
            {
                let mut g = mgr.lock_pack();
                g.loaded = false;
                g.last_used = None;
                if let Some(abort) = g.idle_task_abort.take() {
                    abort.abort();
                }
                g.state = VoicePackState::Failed {
                    reason: TAMPERED_PACK_MSG.to_owned(),
                };
            }
            mgr.drop_loaded_engine();
            self.zero_supertonic_governor_bytes();
            self.set_playback_error(TAMPERED_PACK_MSG);
            return Err(TAMPERED_PACK_MSG.to_owned());
        }

        {
            let mut pk = mgr.lock_pack();
            if !matches!(
                pk.state,
                VoicePackState::Downloading { .. } | VoicePackState::Ready { .. }
            ) {
                pk.state = VoicePackState::Ready { loaded: pk.loaded };
            }
        }

        let os = self.platform_capabilities().os;
        if detect_audio_playback_backend(os).is_none() {
            let msg = "No local audio playback backend is available on this system \
                (macOS afplay, Windows SoundPlayer, or Linux paplay/aplay required).";
            self.set_playback_error(msg);
            return Err(msg.to_owned());
        }
        let override_bin = explicit_supertonic_override_bin();

        // Cancel any prior active playback and release its in-flight lease BEFORE acquiring the
        // new turn's lease so MemoryGovernor `in_flight` never leaks across turn replacement.
        let prev_held_lease = {
            let mut pb = mgr.lock_playback();
            VoiceDomainManager::cancel_active_playback_locked(&mut pb)
        };
        if prev_held_lease {
            self.release_governor_in_flight(Instant::now());
        }

        let now = Instant::now();
        {
            let svc_g = self.inner.lock().expect("service lock");
            if let Err(denied) = svc_g.governor.try_acquire_auxiliary(
                AuxiliaryRuntimeKind::SupertonicVoice,
                SUPERTONIC_ESTIMATED_BYTES,
                LeasePriority::ExplicitCompute,
                now,
            ) {
                let msg = format!("Insufficient memory for Supertonic 3: {}", denied.reason);
                drop(svc_g);
                self.set_playback_error(&msg);
                return Err(msg);
            }
        }

        let turn_owned = turn_id.to_owned();
        let synth_cancel = Arc::new(AtomicBool::new(false));
        let next_gen = {
            let mut pb = mgr.lock_playback();
            pb.playback_gen = pb.playback_gen.saturating_add(1);
            pb.governor_in_flight = true;
            pb.synth_cancel = Some(Arc::clone(&synth_cancel));
            pb.state = PlaybackState::Synthesizing {
                turn_id: turn_owned.clone(),
            };
            pb.playback_gen
        };
        {
            let mut pk = mgr.lock_pack();
            if let Some(abort) = pk.idle_task_abort.take() {
                abort.abort();
            }
        }
        self.notify_workspace_updated(None);

        let svc_bg = OffRuntimeServiceHandle::new(self.clone());
        let mgr_bg = Arc::clone(&mgr);
        let root_dir = mgr.supertonic_root.clone();
        let turn_bg = turn_owned.clone();
        let handle = self.runtime_bridge().spawn(async move {
            let tmp_dir = mgr_bg.data_dir.join("tmp");
            let _ = make_owner_only_dir(&tmp_dir);
            let wav_path = tmp_dir.join(format!("supertonic-{}.wav", Uuid::new_v4()));

            // Run built-in in-process ONNX synthesis by default (or explicit env override binary).
            let synth_res = if let Some(runtime_bin) = override_bin {
                run_cancellable_external_synthesis(
                    Arc::clone(&mgr_bg),
                    next_gen,
                    runtime_bin,
                    root_dir,
                    wav_path.clone(),
                    spoken,
                )
                .await
            } else {
                run_cancellable_in_process_synthesis(
                    Arc::clone(&mgr_bg),
                    next_gen,
                    Arc::clone(&synth_cancel),
                    root_dir,
                    wav_path.clone(),
                    spoken,
                )
                .await
            };

            match synth_res {
                Ok(true) => {
                    // Verify generation AND that pack was not removed during synthesis.
                    let pb_still_live = mgr_bg.lock_playback().playback_gen == next_gen;
                    if !pb_still_live {
                        let _ = fs::remove_file(&wav_path);
                        return;
                    }
                    let loaded_now = Instant::now();
                    let mut pk = mgr_bg.lock_pack();
                    if !matches!(pk.state, VoicePackState::Ready { .. }) {
                        drop(pk);
                        let _ = fs::remove_file(&wav_path);
                        svc_bg.get().finish_playback_with_error(
                            next_gen,
                            "Supertonic 3 pack was removed during synthesis.".to_owned(),
                        );
                        return;
                    }
                    pk.loaded = true;
                    pk.last_used = Some(loaded_now);
                    pk.state = VoicePackState::Ready { loaded: true };
                }
                Ok(false) => {
                    let _ = fs::remove_file(&wav_path);
                    return;
                }
                Err(err) => {
                    let _ = fs::remove_file(&wav_path);
                    svc_bg.get().finish_playback_with_error(next_gen, err);
                    return;
                }
            }

            {
                let mut pb = mgr_bg.lock_playback();
                if pb.playback_gen != next_gen {
                    let _ = fs::remove_file(&wav_path);
                    return;
                }
                match spawn_os_audio_player(&wav_path) {
                    Ok((child, job)) => {
                        pb.child = Some(child);
                        pb.child_job = job;
                        pb.temp_wav = Some(wav_path.clone());
                        pb.state = PlaybackState::Playing {
                            turn_id: turn_bg.clone(),
                        };
                    }
                    Err(err) => {
                        let _ = fs::remove_file(&wav_path);
                        drop(pb);
                        svc_bg.get().finish_playback_with_error(next_gen, err);
                        return;
                    }
                }
            }
            svc_bg.get().notify_workspace_updated(None);

            let wait_res = wait_playback_child(Arc::clone(&mgr_bg), next_gen).await;
            let _ = fs::remove_file(&wav_path);
            match wait_res {
                Ok(true) => {
                    let held = {
                        let mut pb = mgr_bg.lock_playback();
                        if pb.playback_gen != next_gen {
                            return;
                        }
                        pb.state = PlaybackState::Idle;
                        pb.task_abort = None;
                        std::mem::take(&mut pb.governor_in_flight)
                    };
                    svc_bg.get().finish_playback_release(held, false);
                    svc_bg.get().notify_workspace_updated(None);
                }
                Ok(false) => {}
                Err(err) => {
                    svc_bg.get().finish_playback_with_error(next_gen, err);
                }
            }
        });

        {
            let mut pb = mgr.lock_playback();
            if pb.playback_gen == next_gen {
                pb.task_abort = Some(handle.abort_handle());
            }
        }
        Ok(PlaybackState::Synthesizing {
            turn_id: turn_owned,
        })
    }

    fn set_playback_error(&self, reason: &str) {
        let mgr = self.voice_manager();
        mgr.lock_playback().state = PlaybackState::Error {
            reason: reason.to_owned(),
        };
        self.notify_workspace_updated(None);
    }

    fn finish_playback_with_error(&self, expected_gen: u64, reason: String) {
        let mgr = self.voice_manager();
        let held = {
            let mut pb = mgr.lock_playback();
            if pb.playback_gen != expected_gen {
                return;
            }
            pb.state = PlaybackState::Error { reason };
            pb.task_abort = None;
            std::mem::take(&mut pb.governor_in_flight)
        };
        let (is_loaded, pack_ready) = {
            let mut pk = mgr.lock_pack();
            let ready = matches!(pk.state, VoicePackState::Ready { .. });
            if !ready {
                pk.loaded = false;
                pk.last_used = None;
            }
            (pk.loaded, ready)
        };
        if !pack_ready {
            mgr.drop_loaded_engine();
        }
        self.finish_playback_release(held, !is_loaded);
        self.notify_workspace_updated(None);
    }

    fn finish_playback_release(&self, held_in_flight: bool, zero_bytes: bool) {
        let finished_at = Instant::now();
        if held_in_flight {
            self.release_governor_in_flight(finished_at);
        }
        if zero_bytes {
            self.zero_supertonic_governor_bytes();
            return;
        }
        let should_schedule = {
            let mgr = self.voice_manager();
            let mut pk = mgr.lock_pack();
            if pk.loaded {
                pk.last_used = Some(finished_at);
                true
            } else {
                false
            }
        };
        if should_schedule {
            self.schedule_supertonic_idle_unload(finished_at);
        }
    }

    /// Stops any active Supertonic synthesis or playback immediately and starts the 60s idle timer.
    pub fn voice_stop_playback(&self) -> PlaybackState {
        let mgr = self.voice_manager();
        let held = {
            let mut pb = mgr.lock_playback();
            let held = VoiceDomainManager::cancel_active_playback_locked(&mut pb);
            pb.state = PlaybackState::Idle;
            held
        };
        let is_loaded = mgr.lock_pack().loaded;
        if held {
            self.finish_playback_release(true, !is_loaded);
        }
        self.notify_workspace_updated(None);
        PlaybackState::Idle
    }

    /// Dismisses a playback error banner cleanly.
    pub fn voice_dismiss_playback_error(&self) {
        let mgr = self.voice_manager();
        let mut pb = mgr.lock_playback();
        if matches!(pb.state, PlaybackState::Error { .. }) {
            pb.state = PlaybackState::Idle;
        }
        drop(pb);
        self.notify_workspace_updated(None);
    }

    // -------------------------------------------------------------------------
    // Capability B — On-Device Dictation (zero cloud speech)
    // -------------------------------------------------------------------------

    /// Starts on-device dictation while capturing `current_draft` as `initial_prefix`.
    pub fn voice_start_dictation(&self, current_draft: &str) -> Result<DictationState, String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak before starting dictation.".to_owned());
        }
        let mgr = self.voice_manager();
        let os = self.platform_capabilities().os;
        let cap = DictationCapability::for_os_with_data_dir(os, Some(&mgr.data_dir));
        if !cap.live_mic_available {
            let reason = cap
                .unavailable_reason
                .unwrap_or_else(|| "On-device dictation is unavailable on this host.".to_owned());
            self.set_dictation_error(&reason);
            return Err(reason);
        }
        let Some(helper_bin) = locate_dictation_helper(Some(&mgr.data_dir)) else {
            let reason = "On-device dictation runtime is not bundled in this build yet. \
                          Your draft was preserved."
                .to_owned();
            self.set_dictation_error(&reason);
            return Err(reason);
        };

        if let Err(reason) = verify_dictation_helper(&helper_bin) {
            self.set_dictation_error(&reason);
            return Err(reason);
        }

        let dict_gen = self.voice_begin_dictation_session(current_draft)?;
        let svc_bg = OffRuntimeServiceHandle::new(self.clone());
        let mgr_bg = Arc::clone(&mgr);
        let handle = self.runtime_bridge().spawn(async move {
            let spawn_res = tokio::task::spawn_blocking(move || {
                let mut cmd = Command::new(&helper_bin);
                cmd.arg("--stream")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(CREATE_NO_WINDOW);
                }
                configure_child_death_signal(&mut cmd);
                let child = cmd
                    .spawn()
                    .map_err(|e| format!("Could not start on-device dictation helper: {e}"))?;
                let job = ProcessJobObject::attach_pid(child.id()).ok();
                Ok::<_, String>((child, job))
            })
            .await;

            let (mut child, job) = match spawn_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(err)) => {
                    mgr_bg.mark_dictation_stream_done(dict_gen);
                    svc_bg.get().set_dictation_error_if_gen(dict_gen, err);
                    return;
                }
                Err(err) => {
                    mgr_bg.mark_dictation_stream_done(dict_gen);
                    svc_bg.get().set_dictation_error_if_gen(
                        dict_gen,
                        format!("On-device dictation startup interrupted: {err}"),
                    );
                    return;
                }
            };

            let child_stdin = child.stdin.take();
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            {
                let mut dc = mgr_bg.lock_dictation();
                if dc.dictation_gen != dict_gen {
                    drop(child_stdin);
                    if let Some(j) = job {
                        j.terminate_all();
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    mgr_bg.mark_dictation_stream_done(dict_gen);
                    return;
                }
                dc.child_stdin = child_stdin;
                dc.child = Some(child);
                dc.child_job = job;
            }

            let stderr_task = tokio::task::spawn_blocking(move || {
                let mut buf = Vec::new();
                if let Some(r) = stderr {
                    let _ = r.take(8 * 1024).read_to_end(&mut buf);
                }
                String::from_utf8_lossy(&buf).trim().to_owned()
            });

            if let Some(out) = stdout {
                let svc_stream = svc_bg.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        let cleaned = line.trim();
                        if cleaned.is_empty() {
                            continue;
                        }
                        let (is_final, text) = if let Some(rest) = cleaned.strip_prefix("FINAL:") {
                            (true, rest.trim())
                        } else if let Some(rest) = cleaned.strip_prefix("PARTIAL:") {
                            (false, rest.trim())
                        } else {
                            (true, cleaned)
                        };
                        if svc_stream
                            .get()
                            .voice_apply_dictation_stream_chunk(dict_gen, text, is_final)
                            .is_none()
                        {
                            break;
                        }
                    }
                })
                .await;
            }
            mgr_bg.mark_dictation_stream_done(dict_gen);

            // Take child OUT of mutex before waiting so we never hold a lock across blocking I/O.
            let (taken_child, was_stopping) = {
                let mut dc = mgr_bg.lock_dictation();
                if dc.dictation_gen != dict_gen {
                    return;
                }
                drop(dc.child_stdin.take());
                dc.child_job = None;
                (dc.child.take(), dc.stopping)
            };
            let exit_status = if let Some(mut c) = taken_child {
                tokio::task::spawn_blocking(move || c.wait())
                    .await
                    .ok()
                    .and_then(Result::ok)
            } else {
                None
            };
            let stderr_msg = stderr_task.await.unwrap_or_default();

            if !was_stopping
                && let Some(status) = exit_status
                && !status.success()
            {
                let detail = if stderr_msg.is_empty() {
                    format!("On-device dictation helper stopped ({status}).")
                } else {
                    format!("On-device dictation failed: {stderr_msg}")
                };
                svc_bg.get().set_dictation_error_if_gen(dict_gen, detail);
                return;
            }

            let mut dc = mgr_bg.lock_dictation();
            if dc.dictation_gen == dict_gen {
                let completed_draft = dc.last_emitted_draft.clone();
                dc.last_completed = Some((dict_gen, completed_draft));
                dc.stopping = false;
                dc.state = DictationState::Idle;
                dc.task_abort = None;
                drop(dc);
                svc_bg.get().notify_workspace_updated(None);
            }
        });

        {
            let mut dc = mgr.lock_dictation();
            if dc.dictation_gen == dict_gen {
                dc.task_abort = Some(handle.abort_handle());
            }
        }
        Ok(mgr.lock_dictation().state.clone())
    }

    /// Enters a generation-fenced on-device dictation session capturing `current_draft` as
    /// `initial_prefix` (refused honestly on platforms where dictation is unavailable).
    pub fn voice_begin_dictation_session(&self, current_draft: &str) -> Result<u64, String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak before starting dictation.".to_owned());
        }
        let os = self.platform_capabilities().os;
        let cap = DictationCapability::for_os(os);
        if !cap.os_supported {
            let reason = cap.unavailable_reason.unwrap_or_else(|| {
                "On-device dictation is unavailable on this operating system.".to_owned()
            });
            self.set_dictation_error(&reason);
            return Err(reason);
        }
        let mgr = self.voice_manager();
        let dict_gen = {
            let mut dc = mgr.lock_dictation();
            VoiceDomainManager::cancel_active_dictation_locked(&mut dc);
            let next_gen = dc.dictation_gen;
            dc.original_prefix = current_draft.to_owned();
            dc.prefix_text = current_draft.to_owned();
            dc.finalized_text.clear();
            dc.last_emitted_draft = current_draft.to_owned();
            dc.last_completed = None;
            dc.state = DictationState::Listening {
                initial_prefix: current_draft.to_owned(),
                live_transcript: String::new(),
                composed_draft: current_draft.to_owned(),
                generation: next_gen,
            };
            next_gen
        };
        self.notify_workspace_updated(None);
        Ok(dict_gen)
    }

    /// Syncs a live manual user edit from the active composer into an ongoing dictation session
    /// so subsequent partial/final transcript chunks append cleanly without clobbering edits.
    pub fn voice_sync_live_draft(&self, generation: u64, live_draft_now: &str) {
        let mgr = self.voice_manager();
        let mut dc = mgr.lock_dictation();
        if dc.dictation_gen != generation || !matches!(dc.state, DictationState::Listening { .. }) {
            return;
        }
        if live_draft_now == dc.last_emitted_draft {
            return;
        }
        dc.prefix_text = live_draft_now.to_owned();
        dc.finalized_text.clear();
        dc.last_emitted_draft = live_draft_now.to_owned();
        dc.state = DictationState::Listening {
            initial_prefix: dc.original_prefix.clone(),
            live_transcript: String::new(),
            composed_draft: live_draft_now.to_owned(),
            generation,
        };
    }

    /// Applies a streamed helper chunk under a single lock so concurrent `voice_sync_live_draft`
    /// manual edits can never be clobbered by a stale `last_emitted_draft` read.
    fn voice_apply_dictation_stream_chunk(
        &self,
        generation: u64,
        chunk: &str,
        is_final: bool,
    ) -> Option<String> {
        let mgr = self.voice_manager();
        let merged = {
            let mut dc = mgr.lock_dictation();
            if dc.dictation_gen != generation
                || !matches!(dc.state, DictationState::Listening { .. })
            {
                return None;
            }
            let combined = compose_dictated_draft(&dc.finalized_text, chunk);
            if is_final {
                dc.finalized_text = combined.clone();
            }
            let merged = compose_dictated_draft(&dc.prefix_text, &combined);
            dc.last_emitted_draft = merged.clone();
            dc.state = DictationState::Listening {
                initial_prefix: dc.original_prefix.clone(),
                live_transcript: combined,
                composed_draft: merged.clone(),
                generation,
            };
            merged
        };
        self.notify_workspace_updated(None);
        Some(merged)
    }

    /// Stops dictation cleanly, giving any active helper a brief EOF/SIGTERM grace window to flush
    /// its `FINAL:` transcript before escalating to process termination (never losing text).
    pub fn voice_stop_dictation(&self) -> String {
        let mgr = self.voice_manager();
        let (active_gen, wait_for_flush) = {
            let mut dc = mgr.lock_dictation();
            let active_gen = dc.dictation_gen;
            let has_helper = dc.child.is_some() || dc.child_stdin.is_some();
            if has_helper && matches!(dc.state, DictationState::Listening { .. }) {
                dc.stopping = true;
                drop(dc.child_stdin.take());
                #[cfg(unix)]
                if let Some(child) = dc.child.as_ref() {
                    // SAFETY: Sending POSIX SIGTERM to our live direct child PID for clean `FINAL:` flush.
                    unsafe {
                        let _ = libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
                    }
                }
                (active_gen, true)
            } else {
                (active_gen, false)
            }
        };

        if wait_for_flush {
            let deadline = Instant::now() + DICTATION_STOP_GRACE;
            let (lock, cvar) = &*mgr.dictation_stream_done;
            let mut done = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while *done < active_gen {
                let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                    break;
                };
                if rem.is_zero() {
                    break;
                }
                let (next, res) = cvar
                    .wait_timeout(done, rem)
                    .unwrap_or_else(PoisonError::into_inner);
                done = next;
                if res.timed_out() {
                    break;
                }
            }
        }

        let final_draft = {
            let mut dc = mgr.lock_dictation();
            if dc.dictation_gen != active_gen {
                return dc.last_emitted_draft.clone();
            }
            let draft = match &dc.state {
                DictationState::Listening { composed_draft, .. } => composed_draft.clone(),
                _ => dc.last_emitted_draft.clone(),
            };
            VoiceDomainManager::cancel_active_dictation_locked(&mut dc);
            dc.last_completed = Some((active_gen, draft.clone()));
            dc.state = DictationState::Idle;
            draft
        };
        self.notify_workspace_updated(None);
        final_draft
    }

    /// Cancels dictation and restores the exact original `initial_prefix`.
    pub fn voice_cancel_dictation(&self) -> String {
        let mgr = self.voice_manager();
        let preserved_prefix = {
            let mut dc = mgr.lock_dictation();
            let prefix = dc.original_prefix.clone();
            VoiceDomainManager::cancel_active_dictation_locked(&mut dc);
            dc.prefix_text = prefix.clone();
            dc.finalized_text.clear();
            dc.last_emitted_draft = prefix.clone();
            dc.last_completed = None;
            dc.state = DictationState::Idle;
            prefix
        };
        self.notify_workspace_updated(None);
        preserved_prefix
    }

    /// Dismisses a dictation error cleanly.
    pub fn voice_dismiss_dictation_error(&self) {
        let mgr = self.voice_manager();
        let mut dc = mgr.lock_dictation();
        if matches!(dc.state, DictationState::Error { .. }) {
            dc.state = DictationState::Idle;
        }
        drop(dc);
        self.notify_workspace_updated(None);
    }

    fn set_dictation_error(&self, reason: &str) {
        let mgr = self.voice_manager();
        let mut dc = mgr.lock_dictation();
        VoiceDomainManager::cancel_active_dictation_locked(&mut dc);
        dc.state = DictationState::Error {
            reason: reason.to_owned(),
        };
        drop(dc);
        self.notify_workspace_updated(None);
    }

    fn set_dictation_error_if_gen(&self, expected_gen: u64, reason: String) {
        let mgr = self.voice_manager();
        let mut dc = mgr.lock_dictation();
        if dc.dictation_gen != expected_gen {
            return;
        }
        VoiceDomainManager::cancel_active_dictation_locked(&mut dc);
        dc.state = DictationState::Error { reason };
        drop(dc);
        self.notify_workspace_updated(None);
    }

    /// Transcribes a local PCM WAV file strictly on-device (rejecting symlinks & non-WAV input).
    pub fn voice_transcribe_local_wav(&self, wav_path: &Path) -> Result<String, String> {
        self.voice_transcribe_local_wav_with_duration(wav_path)
            .map(|r| r.transcript)
    }

    /// Transcribes a local PCM WAV file strictly on-device and returns both text and WAV duration.
    pub fn voice_transcribe_local_wav_with_duration(
        &self,
        wav_path: &Path,
    ) -> Result<TranscribedWav, String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak before importing a voice recording.".to_owned());
        }
        let invalid = || "Choose a local PCM WAV recording under 32 MB.".to_owned();
        let Some((mut file, meta)) =
            open_regular_file_no_follow(wav_path, "voice WAV recording").map_err(|_| invalid())?
        else {
            return Err("Selected WAV file was not found.".to_owned());
        };
        if meta.len() < 44 || meta.len() > MAX_WAV_IMPORT_BYTES {
            return Err(invalid());
        }
        let mut data = Vec::with_capacity(meta.len() as usize);
        file.read_to_end(&mut data).map_err(|_| invalid())?;
        if !data.starts_with(b"RIFF") || data.get(8..12) != Some(b"WAVE") {
            return Err(invalid());
        }
        let duration_seconds = parse_pcm_wav_duration_secs(&data).unwrap_or(0.0);

        let os = self.platform_capabilities().os;
        if os == "linux" {
            return Err("Offline WAV transcription is not yet available on Linux \
                 (no local offline STT worker is staged; cloud speech is never used)."
                .to_owned());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut cmd = Command::new(system_powershell());
            cmd.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                WINDOWS_TRANSCRIBE_PS1,
            ])
            .creation_flags(CREATE_NO_WINDOW);
            let (status, stdout, _) =
                run_command_bounded(cmd, Some(&data), WAV_TRANSCRIBE_TIMEOUT, "Windows Speech")?;
            if !status.success() {
                return Err(
                    "Offline recognition could not process this WAV. Install English \
                     speech recognition in Windows language settings."
                        .to_owned(),
                );
            }
            let text = String::from_utf8(stdout)
                .map_err(|_| "Windows Speech returned unreadable text.".to_owned())?;
            let cleaned = text.trim().trim_start_matches('\u{feff}').trim();
            if cleaned.is_empty() {
                return Err("Windows Speech found no words in this recording.".to_owned());
            }
            Ok(TranscribedWav {
                transcript: cleaned.to_owned(),
                duration_seconds,
            })
        }
        #[cfg(not(windows))]
        {
            let mgr = self.voice_manager();
            let Some(helper_bin) = locate_dictation_helper(Some(&mgr.data_dir)) else {
                return Err(
                    "WAV file verified as valid PCM RIFF/WAVE, but no local FluidAudio / \
                     Apple Speech helper (`cloak-dictate`) is staged yet. Paste or type \
                     the transcript below to save an encrypted Voice Note."
                        .to_owned(),
                );
            };
            verify_dictation_helper(&helper_bin)?;
            let mut cmd = Command::new(helper_bin);
            cmd.arg("--wav").arg(wav_path);
            let (status, stdout, stderr) = run_command_bounded(
                cmd,
                None,
                WAV_TRANSCRIBE_TIMEOUT,
                "Local speech transcription helper",
            )?;
            if !status.success() {
                let err = String::from_utf8_lossy(&stderr).trim().to_owned();
                return Err(if err.is_empty() {
                    "Local speech helper could not transcribe this WAV.".to_owned()
                } else {
                    err
                });
            }
            let text = String::from_utf8(stdout)
                .map_err(|_| "Local speech helper returned unreadable UTF-8.".to_owned())?;
            let cleaned = text.trim();
            if cleaned.is_empty() {
                return Err("No speech was detected in this WAV recording.".to_owned());
            }
            Ok(TranscribedWav {
                transcript: cleaned.to_owned(),
                duration_seconds,
            })
        }
    }

    // -------------------------------------------------------------------------
    // Capability C — Encrypted Voice Notes (`voice-inbox.sqlite3`)
    // -------------------------------------------------------------------------

    /// Lists all encrypted voice notes from `voice-inbox.sqlite3` (strictly read-only).
    pub fn voice_list_notes(&self) -> Result<Vec<VoiceNote>, String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak to view encrypted voice notes.".to_owned());
        }
        let root = self.data_dir();
        let Some(db) = open_voice_notes_db_readonly(&root)? else {
            return Ok(Vec::new());
        };
        let store = SecretStore::new(&root);
        let mut stmt = db
            .prepare("SELECT id, sealed FROM voice_notes ORDER BY rowid DESC")
            .map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
        let mut notes = Vec::new();
        for row in rows {
            let (id_str, sealed) = row.map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
            let id = Uuid::parse_str(&id_str).map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
            notes.push(unseal_voice_note(&store, id, &sealed)?);
        }
        Ok(notes)
    }

    /// Saves an encrypted voice note into `voice-inbox.sqlite3` using `SecretStore`
    /// (`"regents-cloak/voice/v1/{id}"`). Zero plaintext transcript ever touches SQLite.
    pub fn voice_save_note(
        &self,
        id: Option<Uuid>,
        title: String,
        duration_seconds: f64,
        source: VoiceNoteSource,
        transcript: String,
    ) -> Result<VoiceNote, String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak before saving a voice note.".to_owned());
        }
        let title_trimmed = title.trim();
        if title_trimmed.is_empty() || title_trimmed.chars().count() > MAX_TITLE_CHARS {
            return Err("Give the voice note a title under 256 characters.".to_owned());
        }
        if !duration_seconds.is_finite() || duration_seconds < 0.0 {
            return Err("The recording length is unreadable.".to_owned());
        }
        if transcript.trim().is_empty() || transcript.len() > MAX_TRANSCRIPT_BYTES {
            return Err("The transcript is empty or over 128 KB.".to_owned());
        }
        let root = self.data_dir();
        let note_id = id.unwrap_or_else(Uuid::new_v4);
        let note = VoiceNote {
            id: note_id,
            title: title_trimmed.to_owned(),
            created: Utc::now().to_rfc3339(),
            duration_seconds,
            source,
            transcript,
            local_summary: None,
            action_items: Vec::new(),
            model_used: None,
        };
        let saved = with_voice_tx(&root, NOTE_UNSAVED_MSG, |tx| {
            if let Some(existing_bytes) = tx
                .query_row(
                    "SELECT sealed FROM voice_notes WHERE id=?1",
                    [note_id.to_string()],
                    |r| r.get::<_, Vec<u8>>(0),
                )
                .optional()
                .map_err(|_| NOTE_UNSAVED_MSG.to_owned())?
            {
                let existing =
                    unseal_voice_note(&SecretStore::new(&root), note_id, &existing_bytes)?;
                return if existing.transcript == note.transcript {
                    Ok(existing)
                } else {
                    Err("A different transcript was already saved for this recording.".to_owned())
                };
            }
            let sealed = seal_voice_note(&root, &note)?;
            tx.execute(
                "INSERT INTO voice_notes (id, sealed) VALUES (?1, ?2)",
                params![note_id.to_string(), sealed],
            )
            .map_err(|_| NOTE_UNSAVED_MSG.to_owned())?;
            Ok(note)
        })?;
        self.voice_manager()
            .notes_revision
            .fetch_add(1, Ordering::Relaxed);
        self.notify_workspace_updated(None);
        Ok(saved)
    }

    /// Reopens and decrypts a single voice note fresh from `voice-inbox.sqlite3`.
    pub fn voice_reopen_note(&self, id: Uuid) -> Result<VoiceNote, String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak to view encrypted voice notes.".to_owned());
        }
        let root = self.data_dir();
        let Some(db) = open_voice_notes_db_readonly(&root)? else {
            return Err("This voice note is unavailable.".to_owned());
        };
        read_saved_note(&db, &root, id)
    }

    /// Permanently deletes a voice note from `voice-inbox.sqlite3` (`PRAGMA secure_delete = ON`).
    pub fn voice_delete_note(&self, id: Uuid) -> Result<(), String> {
        if self.is_voice_session_locked() {
            return Err("Unlock Cloak before deleting a voice note.".to_owned());
        }
        let root = self.data_dir();
        if !root.join(VOICE_NOTES_DB_FILE).exists() {
            return Ok(());
        }
        with_voice_tx(
            &root,
            "Cloak could not delete this voice note. Try again.",
            |tx| {
                tx.execute("DELETE FROM voice_notes WHERE id=?1", [id.to_string()])
                    .map(drop)
                    .map_err(|_| "Cloak could not delete this voice note. Try again.".to_owned())
            },
        )?;
        self.voice_manager()
            .notes_revision
            .fetch_add(1, Ordering::Relaxed);
        self.notify_workspace_updated(None);
        Ok(())
    }

    /// Summarizes a saved encrypted voice note strictly against a `127.0.0.1` loopback local
    /// model (zero cloud egress, never holds SQLite write locks across network I/O).
    pub async fn voice_summarize_note_loopback_async(
        &self,
        id: Uuid,
        explicit_loopback_url: Option<String>,
        model_override: Option<String>,
    ) -> Result<VoiceNote, String> {
        let root = self.data_dir();
        let note = {
            let root_r = root.clone();
            tokio::task::spawn_blocking(move || {
                let Some(db) = open_voice_notes_db_readonly(&root_r)? else {
                    return Err("This voice note is unavailable.".to_owned());
                };
                read_saved_note(&db, &root_r, id)
            })
            .await
            .map_err(|_| "Cloak was interrupted. Try again.".to_owned())??
        };

        let (managed_url, managed_model, readonly_dir) = {
            let g = self.inner.lock().expect("service lock");
            let st = g.workspace_agent.managed_llama.status();
            (st.base_url, st.model_name, g.readonly_host_dir.clone())
        };
        let cfg = load_readonly_cloak_config(&root, readonly_dir.as_deref());

        let (raw_url, mut model_name) = if let Some(explicit) = explicit_loopback_url {
            if !is_loopback_url(&explicit) {
                return Err(format!(
                    "Refused non-loopback summary endpoint '{explicit}'. \
                     Voice Note summaries only run on 127.0.0.1."
                ));
            }
            let m = model_override
                .or(managed_model)
                .unwrap_or_else(|| cfg.default_model.clone());
            (explicit, m)
        } else if let Some(url) = managed_url.filter(|u| is_loopback_url(u)) {
            let m = model_override
                .or(managed_model)
                .unwrap_or_else(|| cfg.default_model.clone());
            (url, m)
        } else if let Some(cfg_url) = cfg.local_server_url.clone() {
            if !is_loopback_url(&cfg_url) {
                return Err(NO_LOCAL_MODEL_MSG.to_owned());
            }
            (
                cfg_url,
                model_override.unwrap_or_else(|| cfg.default_model.clone()),
            )
        } else if let Ok(env_url) = std::env::var("CLOAK_LOCAL_SERVER_URL") {
            if !is_loopback_url(&env_url) {
                return Err(NO_LOCAL_MODEL_MSG.to_owned());
            }
            (
                env_url,
                model_override.unwrap_or_else(|| cfg.default_model.clone()),
            )
        } else {
            let discovered = discover_loopback_servers(Duration::from_millis(600)).await;
            let Some(srv) = discovered
                .into_iter()
                .find(|s| is_loopback_url(&s.base_url))
            else {
                return Err(NO_LOCAL_MODEL_MSG.to_owned());
            };
            let picked = model_override
                .or_else(|| srv.models.first().cloned())
                .unwrap_or_else(|| cfg.default_model.clone());
            (srv.base_url, picked)
        };

        let canonical_url = canonicalize_loopback_to_numeric(&raw_url).ok_or_else(|| {
            "Refused non-loopback summary endpoint. Voice Note summaries only run on 127.0.0.1."
                .to_owned()
        })?;
        let upstream = LoopbackUpstreamAdapter::new(Some(canonical_url))
            .map_err(|e| format!("Local loopback server rejected: {e}"))?;
        let prompt = voice_note_summary_prompt(&note.transcript, &note.title);
        let body = serde_json::to_vec(&json!({
            "model": model_name,
            "messages": [{ "role": "user", "content": prompt }],
            "stream": true,
        }))
        .map_err(|e| format!("Could not encode summary request: {e}"))?;

        let mut rx = upstream
            .complete_stream(DoorRoute::Local, body, "", None)
            .await
            .map_err(|e| {
                format!(
                    "Local model on 127.0.0.1 could not summarize: {}",
                    e.message
                )
            })?;

        let mut reply = String::new();
        while let Some(ev) = rx.recv().await {
            match ev {
                StreamEvent::Started { model_version, .. } => {
                    if let Some(mv) = model_version
                        && !mv.trim().is_empty()
                    {
                        model_name = mv;
                    }
                }
                StreamEvent::TextDelta { text } => reply.push_str(&text),
                StreamEvent::Failed { message, .. } => {
                    return Err(format!("Local summary failed: {message}"));
                }
                _ => {}
            }
        }
        if reply.trim().is_empty() {
            return Err("Local model returned an empty summary.".to_owned());
        }
        let (summary, action_items) = parse_voice_note_summary(&reply);
        let root_w = root.clone();
        let updated = tokio::task::spawn_blocking(move || {
            with_voice_tx(&root_w, SUMMARY_UNSAVED_MSG, |tx| {
                let mut live = read_saved_note(tx, &root_w, id)?;
                live.local_summary = Some(summary);
                live.action_items = action_items;
                live.model_used = Some(model_name);
                let sealed = seal_voice_note(&root_w, &live)?;
                tx.execute(
                    "UPDATE voice_notes SET sealed=?2 WHERE id=?1",
                    params![id.to_string(), sealed],
                )
                .map_err(|_| SUMMARY_UNSAVED_MSG.to_owned())?;
                Ok(live)
            })
        })
        .await
        .map_err(|_| "Cloak was interrupted. Try again.".to_owned())??;
        self.voice_manager()
            .notes_revision
            .fetch_add(1, Ordering::Relaxed);
        self.notify_workspace_updated(None);
        Ok(updated)
    }

    /// Spawns a local-loopback Voice Note summarization task on the shared `RuntimeBridge`.
    pub fn voice_spawn_summarize_note_loopback(
        &self,
        id: Uuid,
        explicit_loopback_url: Option<String>,
        model_override: Option<String>,
    ) -> smol::channel::Receiver<Result<VoiceNote, String>> {
        let (tx, rx) = smol::channel::bounded(1);
        let svc = OffRuntimeServiceHandle::new(self.clone());
        self.runtime_bridge().spawn(async move {
            let res = svc
                .get()
                .voice_summarize_note_loopback_async(id, explicit_loopback_url, model_override)
                .await;
            let _ = tx.send(res).await;
        });
        rx
    }

    /// Spawns an off-UI-thread local WAV transcription job returning text + WAV duration.
    pub fn voice_spawn_transcribe_local_wav(
        &self,
        wav_path: PathBuf,
    ) -> smol::channel::Receiver<Result<TranscribedWav, String>> {
        let (tx, rx) = smol::channel::bounded(1);
        let svc = OffRuntimeServiceHandle::new(self.clone());
        self.runtime_bridge().spawn(async move {
            let res = tokio::task::spawn_blocking(move || {
                svc.get()
                    .voice_transcribe_local_wav_with_duration(&wav_path)
            })
            .await
            .unwrap_or_else(|_| Err("WAV transcription interrupted.".to_owned()));
            let _ = tx.send(res).await;
        });
        rx
    }
}

// -----------------------------------------------------------------------------
// In-Process 3-OS Supertonic 3 ONNX Runtime Engine (4-Stage Offline Pipeline)
// -----------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct TtsConfigJson {
    ae: AeConfigJson,
    ttl: TtlConfigJson,
}

#[derive(Debug, Deserialize)]
struct AeConfigJson {
    sample_rate: usize,
    base_chunk_size: usize,
}

#[derive(Debug, Deserialize)]
struct TtlConfigJson {
    chunk_compress_factor: usize,
    latent_dim: usize,
}

#[derive(Debug, Deserialize)]
struct VoiceStyleJson {
    style_ttl: VoiceStyleComponentJson,
    style_dp: VoiceStyleComponentJson,
}

#[derive(Debug, Deserialize)]
struct VoiceStyleComponentJson {
    data: Vec<Vec<Vec<f32>>>,
    dims: Vec<usize>,
}

struct SupertonicVoiceStyle {
    ttl_values: Vec<f32>,
    ttl_dims: Vec<usize>,
    dp_values: Vec<f32>,
    dp_dims: Vec<usize>,
}

fn read_json_err<T: serde::de::DeserializeOwned>(path: &Path, name: &str) -> Result<T, String> {
    let bytes = fs::read(path).map_err(|e| format!("Failed reading {name}: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("Invalid {name}: {e}"))
}

impl SupertonicVoiceStyle {
    fn load(path: &Path) -> Result<Self, String> {
        let parsed: VoiceStyleJson = read_json_err(path, "voice style")?;
        let flatten = |data: &[Vec<Vec<f32>>]| -> Vec<f32> {
            data.iter()
                .flat_map(|x| x.iter().flat_map(|r| r.iter().copied()))
                .collect()
        };
        let ttl_values = flatten(&parsed.style_ttl.data);
        let dp_values = flatten(&parsed.style_dp.data);
        let checked_product = |dims: &[usize]| -> Result<usize, String> {
            if dims.is_empty() {
                return Err("Voice style tensor dimensions are empty.".to_owned());
            }
            dims.iter()
                .try_fold(1usize, |acc, &d| acc.checked_mul(d))
                .ok_or_else(|| "Voice style tensor dimensions overflow.".to_owned())
        };
        let ttl_expected = checked_product(&parsed.style_ttl.dims)?;
        let dp_expected = checked_product(&parsed.style_dp.dims)?;
        if ttl_values.len() != ttl_expected || dp_values.len() != dp_expected {
            return Err("Voice style tensor dimensions do not match data length.".to_owned());
        }
        Ok(Self {
            ttl_values,
            ttl_dims: parsed.style_ttl.dims,
            dp_values,
            dp_dims: parsed.style_dp.dims,
        })
    }
}

fn shared_ort_env() -> Result<&'static ort::environment::Environment, String> {
    static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        ort::init()
            .with_name("cloak-supertonic3")
            .with_telemetry(false)
            .build()
            .map_err(|e| format!("ONNX Runtime environment init failed: {e}"))
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Initializes the shared in-process ONNX Runtime environment (verifying linking & availability).
pub fn verify_ort_runtime_init() -> Result<(), String> {
    shared_ort_env().map(|_| ())
}

struct LoadedSupertonicEngine {
    sample_rate: usize,
    base_chunk_size: usize,
    chunk_compress_factor: usize,
    latent_dim: usize,
    indexer: Vec<i64>,
    style: SupertonicVoiceStyle,
    duration_predictor: Session,
    text_encoder: Session,
    vector_estimator: Session,
    vocoder: Session,
}

struct SynthesisParams<'a> {
    lang: &'a str,
    total_steps: usize,
    speed: f32,
    silence_seconds: f32,
    deadline: Instant,
}

impl LoadedSupertonicEngine {
    fn load_cancellable<F: Fn() -> bool>(
        root_dir: &Path,
        is_cancelled: &F,
    ) -> Result<Option<Self>, String> {
        if is_cancelled() {
            return Ok(None);
        }
        let tts: TtsConfigJson = read_json_err(&root_dir.join("onnx/tts.json"), "tts.json")?;
        if tts.ae.sample_rate == 0
            || tts.ae.base_chunk_size == 0
            || tts.ttl.chunk_compress_factor == 0
            || tts.ttl.latent_dim == 0
        {
            return Err("Invalid tts.json: audio/latent dimensions must be non-zero.".to_owned());
        }
        let indexer: Vec<i64> = read_json_err(
            &root_dir.join("onnx/unicode_indexer.json"),
            "unicode_indexer.json",
        )?;
        let style = SupertonicVoiceStyle::load(
            &root_dir.join(format!("voice_styles/{SUPERTONIC_VOICE_NAME}.json")),
        )?;
        let env = shared_ort_env()?;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(1, 4));
        let load_session = |rel: &str| -> Result<Option<Session>, String> {
            if is_cancelled() {
                return Ok(None);
            }
            let session = Session::builder(env)
                .map_err(|e| format!("ONNX Runtime init failed ({rel}): {e}"))?
                .with_intra_threads(threads)
                .map_err(|e| format!("ONNX thread config failed ({rel}): {e}"))?
                .commit_from_file(root_dir.join(rel))
                .map_err(|e| format!("Failed loading ONNX model {rel}: {e}"))?;
            Ok(Some(session))
        };
        let Some(duration_predictor) = load_session("onnx/duration_predictor.onnx")? else {
            return Ok(None);
        };
        let Some(text_encoder) = load_session("onnx/text_encoder.onnx")? else {
            return Ok(None);
        };
        let Some(vector_estimator) = load_session("onnx/vector_estimator.onnx")? else {
            return Ok(None);
        };
        let Some(vocoder) = load_session("onnx/vocoder.onnx")? else {
            return Ok(None);
        };
        Ok(Some(Self {
            sample_rate: tts.ae.sample_rate,
            base_chunk_size: tts.ae.base_chunk_size,
            chunk_compress_factor: tts.ttl.chunk_compress_factor,
            latent_dim: tts.ttl.latent_dim,
            indexer,
            style,
            duration_predictor,
            text_encoder,
            vector_estimator,
            vocoder,
        }))
    }

    fn synthesize_cancellable<F: Fn() -> bool>(
        &mut self,
        text: &str,
        params: &SynthesisParams<'_>,
        is_cancelled: &F,
    ) -> Result<Option<(Vec<f32>, u32)>, String> {
        let chunks = supertonic_chunk_text(text, SUPERTONIC_MAX_CHUNK_LATIN);
        if chunks.is_empty() {
            return Err("There is nothing to read aloud.".to_owned());
        }
        let silence = (params.silence_seconds.max(0.0) * self.sample_rate as f32) as usize;
        let mut all = Vec::new();
        for (idx, chunk) in chunks.iter().enumerate() {
            if is_cancelled() {
                return Ok(None);
            }
            if Instant::now() >= params.deadline {
                return Err("Supertonic synthesis timed out.".to_owned());
            }
            let Some(samples) = self.infer_chunk(chunk, params, is_cancelled)? else {
                return Ok(None);
            };
            if idx > 0 && silence > 0 {
                all.resize(all.len() + silence, 0.0);
            }
            all.extend_from_slice(&samples);
        }
        if all.is_empty() {
            return Err("Supertonic 3 produced empty audio.".to_owned());
        }
        Ok(Some((all, self.sample_rate as u32)))
    }

    fn infer_chunk<F: Fn() -> bool>(
        &mut self,
        chunk: &str,
        params: &SynthesisParams<'_>,
        is_cancelled: &F,
    ) -> Result<Option<Vec<f32>>, String> {
        macro_rules! tensor {
            ($lbl:expr, $shape:expr, $data:expr) => {
                Tensor::from_array(($shape, $data))
                    .map_err(|e| format!("{} tensor error: {e}", $lbl))?
            };
        }
        macro_rules! extract {
            ($out:expr, $stage:expr) => {
                $out[0]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("{} output extract failed: {e}", $stage))?
            };
        }

        let ids: Vec<i64> = supertonic_preprocess_text(chunk, params.lang)
            .chars()
            .map(|ch| self.indexer.get(ch as usize).copied().unwrap_or(-1))
            .collect();
        let text_len = ids.len();
        if text_len == 0 {
            return Ok(Some(Vec::new()));
        }
        let text_mask = vec![1.0_f32; text_len];

        let dp_out = self
            .duration_predictor
            .run(ort::inputs![
                "text_ids" => tensor!("text_ids", [1usize, text_len], ids.clone()),
                "text_mask" => tensor!("text_mask", [1usize, 1, text_len], text_mask.clone()),
                "style_dp" => tensor!("style_dp", self.style.dp_dims.clone(), self.style.dp_values.clone()),
            ])
            .map_err(|e| format!("duration_predictor inference failed: {e}"))?;
        let raw_dur = extract!(dp_out, "duration_predictor")
            .1
            .first()
            .copied()
            .unwrap_or(0.5);
        let safe_dur = if raw_dur.is_finite() && raw_dur > 0.0 {
            raw_dur
        } else {
            0.5
        };
        let duration = (safe_dur / params.speed.max(0.05)).clamp(0.05, MAX_CHUNK_DURATION_SECS);
        drop(dp_out);

        if is_cancelled() {
            return Ok(None);
        }

        let te_out = self
            .text_encoder
            .run(ort::inputs![
                "text_ids" => tensor!("text_encoder text_ids", [1usize, text_len], ids),
                "text_mask" => tensor!("text_encoder text_mask", [1usize, 1, text_len], text_mask.clone()),
                "style_ttl" => tensor!("style_ttl", self.style.ttl_dims.clone(), self.style.ttl_values.clone()),
            ])
            .map_err(|e| format!("text_encoder inference failed: {e}"))?;
        let (te_shape, te_slice) = extract!(te_out, "text_encoder");
        let emb_shape: Vec<usize> = te_shape
            .iter()
            .map(|&d| {
                usize::try_from(d)
                    .map_err(|_| format!("text_encoder returned negative dimension {d}"))
            })
            .collect::<Result<_, _>>()?;
        let emb_data: Vec<f32> = te_slice.to_vec();
        drop(te_out);

        let mut rng = rand::thread_rng();
        let (mut latent, latent_mask, channels, latent_len) = supertonic_sample_noisy_latent(
            duration,
            self.sample_rate,
            self.base_chunk_size,
            self.chunk_compress_factor,
            self.latent_dim,
            || rng.r#gen::<f32>(),
        );
        if latent_len == 0 {
            return Ok(Some(Vec::new()));
        }

        for step in 0..params.total_steps {
            if is_cancelled() {
                return Ok(None);
            }
            if Instant::now() >= params.deadline {
                return Err("Supertonic synthesis timed out.".to_owned());
            }
            let ve_out = self
                .vector_estimator
                .run(ort::inputs![
                    "noisy_latent" => tensor!("noisy_latent", [1usize, channels, latent_len], latent),
                    "text_emb" => tensor!("text_emb", emb_shape.clone(), emb_data.clone()),
                    "style_ttl" => tensor!(
                        "vector_estimator style_ttl",
                        self.style.ttl_dims.clone(),
                        self.style.ttl_values.clone()
                    ),
                    "latent_mask" => tensor!("latent_mask", [1usize, 1, latent_len], latent_mask.clone()),
                    "text_mask" => tensor!(
                        "vector_estimator text_mask",
                        [1usize, 1, text_len],
                        text_mask.clone()
                    ),
                    "current_step" => tensor!("current_step", [1usize], vec![step as f32]),
                    "total_step" => tensor!("total_step", [1usize], vec![params.total_steps as f32]),
                ])
                .map_err(|e| format!("vector_estimator step {step} failed: {e}"))?;
            latent = extract!(ve_out, "vector_estimator").1.to_vec();
            let expected_latent = channels.saturating_mul(latent_len);
            if latent.len() != expected_latent {
                return Err(format!(
                    "vector_estimator step {step} returned {} floats (expected {expected_latent})",
                    latent.len()
                ));
            }
        }

        if is_cancelled() {
            return Ok(None);
        }

        let voc_out = self
            .vocoder
            .run(ort::inputs![
                "latent" => tensor!("vocoder latent", [1usize, channels, latent_len], latent)
            ])
            .map_err(|e| format!("vocoder inference failed: {e}"))?;
        let wav = extract!(voc_out, "vocoder").1;
        let trim = ((self.sample_rate as f32 * duration) as usize).min(wav.len());
        Ok(Some(if trim > 0 {
            wav[..trim].to_vec()
        } else {
            wav.to_vec()
        }))
    }
}

/// Normalizes and wraps text in Supertonic 3's `<lang>...</lang>` Unicode format.
pub fn supertonic_preprocess_text(raw: &str, lang: &str) -> String {
    let mut text: String = raw
        .nfkd()
        .filter(|&ch| {
            !matches!(
                ch as u32,
                0x1F600..=0x1F64F
                    | 0x1F300..=0x1F5FF
                    | 0x1F680..=0x1F6FF
                    | 0x1F700..=0x1F7FF
                    | 0x1F800..=0x1FAFF
                    | 0x2600..=0x26FF
                    | 0x2700..=0x27BF
                    | 0x1F1E6..=0x1F1FF
            )
        })
        .collect();
    for (old, new) in [
        ("\u{2013}", "-"),
        ("\u{2011}", "-"),
        ("\u{2014}", "-"),
        ("_", " "),
        ("\u{201C}", "\""),
        ("\u{201D}", "\""),
        ("\u{2018}", "'"),
        ("\u{2019}", "'"),
        ("\u{00B4}", "'"),
        ("`", "'"),
        ("[", " "),
        ("]", " "),
        ("|", " "),
        ("/", " "),
        ("#", " "),
        ("\u{2192}", " "),
        ("\u{2190}", " "),
        ("\u{2665}", ""),
        ("\u{2606}", ""),
        ("\u{2661}", ""),
        ("\u{00A9}", ""),
        ("\\", ""),
        ("@", " at "),
        ("e.g.,", "for example, "),
        ("i.e.,", "that is, "),
    ] {
        text = text.replace(old, new);
    }
    for spaced in [" ,", " .", " !", " ?", " ;", " :", " '"] {
        text = text.replace(spaced, &spaced[1..]);
    }
    for (dup, single) in [("\"\"", "\""), ("''", "'"), ("``", "`")] {
        while text.contains(dup) {
            text = text.replace(dup, single);
        }
    }
    let mut out = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() {
        return String::new();
    }
    if !out.chars().last().is_some_and(|c| {
        matches!(
            c,
            '.' | '!'
                | '?'
                | ';'
                | ':'
                | ','
                | '\''
                | '"'
                | '\u{201C}'
                | '\u{201D}'
                | '\u{2018}'
                | '\u{2019}'
                | ')'
                | ']'
                | '}'
                | '…'
                | '。'
                | '」'
                | '』'
                | '】'
                | '〉'
                | '》'
                | '›'
                | '»'
        )
    }) {
        out.push('.');
    }
    format!("<{lang}>{out}</{lang}>")
}

/// Splits text into natural sentence/clause chunks bounded by `max_len` characters.
pub fn supertonic_chunk_text(raw: &str, max_len: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut cur = Vec::new();
    let flush = |lines: &mut Vec<&str>, out: &mut Vec<String>| {
        if lines.is_empty() {
            return;
        }
        let joined = lines.join("\n");
        lines.clear();
        let p = joined.trim();
        if p.chars().count() <= max_len {
            out.push(p.into());
        } else {
            pack_sentences(p, max_len, out);
        }
    };
    for line in raw.trim().lines() {
        if line.trim().is_empty() {
            flush(&mut cur, &mut chunks);
        } else {
            cur.push(line);
        }
    }
    flush(&mut cur, &mut chunks);
    chunks
}

fn split_sentences(text: &str) -> Vec<String> {
    const ABBRS: [&str; 21] = [
        "Dr.", "Mr.", "Mrs.", "Ms.", "Prof.", "Sr.", "Jr.", "St.", "Ave.", "Rd.", "Blvd.", "Dept.",
        "Inc.", "Ltd.", "Co.", "Corp.", "etc.", "vs.", "i.e.", "e.g.", "Ph.D.",
    ];
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let (mut out, mut start, mut i) = (Vec::new(), 0usize, 0usize);
    while i < chars.len() {
        let (idx, ch) = chars[i];
        if matches!(ch, '.' | '!' | '?')
            && chars.get(i + 1).is_some_and(|(_, c)| c.is_whitespace())
            && !ABBRS
                .iter()
                .any(|a| text[start..idx + ch.len_utf8()].trim().ends_with(a))
        {
            let next = (i + 1..chars.len())
                .find(|&k| !chars[k].1.is_whitespace())
                .unwrap_or(chars.len());
            let split = chars.get(next).map_or(text.len(), |&(b, _)| b);
            out.push(text[start..split].trim().into());
            start = split;
            i = next;
            continue;
        }
        i += 1;
    }
    if start < text.len() && !text[start..].trim().is_empty() {
        out.push(text[start..].trim().into());
    }
    if out.is_empty() {
        vec![text.into()]
    } else {
        out
    }
}

fn pack_with<'a>(
    items: impl IntoIterator<Item = &'a str>,
    sep: &str,
    max_len: usize,
    out: &mut Vec<String>,
    mut overflow: impl FnMut(&str, &mut Vec<String>),
) {
    let mut cur = String::new();
    let flush = |buf: &mut String, dest: &mut Vec<String>| {
        let t = buf.trim();
        if !t.is_empty() {
            dest.push(t.into());
        }
        buf.clear();
    };
    for s in items.into_iter().map(str::trim).filter(|s| !s.is_empty()) {
        if s.chars().count() > max_len {
            flush(&mut cur, out);
            overflow(s, out);
            continue;
        }
        if !cur.is_empty() && cur.chars().count() + s.chars().count() + sep.len() > max_len {
            flush(&mut cur, out);
        }
        if !cur.is_empty() {
            cur.push_str(sep);
        }
        cur.push_str(s);
    }
    flush(&mut cur, out);
}

fn pack_sentences(paragraph: &str, max_len: usize, out: &mut Vec<String>) {
    let sents = split_sentences(paragraph);
    pack_with(
        sents.iter().map(String::as_str),
        " ",
        max_len,
        out,
        |s, o| {
            pack_with(s.split(','), ", ", max_len, o, |p, o2| {
                pack_with(p.split_whitespace(), " ", max_len, o2, |w, o3| {
                    o3.push(w.into())
                })
            });
        },
    );
}

/// Samples Gaussian latent noise via Box-Muller transform for Supertonic 3 flow matching.
pub fn supertonic_sample_noisy_latent<R: FnMut() -> f32>(
    duration: f32,
    sample_rate: usize,
    base_chunk_size: usize,
    chunk_compress: usize,
    latent_dim: usize,
    mut rng: R,
) -> (Vec<f32>, Vec<f32>, usize, usize) {
    let wav_len = (duration.max(0.0) * sample_rate as f32) as usize;
    let chunk_size = base_chunk_size * chunk_compress;
    let latent_len = if wav_len == 0 || chunk_size == 0 {
        0
    } else {
        wav_len.div_ceil(chunk_size)
    };
    let channels = latent_dim * chunk_compress;
    let noisy = (0..channels * latent_len)
        .map(|_| {
            let u1 = rng().max(1e-4);
            let u2 = rng();
            (-2.0_f32 * u1.ln()).sqrt() * (2.0_f32 * std::f32::consts::PI * u2).cos()
        })
        .collect();
    (noisy, vec![1.0_f32; latent_len], channels, latent_len)
}

/// Encodes mono floating-point audio samples into a standard RIFF/WAVE 16-bit PCM WAV buffer.
pub fn encode_pcm16_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    for chunk in [
        &b"RIFF"[..],
        &(36 + data_bytes).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(),
        &1u16.to_le_bytes(),
        &sample_rate.to_le_bytes(),
        &(sample_rate * 2).to_le_bytes(),
        &2u16.to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &data_bytes.to_le_bytes(),
    ] {
        out.extend_from_slice(chunk);
    }
    for &s in samples {
        let finite = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let clamped = (finite * 32767.0).round() as i16;
        out.extend_from_slice(&clamped.to_le_bytes());
    }
    out
}

async fn run_cancellable_in_process_synthesis(
    mgr: Arc<VoiceDomainManager>,
    expected_gen: u64,
    synth_cancel: Arc<AtomicBool>,
    root_dir: PathBuf,
    wav_path: PathBuf,
    spoken: String,
) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        let is_cancelled = || {
            synth_cancel.load(Ordering::SeqCst) || mgr.lock_playback().playback_gen != expected_gen
        };
        if is_cancelled() {
            return Ok(false);
        }
        {
            let mut pb = mgr.lock_playback();
            if pb.playback_gen != expected_gen {
                return Ok(false);
            }
            pb.temp_wav = Some(wav_path.clone());
        }

        let mut eng_guard = mgr.lock_engine();
        if is_cancelled() {
            return Ok(false);
        }
        if eng_guard.is_none() {
            let Some(loaded) = LoadedSupertonicEngine::load_cancellable(&root_dir, &is_cancelled)?
            else {
                return Ok(false);
            };
            {
                let mut pk = mgr.lock_pack();
                // Re-check `synth_cancel` INSIDE `lock_pack()` for a strict happens-before total
                // order with `voice_stop_playback` (which sets `synth_cancel` before reading `pk.loaded`).
                if synth_cancel.load(Ordering::SeqCst) {
                    drop(pk);
                    drop(loaded);
                    return Ok(false);
                }
                if !matches!(pk.state, VoicePackState::Ready { .. }) {
                    drop(pk);
                    drop(loaded);
                    return Err("Supertonic 3 pack was removed during synthesis.".to_owned());
                }
                pk.loaded = true;
                pk.last_used = Some(Instant::now());
                pk.state = VoicePackState::Ready { loaded: true };
            }
            *eng_guard = Some(loaded);
        }

        let params = SynthesisParams {
            lang: "en",
            total_steps: SUPERTONIC_DEFAULT_STEPS,
            speed: SUPERTONIC_READ_ALOUD_SPEED,
            silence_seconds: SUPERTONIC_SILENCE_SECONDS,
            deadline: Instant::now() + SYNTH_TIMEOUT,
        };
        let engine = eng_guard
            .as_mut()
            .ok_or_else(|| "Supertonic 3 engine unavailable.".to_owned())?;
        let Some((samples, sample_rate)) =
            engine.synthesize_cancellable(&spoken, &params, &is_cancelled)?
        else {
            return Ok(false);
        };
        drop(eng_guard);

        if is_cancelled() {
            return Ok(false);
        }
        let wav_bytes = encode_pcm16_wav(&samples, sample_rate);
        if wav_bytes.len() < 44
            || !wav_bytes.starts_with(b"RIFF")
            || wav_bytes.get(8..12) != Some(b"WAVE")
        {
            return Err("Supertonic 3 produced invalid WAV output.".to_owned());
        }
        fs::write(&wav_path, &wav_bytes)
            .map_err(|e| format!("Failed writing synthesized WAV audio: {e}"))?;
        let _ = set_owner_only_file_permissions(&wav_path);
        Ok(true)
    })
    .await
    .map_err(|e| format!("Supertonic synthesis task interrupted: {e}"))?
}

async fn run_cancellable_external_synthesis(
    mgr: Arc<VoiceDomainManager>,
    expected_gen: u64,
    runtime_bin: PathBuf,
    root_dir: PathBuf,
    wav_path: PathBuf,
    spoken: String,
) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        cloak_core::storage::reject_symlink_path(&runtime_bin)
            .map_err(|e| format!("Supertonic runtime rejected: {e}"))?;
        if !is_executable_file(&runtime_bin) {
            return Err("Supertonic runtime is missing or not a regular executable.".into());
        }
        cloak_core::verify_sidecar_before_spawn(&runtime_bin)
            .map_err(|e| format!("Supertonic runtime integrity check failed: {e}"))?;
        let mut cmd = Command::new(&runtime_bin);
        cmd.args([
            "--model-dir",
            &root_dir.to_string_lossy(),
            "--voice",
            SUPERTONIC_VOICE_NAME,
            "--out",
            &wav_path.to_string_lossy(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        configure_child_death_signal(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start Supertonic runtime: {e}"))?;
        let job = ProcessJobObject::attach_pid(child.id()).ok();
        let stderr_pipe = child.stderr.take();
        let stdin_pipe = child.stdin.take();

        {
            let mut pb = mgr.lock_playback();
            if pb.playback_gen != expected_gen {
                if let Some(j) = job {
                    j.terminate_all();
                }
                let _ = child.kill();
                let _ = child.wait();
                return Ok(false);
            }
            pb.child = Some(child);
            pb.child_job = job;
            pb.temp_wav = Some(wav_path.clone());
        }

        let stderr_thr = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = stderr_pipe {
                let _ = r.take(16 * 1024).read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).trim().to_owned()
        });
        if let Some(mut stdin) = stdin_pipe {
            let _ = stdin.write_all(spoken.as_bytes());
        }

        let deadline = Instant::now() + SYNTH_TIMEOUT;
        let status = loop {
            {
                let mut pb = mgr.lock_playback();
                if pb.playback_gen != expected_gen {
                    return Ok(false);
                }
                let Some(child) = pb.child.as_mut() else {
                    return Ok(false);
                };
                match child.try_wait() {
                    Ok(Some(st)) => {
                        pb.child = None;
                        pb.child_job = None;
                        break st;
                    }
                    Ok(None) if Instant::now() >= deadline => {
                        if let Some(j) = pb.child_job.take() {
                            j.terminate_all();
                        }
                        if let Some(mut c) = pb.child.take() {
                            let _ = c.kill();
                            let _ = c.wait();
                        }
                        return Err("Supertonic synthesis timed out.".to_owned());
                    }
                    Ok(None) => {}
                    Err(e) => {
                        pb.child = None;
                        pb.child_job = None;
                        return Err(format!("Supertonic runtime failed: {e}"));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        };

        let stderr = stderr_thr.join().unwrap_or_default();
        if !status.success() {
            let detail = if stderr.is_empty() {
                format!("exit status {status}")
            } else {
                stderr
            };
            return Err(format!("Supertonic synthesis failed: {detail}"));
        }
        let header = fs::read(&wav_path)
            .map_err(|e| format!("Supertonic did not produce WAV audio: {e}"))?;
        if header.len() < 44 || !header.starts_with(b"RIFF") || header.get(8..12) != Some(b"WAVE") {
            return Err("Supertonic runtime produced invalid WAV output.".to_owned());
        }
        Ok(true)
    })
    .await
    .map_err(|e| format!("Supertonic synthesis task interrupted: {e}"))?
}

async fn wait_playback_child(
    mgr: Arc<VoiceDomainManager>,
    expected_gen: u64,
) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        loop {
            {
                let mut pb = mgr.lock_playback();
                if pb.playback_gen != expected_gen {
                    return Ok(false);
                }
                let Some(child) = pb.child.as_mut() else {
                    return Ok(true);
                };
                match child.try_wait() {
                    Ok(Some(status)) => {
                        pb.child = None;
                        pb.child_job = None;
                        if let Some(wav) = pb.temp_wav.take() {
                            let _ = fs::remove_file(wav);
                        }
                        return if status.success() {
                            Ok(true)
                        } else {
                            Err(format!("Local audio playback stopped ({status})."))
                        };
                    }
                    Ok(None) => {}
                    Err(e) => {
                        pb.child = None;
                        pb.child_job = None;
                        if let Some(wav) = pb.temp_wav.take() {
                            let _ = fs::remove_file(wav);
                        }
                        return Err(format!("Audio playback failed: {e}"));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    })
    .await
    .map_err(|e| format!("Audio playback monitor interrupted: {e}"))?
}
