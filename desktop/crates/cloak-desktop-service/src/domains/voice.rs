//! 3-OS Local Voice service domain:
//! - Capability A: Speech Output (Supertonic 3 offline TTS, 7-file SHA-256 pins,
//!   `MemoryGovernor` admission, 60-second idle unload, policy-downgrade download teardown,
//!   and narrow per-OS audio playback adapter).
//! - Capability B: On-Device Dictation (honest per-OS availability, `initial_prefix` draft
//!   preservation, generation-token fencing, zero cloud speech).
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
    PathKeyedCache, SecretStore, configure_child_death_signal, make_owner_only_dir,
    open_regular_file_no_follow, reject_symlink_path, set_owner_only_file_permissions,
};
use cloak_core::{DEFAULT_AUXILIARY_IDLE_TIMEOUT, sha256_file_hex};
use cloak_door::{
    LoopbackUpstreamAdapter, StreamEvent, UpstreamAdapter, canonicalize_loopback_to_numeric,
    discover_loopback_servers, is_loopback_url,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::service::{DesktopService, wire_to_profile};

/// Hugging Face repository pinned for Supertonic 3 offline neural read-aloud.
pub const SUPERTONIC_REPO: &str = "Supertone/supertonic-3";
/// Exact immutable Git revision pinned for Supertonic 3.
pub const SUPERTONIC_REVISION: &str = "3cadd1ee6394adea1bd021217a0e650ede09a323";
/// Stable local model folder identifier under `<data_dir>/models/`.
pub const SUPERTONIC_MODEL_ID: &str = "supertonic-3";
/// Default Supertonic 3 speaker voice style.
pub const SUPERTONIC_VOICE_NAME: &str = "F1";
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

const NO_LOCAL_MODEL_MSG: &str =
    "Download or start a local model on 127.0.0.1 to summarize offline.";
const NOTES_UNREADABLE_MSG: &str =
    "Cloak could not read your voice notes. Restart Cloak, then try again.";
const NOTE_UNSAVED_MSG: &str = "Cloak could not save this voice note. Try again.";
const SUMMARY_UNSAVED_MSG: &str = "Cloak could not save the summary. Try again.";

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
    pub synthesis_runtime_staged: bool,
}

impl SpeechOutputCapability {
    pub fn for_os(os: &str, data_dir: &Path) -> Self {
        let engine_label = match os {
            "macos" => "Supertonic 3 (CoreML / ONNX · Apple Neural Engine · 60s idle unload)",
            "windows" => "Supertonic 3 ONNX (DirectML / CPU · offline · 60s idle unload)",
            _ => "Supertonic 3 ONNX (Vulkan / CPU · offline · 60s idle unload)",
        }
        .to_owned();
        Self {
            os: os.to_owned(),
            engine_label,
            audio_backend: detect_audio_playback_backend(os),
            synthesis_runtime_staged: locate_supertonic_runtime(data_dir).is_some(),
        }
    }
}

/// Capability B — Honest per-OS on-device dictation capability (never cloud speech).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationCapability {
    pub os: String,
    pub available: bool,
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
            "macos" => Self {
                os: os.to_owned(),
                available: true,
                engine_name: "FluidAudio / Apple Speech".to_owned(),
                detail: concat!(
                    "On-device macOS dictation via FluidAudio / Apple Speech helper ",
                    "(zero cloud audio upload)."
                )
                .to_owned(),
                unavailable_reason: None,
                helper_staged,
            },
            "windows" => Self {
                os: os.to_owned(),
                available: true,
                engine_name: "Windows Speech (local helper)".to_owned(),
                detail: concat!(
                    "On-device Windows Speech local helper (voice-transcribe.ps1 · ",
                    "zero cloud audio upload)."
                )
                .to_owned(),
                unavailable_reason: None,
                helper_staged,
            },
            _ => Self {
                os: os.to_owned(),
                available: false,
                engine_name: "Unavailable on Linux".to_owned(),
                detail: concat!(
                    "On-device offline speech-to-text is not yet available on Linux ",
                    "(no local offline STT worker is staged)."
                )
                .to_owned(),
                unavailable_reason: Some(
                    concat!(
                        "On-device dictation is not yet available on Linux. ",
                        "Cloak waits for a local offline STT worker and never uses cloud speech."
                    )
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

/// Read-only snapshot of all 3 Local Voice capabilities for GPUI rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDomainSnapshot {
    pub pack_state: VoicePackState,
    pub playback_state: PlaybackState,
    pub speech_output_capability: SpeechOutputCapability,
    pub dictation_capability: DictationCapability,
    pub dictation_state: DictationState,
    pub pack_total_bytes: u64,
    pub pack_file_count: usize,
    pub idle_unload_secs: u64,
    pub voice_notes_db_path: PathBuf,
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

/// Strips markdown, fenced code blocks, and `<think>` blocks for natural offline read-aloud
/// (parity with `VoiceText.swift::spoken(from:)` without extra regex dependencies).
pub fn spoken_text_from_markdown(markdown: &str) -> String {
    let trimmed = markdown.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let no_think = strip_delimited_blocks(trimmed, "<think>", "</think>", " ");
    let no_fences = strip_fenced_code_blocks(&no_think);
    let mut lines_out = Vec::new();
    for raw_line in no_fences.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if is_horizontal_rule(line) {
            continue;
        }
        line = strip_heading_or_quote_or_bullet(line);
        let inline = clean_inline_markdown(line);
        let collapsed = inline.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() && collapsed != "." {
            lines_out.push(collapsed);
        }
    }
    let joined = lines_out.join(". ");
    let normalized = joined.replace("..", ".").replace(". .", ".");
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
        let after_open = &rest[start + open.len()..];
        if let Some(end) = after_open.find(close) {
            out.push_str(replacement);
            rest = &after_open[end + close.len()..];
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
            if !in_fence {
                in_fence = true;
                out.push_str("\nCode block omitted.\n");
            } else {
                in_fence = false;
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
        break;
    }
    line
}

fn clean_inline_markdown(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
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
        if (chars[i] == 'h' || chars[i] == 'H')
            && let Some(next_i) = parse_http_url(&chars, i)
        {
            out.push_str("link");
            i = next_i;
            continue;
        }
        if matches!(chars[i], '`' | '*' | '~') {
            i += 1;
            continue;
        }
        if chars[i] == '_'
            && (chars.get(i + 1) == Some(&'_')
                || i == 0
                || chars
                    .get(i.saturating_sub(1))
                    .is_some_and(|c| !c.is_alphanumeric())
                || chars.get(i + 1).is_none_or(|c| !c.is_alphanumeric()))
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
    let mut j = start + 1;
    while j < chars.len() && chars[j] != ']' {
        j += 1;
    }
    if j >= chars.len() || chars.get(j + 1) != Some(&'(') {
        return None;
    }
    let mut k = j + 2;
    while k < chars.len() && chars[k] != ')' {
        k += 1;
    }
    if k >= chars.len() {
        return None;
    }
    let label: String = chars[start + 1..j].iter().collect();
    Some((label, k + 1))
}

fn parse_http_url(chars: &[char], start: usize) -> Option<usize> {
    let rem: String = chars[start..chars.len().min(start + 8)].iter().collect();
    let lower = rem.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return None;
    }
    let mut j = start;
    while j < chars.len() && !chars[j].is_whitespace() {
        j += 1;
    }
    Some(j)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VoiceDownloadStop {
    Pause,
    Cancel,
}

struct PackRuntime {
    state: VoicePackState,
    download_gen: u64,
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
    child: Option<Child>,
    task_abort: Option<tokio::task::AbortHandle>,
    temp_wav: Option<PathBuf>,
}

struct DictationRuntime {
    state: DictationState,
    dictation_gen: u64,
    prefix_text: String,
    finalized_text: String,
    last_emitted_draft: String,
    child: Option<Child>,
    task_abort: Option<tokio::task::AbortHandle>,
}

struct VoiceDomainManager {
    data_dir: PathBuf,
    supertonic_root: PathBuf,
    pack: Mutex<PackRuntime>,
    playback: Mutex<PlaybackRuntime>,
    dictation: Mutex<DictationRuntime>,
    download_gate: Arc<tokio::sync::Mutex<()>>,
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
                loaded: false,
                last_used: None,
                stop_tx: None,
                cancel_flag: None,
                abort_handle: None,
                idle_task_abort: None,
                pins,
            }),
            playback: Mutex::new(PlaybackRuntime {
                state: PlaybackState::Idle,
                playback_gen: 1,
                child: None,
                task_abort: None,
                temp_wav: None,
            }),
            dictation: Mutex::new(DictationRuntime {
                state: DictationState::Idle,
                dictation_gen: 1,
                prefix_text: String::new(),
                finalized_text: String::new(),
                last_emitted_draft: String::new(),
                child: None,
                task_abort: None,
            }),
            download_gate: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    fn lock_pack(&self) -> MutexGuard<'_, PackRuntime> {
        self.pack.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_playback(&self) -> MutexGuard<'_, PlaybackRuntime> {
        self.playback.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_dictation(&self) -> MutexGuard<'_, DictationRuntime> {
        self.dictation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn cancel_active_playback_locked(pb: &mut PlaybackRuntime) {
        pb.playback_gen = pb.playback_gen.saturating_add(1);
        if let Some(abort) = pb.task_abort.take() {
            abort.abort();
        }
        if let Some(mut child) = pb.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(wav) = pb.temp_wav.take() {
            let _ = fs::remove_file(wav);
        }
    }

    fn cancel_active_dictation_locked(dc: &mut DictationRuntime) {
        dc.dictation_gen = dc.dictation_gen.saturating_add(1);
        if let Some(abort) = dc.task_abort.take() {
            abort.abort();
        }
        if let Some(mut child) = dc.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn signal_download_stop(&self, stop: VoiceDownloadStop, hard_abort: bool) -> bool {
        let mut g = self.lock_pack();
        let mut signalled = false;
        if let Some(flag) = g.cancel_flag.as_ref() {
            flag.store(true, Ordering::SeqCst);
            signalled = true;
        }
        if let Some(tx) = g.stop_tx.take() {
            let _ = tx.send(stop);
            signalled = true;
        }
        if hard_abort {
            g.download_gen = g.download_gen.saturating_add(1);
            if let Some(abort) = g.abort_handle.take() {
                abort.abort();
                signalled = true;
            }
            g.cancel_flag = None;
        }
        signalled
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

fn delete_partial_files(root: &Path, pins: &[SupertonicFilePin]) {
    for p in pins {
        let part = part_path_for(&root.join(&p.rel_path));
        let ckpt = ckpt_path_for(&part);
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&ckpt);
    }
}

fn file_matches_size_no_symlink(root: &Path, pin: &SupertonicFilePin) -> bool {
    let path = root.join(&pin.rel_path);
    if reject_symlink_path(&path).is_err() {
        return false;
    }
    fs::symlink_metadata(&path)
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
    let mut downloaded = 0u64;
    let mut all_present = true;
    let mut has_any = false;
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
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn detect_audio_playback_backend(os: &str) -> Option<String> {
    match os {
        "macos" => {
            if Path::new("/usr/bin/afplay").is_file() || find_in_path("afplay").is_some() {
                Some("afplay (CoreAudio)".to_owned())
            } else {
                None
            }
        }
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

fn locate_supertonic_runtime(data_dir: &Path) -> Option<PathBuf> {
    if let Ok(env_bin) = std::env::var("CLOAK_SUPERTONIC_BIN") {
        let p = PathBuf::from(env_bin.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let bin_name = if cfg!(windows) {
        "cloak-supertonic.exe"
    } else {
        "cloak-supertonic"
    };
    let in_data = data_dir.join("bin").join(bin_name);
    if in_data.is_file() {
        return Some(in_data);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(bin_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    None
}

fn locate_dictation_helper(data_dir: Option<&Path>) -> Option<PathBuf> {
    if let Ok(env_bin) = std::env::var("CLOAK_DICTATION_BIN") {
        let p = PathBuf::from(env_bin.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let bin_name = if cfg!(windows) {
        "cloak-dictate.exe"
    } else {
        "cloak-dictate"
    };
    if let Some(dir) = data_dir {
        let in_data = dir.join("bin").join(bin_name);
        if in_data.is_file() {
            return Some(in_data);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(bin_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    None
}

fn spawn_os_audio_player(wav_path: &Path) -> Result<Child, String> {
    #[cfg(target_os = "macos")]
    {
        let bin = if Path::new("/usr/bin/afplay").is_file() {
            PathBuf::from("/usr/bin/afplay")
        } else {
            find_in_path("afplay").ok_or_else(|| {
                "macOS audio playback backend (`afplay`) was not found.".to_owned()
            })?
        };
        let mut cmd = Command::new(bin);
        cmd.arg(wav_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        configure_child_death_signal(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Could not start macOS audio playback (`afplay`): {e}"))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ps = find_in_path("powershell.exe").unwrap_or_else(|| {
            PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        });
        let script = concat!(
            "$ErrorActionPreference='Stop';",
            "$p=New-Object System.Media.SoundPlayer($args[0]);",
            "$p.PlaySync();$p.Dispose();"
        );
        let mut cmd = Command::new(ps);
        cmd.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
        ])
        .arg(wav_path)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        configure_child_death_signal(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Could not start Windows WAV playback: {e}"))
    }
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    {
        let bin = find_in_path("paplay")
            .or_else(|| find_in_path("aplay"))
            .ok_or_else(|| {
                concat!(
                    "No local Linux audio playback backend found. ",
                    "Install `paplay` (PulseAudio/PipeWire) or `aplay` (ALSA)."
                )
                .to_owned()
            })?;
        let mut cmd = Command::new(bin);
        cmd.arg(wav_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        configure_child_death_signal(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Could not start Linux audio playback: {e}"))
    }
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
    let db = Connection::open(&db_path).map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    db.busy_timeout(Duration::from_secs(5))
        .map_err(|_| NOTES_UNREADABLE_MSG.to_owned())?;
    Ok(Some(db))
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

    /// Returns the live, side-effect-free snapshot across all 3 Local Voice capabilities.
    pub fn voice_snapshot(&self) -> VoiceDomainSnapshot {
        let mgr = self.voice_manager();
        let os = self.platform_capabilities().os;
        let (pack_state, pack_total_bytes, pack_file_count) = {
            let mut g = mgr.lock_pack();
            if !matches!(g.state, VoicePackState::Downloading { .. }) {
                let disk = scan_disk_state_with_pins(&mgr.supertonic_root, &g.pins, g.loaded);
                if !matches!(g.state, VoicePackState::Failed { .. })
                    || matches!(disk, VoicePackState::Ready { .. })
                {
                    g.state = disk;
                }
            }
            (g.state.clone(), pins_total_bytes(&g.pins), g.pins.len())
        };
        let playback_state = mgr.lock_playback().state.clone();
        let dictation_state = mgr.lock_dictation().state.clone();
        VoiceDomainSnapshot {
            pack_state,
            playback_state,
            speech_output_capability: SpeechOutputCapability::for_os(os, &mgr.data_dir),
            dictation_capability: DictationCapability::for_os_with_data_dir(
                os,
                Some(&mgr.data_dir),
            ),
            dictation_state,
            pack_total_bytes,
            pack_file_count,
            idle_unload_secs: SUPERTONIC_IDLE_UNLOAD_TIMEOUT.as_secs(),
            voice_notes_db_path: mgr.data_dir.join(VOICE_NOTES_DB_FILE),
        }
    }

    /// Verifies all 7 pinned Supertonic 3 SHA-256 digests on disk without mutating state.
    pub fn voice_verify_installed_pins(&self) -> bool {
        let mgr = self.voice_manager();
        let pins = mgr.lock_pack().pins.clone();
        verify_supertonic_pins_in_dir(&mgr.supertonic_root, &pins)
    }

    /// Unconditionally cancels any active Supertonic download when posture disallows downloads.
    /// Already-installed offline TTS weights remain ready for 100% offline synthesis/playback.
    pub fn voice_enforce_policy_teardown(&self) -> bool {
        let (profile, offline) = self.current_download_policy();
        if check_provisioning_allowed(profile, offline, "Supertonic 3 offline voice download")
            .is_ok()
        {
            return false;
        }
        let mgr = self.voice_manager();
        let was_downloading = {
            let g = mgr.lock_pack();
            matches!(g.state, VoicePackState::Downloading { .. })
        };
        if !was_downloading {
            return false;
        }
        mgr.signal_download_stop(VoiceDownloadStop::Cancel, true);
        let pins = mgr.lock_pack().pins.clone();
        delete_partial_files(&mgr.supertonic_root, &pins);
        {
            let mut g = mgr.lock_pack();
            g.state = scan_disk_state_with_pins(&mgr.supertonic_root, &g.pins, g.loaded);
        }
        self.notify_workspace_updated(None);
        true
    }

    /// Starts or resumes a verified SHA-256 download of the 7-file Supertonic 3 voice pack.
    pub fn voice_start_supertonic_download(&self) -> Result<VoiceDomainSnapshot, String> {
        let pins: Vec<SupertonicFilePin> =
            SUPERTONIC_PINS.iter().map(|p| p.to_owned_pin()).collect();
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
        let svc_bg = self.clone();
        let mgr_bg = Arc::clone(&mgr);
        let cancel_bg = Arc::clone(&cancel_flag);
        let sub = self.subscribe(16);
        let wake_rx = sub.lock().expect("subscriber lock").wakeup_receiver();

        let handle = self.runtime_bridge().spawn(async move {
            let _keep_sub = sub;
            let _gate = mgr_bg.download_gate.lock().await;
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
                        if g.download_gen == next_gen {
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
                        svc_bg.notify_workspace_updated(None);
                    }
                },
            );

            let policy_watch = async {
                loop {
                    let (prof, off) = svc_bg.current_download_policy();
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
                g.stop_tx = None;
                g.cancel_flag = None;
                g.abort_handle = None;
                match outcome {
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
                        delete_partial_files(&mgr_bg.supertonic_root, &g.pins);
                        g.state =
                            scan_disk_state_with_pins(&mgr_bg.supertonic_root, &g.pins, g.loaded);
                    }
                    Ok(Ok(())) => {
                        if verify_supertonic_pins_in_dir(&mgr_bg.supertonic_root, &g.pins) {
                            g.state = VoicePackState::Ready { loaded: g.loaded };
                        } else {
                            g.state = VoicePackState::Failed {
                                reason: concat!(
                                    "Downloaded Supertonic 3 files did not match pinned ",
                                    "SHA-256 checksums."
                                )
                                .to_owned(),
                            };
                        }
                    }
                    Ok(Err(ModelError::Cancelled)) => {
                        g.state =
                            scan_disk_state_with_pins(&mgr_bg.supertonic_root, &g.pins, g.loaded);
                    }
                    Ok(Err(err)) => {
                        g.state = VoicePackState::Failed {
                            reason: err.to_string(),
                        };
                    }
                }
            }
            svc_bg.notify_workspace_updated(None);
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

    /// Pauses an active Supertonic 3 download, preserving partial files for resume.
    pub fn voice_pause_supertonic_download(&self) -> VoiceDomainSnapshot {
        let mgr = self.voice_manager();
        mgr.signal_download_stop(VoiceDownloadStop::Pause, false);
        {
            let mut g = mgr.lock_pack();
            if let VoicePackState::Downloading {
                downloaded_bytes,
                total_bytes,
                ..
            } = g.state
            {
                g.state = VoicePackState::Paused {
                    downloaded_bytes,
                    total_bytes,
                };
            }
        }
        self.notify_workspace_updated(None);
        self.voice_snapshot()
    }

    /// Cancels an active or paused Supertonic 3 download and deletes partial `.part` files.
    pub fn voice_cancel_supertonic_download(&self) -> VoiceDomainSnapshot {
        let mgr = self.voice_manager();
        let signalled = mgr.signal_download_stop(VoiceDownloadStop::Cancel, true);
        let pins = mgr.lock_pack().pins.clone();
        delete_partial_files(&mgr.supertonic_root, &pins);
        {
            let mut g = mgr.lock_pack();
            if !signalled || !matches!(g.state, VoicePackState::Ready { .. }) {
                g.state = scan_disk_state_with_pins(&mgr.supertonic_root, &g.pins, g.loaded);
            }
        }
        self.notify_workspace_updated(None);
        self.voice_snapshot()
    }

    /// Stops playback, unloads Supertonic from RAM/MemoryGovernor, and removes installed files.
    pub fn voice_remove_supertonic_pack(&self) -> VoiceDomainSnapshot {
        self.voice_stop_playback();
        let mgr = self.voice_manager();
        mgr.signal_download_stop(VoiceDownloadStop::Cancel, true);
        {
            let mut g = mgr.lock_pack();
            if let Some(idle_abort) = g.idle_task_abort.take() {
                idle_abort.abort();
            }
            g.loaded = false;
            g.last_used = None;
            let _ = fs::remove_dir_all(&mgr.supertonic_root);
            g.state = VoicePackState::NotInstalled;
        }
        self.evict_supertonic_governor_now();
        self.notify_workspace_updated(None);
        self.voice_snapshot()
    }

    fn evict_supertonic_governor_now(&self) {
        let g = self.inner.lock().expect("service lock");
        let now = Instant::now();
        let _ = g
            .governor
            .release_auxiliary(AuxiliaryRuntimeKind::SupertonicVoice, now);
        let future = now + SUPERTONIC_IDLE_UNLOAD_TIMEOUT + Duration::from_secs(1);
        let _ = g.governor.sweep_idle_all(future);
    }

    /// Releases Supertonic 3 buffers & `MemoryGovernor` reservation if idle for at least `max_idle`.
    pub fn voice_unload_if_idle(&self, max_idle: Duration) -> bool {
        self.voice_unload_if_idle_at(Instant::now(), max_idle)
    }

    /// Deterministic clock-injected idle unload helper (for exact 60-second verification).
    pub fn voice_unload_if_idle_at(&self, now: Instant, max_idle: Duration) -> bool {
        let mgr = self.voice_manager();
        let active_playback = matches!(
            mgr.lock_playback().state,
            PlaybackState::Synthesizing { .. } | PlaybackState::Playing { .. }
        );
        if active_playback {
            return false;
        }
        let unloaded = {
            let mut g = mgr.lock_pack();
            if !g.loaded {
                return false;
            }
            let Some(used) = g.last_used else {
                return false;
            };
            if now.saturating_duration_since(used) < max_idle {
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
            let svc_g = self.inner.lock().expect("service lock");
            let sweep_at = if max_idle < SUPERTONIC_IDLE_UNLOAD_TIMEOUT {
                now + SUPERTONIC_IDLE_UNLOAD_TIMEOUT + Duration::from_secs(1)
            } else {
                now
            };
            let _ = svc_g.governor.sweep_idle_all(sweep_at);
            drop(svc_g);
            self.notify_workspace_updated(None);
        }
        unloaded
    }

    fn schedule_supertonic_idle_unload(&self, expected_last_used: Instant) {
        let mgr = self.voice_manager();
        let svc_bg = self.clone();
        let mgr_bg = Arc::clone(&mgr);
        let handle = self.runtime_bridge().spawn(async move {
            tokio::time::sleep(SUPERTONIC_IDLE_UNLOAD_TIMEOUT).await;
            let still_same_use = mgr_bg.lock_pack().last_used == Some(expected_last_used);
            if still_same_use {
                let _ = svc_bg.voice_unload_if_idle(SUPERTONIC_IDLE_UNLOAD_TIMEOUT);
            }
        });
        let mut g = mgr.lock_pack();
        if let Some(prev) = g.idle_task_abort.replace(handle.abort_handle()) {
            prev.abort();
        }
    }

    /// Toggles offline Supertonic read-aloud for `(turn_id, text)`.
    /// Stops playback if `turn_id` is currently synthesizing or playing.
    pub fn voice_toggle_speak(&self, turn_id: &str, text: &str) -> Result<PlaybackState, String> {
        let mgr = self.voice_manager();
        let same_active = match &mgr.lock_playback().state {
            PlaybackState::Synthesizing { turn_id: cur }
            | PlaybackState::Playing { turn_id: cur } => cur == turn_id,
            _ => false,
        };
        if same_active {
            return Ok(self.voice_stop_playback());
        }
        self.voice_speak_text(turn_id, text)
    }

    /// Synthesizes and plays `text` completely offline using verified Supertonic 3 weights.
    ///
    /// Enforces:
    /// 1. Installed 7-file SHA-256 verification before loading.
    /// 2. `MemoryGovernor` auxiliary admission (`AuxiliaryRuntimeKind::SupertonicVoice`).
    /// 3. Honest error if no local synthesis runtime binary or OS audio backend is staged
    ///    (never silently pretending audio played).
    /// 4. 60-second idle unload after playback finishes.
    pub fn voice_speak_text(&self, turn_id: &str, text: &str) -> Result<PlaybackState, String> {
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
                g.state = VoicePackState::Failed {
                    reason: concat!(
                        "The downloaded Supertonic 3 files changed or failed SHA-256 ",
                        "verification. Download Supertonic 3 again in Local -> Voice."
                    )
                    .to_owned(),
                };
            }
            self.evict_supertonic_governor_now();
            let msg = concat!(
                "The downloaded Supertonic 3 files changed or failed SHA-256 verification. ",
                "Download Supertonic 3 again in Local -> Voice."
            );
            self.set_playback_error(msg);
            return Err(msg.to_owned());
        }

        // Enforce MemoryGovernor auxiliary admission before loading/synthesizing.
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

        let os = self.platform_capabilities().os;
        if detect_audio_playback_backend(os).is_none() {
            self.evict_supertonic_governor_now();
            let msg = concat!(
                "No local audio playback backend is available on this system ",
                "(macOS afplay, Windows SoundPlayer, or Linux paplay/aplay required)."
            );
            self.set_playback_error(msg);
            return Err(msg.to_owned());
        }

        let Some(runtime_bin) = locate_supertonic_runtime(&mgr.data_dir) else {
            self.evict_supertonic_governor_now();
            let msg = concat!(
                "Supertonic 3 weights passed SHA-256 verification, but the local ",
                "`cloak-supertonic` synthesis runtime binary is not staged yet."
            );
            self.set_playback_error(msg);
            return Err(msg.to_owned());
        };

        let turn_owned = turn_id.to_owned();
        let next_gen = {
            let mut pb = mgr.lock_playback();
            VoiceDomainManager::cancel_active_playback_locked(&mut pb);
            pb.state = PlaybackState::Synthesizing {
                turn_id: turn_owned.clone(),
            };
            pb.playback_gen
        };
        let was_already_loaded = {
            let mut pk = mgr.lock_pack();
            if let Some(abort) = pk.idle_task_abort.take() {
                abort.abort();
            }
            pk.loaded
        };
        self.notify_workspace_updated(None);

        let svc_bg = self.clone();
        let mgr_bg = Arc::clone(&mgr);
        let root_dir = mgr.supertonic_root.clone();
        let turn_bg = turn_owned.clone();
        let handle = self.runtime_bridge().spawn(async move {
            let tmp_dir = mgr_bg.data_dir.join("tmp");
            let _ = make_owner_only_dir(&tmp_dir);
            let wav_path = tmp_dir.join(format!("supertonic-{}.wav", Uuid::new_v4()));
            let wav_for_synth = wav_path.clone();
            let synth_res = tokio::task::spawn_blocking(move || {
                let mut cmd = Command::new(&runtime_bin);
                cmd.args([
                    "--model-dir",
                    &root_dir.to_string_lossy(),
                    "--voice",
                    SUPERTONIC_VOICE_NAME,
                    "--out",
                    &wav_for_synth.to_string_lossy(),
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
                if let Some(mut stdin) = child.stdin.take() {
                    use std::io::Write;
                    let _ = stdin.write_all(spoken.as_bytes());
                }
                let output = child
                    .wait_with_output()
                    .map_err(|e| format!("Supertonic runtime failed: {e}"))?;
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                    let detail = if stderr.is_empty() {
                        format!("exit status {}", output.status)
                    } else {
                        stderr
                    };
                    return Err(format!("Supertonic synthesis failed: {detail}"));
                }
                let header = fs::read(&wav_for_synth)
                    .map_err(|e| format!("Supertonic did not produce WAV audio: {e}"))?;
                if header.len() < 44
                    || !header.starts_with(b"RIFF")
                    || header.get(8..12) != Some(b"WAVE")
                {
                    return Err("Supertonic runtime produced invalid WAV output.".to_owned());
                }
                Ok(())
            })
            .await;

            match synth_res {
                Ok(Ok(())) => {
                    let loaded_now = Instant::now();
                    let mut pk = mgr_bg.lock_pack();
                    pk.loaded = true;
                    pk.last_used = Some(loaded_now);
                    pk.state = VoicePackState::Ready { loaded: true };
                }
                Ok(Err(err)) => {
                    let _ = fs::remove_file(&wav_path);
                    if !was_already_loaded {
                        svc_bg.evict_supertonic_governor_now();
                    }
                    svc_bg.finish_playback_with_error(next_gen, err);
                    return;
                }
                Err(err) => {
                    let _ = fs::remove_file(&wav_path);
                    if !was_already_loaded {
                        svc_bg.evict_supertonic_governor_now();
                    }
                    svc_bg.finish_playback_with_error(
                        next_gen,
                        format!("Supertonic synthesis task interrupted: {err}"),
                    );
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
                    Ok(child) => {
                        pb.child = Some(child);
                        pb.temp_wav = Some(wav_path.clone());
                        pb.state = PlaybackState::Playing {
                            turn_id: turn_bg.clone(),
                        };
                    }
                    Err(err) => {
                        let _ = fs::remove_file(&wav_path);
                        pb.state = PlaybackState::Error { reason: err };
                        drop(pb);
                        svc_bg.release_supertonic_after_playback();
                        svc_bg.notify_workspace_updated(None);
                        return;
                    }
                }
            }
            svc_bg.notify_workspace_updated(None);

            // Wait for audio playback process to complete without blocking Tokio worker threads.
            let mgr_wait = Arc::clone(&mgr_bg);
            let wait_res = tokio::task::spawn_blocking(move || {
                loop {
                    {
                        let mut pb = mgr_wait.lock_playback();
                        if pb.playback_gen != next_gen {
                            return Ok(false);
                        }
                        let Some(child) = pb.child.as_mut() else {
                            return Ok(true);
                        };
                        match child.try_wait() {
                            Ok(Some(status)) => {
                                pb.child = None;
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
            .await;

            let _ = fs::remove_file(&wav_path);
            match wait_res {
                Ok(Ok(true)) => {
                    let mut pb = mgr_bg.lock_playback();
                    if pb.playback_gen == next_gen {
                        pb.state = PlaybackState::Idle;
                        pb.task_abort = None;
                    }
                    drop(pb);
                    svc_bg.release_supertonic_after_playback();
                    svc_bg.notify_workspace_updated(None);
                }
                Ok(Ok(false)) => {}
                Ok(Err(err)) => {
                    svc_bg.finish_playback_with_error(next_gen, err);
                }
                Err(err) => {
                    svc_bg.finish_playback_with_error(
                        next_gen,
                        format!("Audio playback monitor interrupted: {err}"),
                    );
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
        let mut pb = mgr.lock_playback();
        pb.state = PlaybackState::Error {
            reason: reason.to_owned(),
        };
        drop(pb);
        self.notify_workspace_updated(None);
    }

    fn finish_playback_with_error(&self, expected_gen: u64, reason: String) {
        let mgr = self.voice_manager();
        {
            let mut pb = mgr.lock_playback();
            if pb.playback_gen != expected_gen {
                return;
            }
            pb.state = PlaybackState::Error { reason };
            pb.task_abort = None;
        }
        self.release_supertonic_after_playback();
        self.notify_workspace_updated(None);
    }

    fn release_supertonic_after_playback(&self) {
        let finished_at = Instant::now();
        {
            let svc_g = self.inner.lock().expect("service lock");
            let _ = svc_g
                .governor
                .release_auxiliary(AuxiliaryRuntimeKind::SupertonicVoice, finished_at);
        }
        {
            let mgr = self.voice_manager();
            let mut pk = mgr.lock_pack();
            if pk.loaded {
                pk.last_used = Some(finished_at);
            }
        }
        self.schedule_supertonic_idle_unload(finished_at);
    }

    /// Stops any active Supertonic synthesis or playback immediately and starts the 60s idle timer.
    pub fn voice_stop_playback(&self) -> PlaybackState {
        let mgr = self.voice_manager();
        let was_active = {
            let mut pb = mgr.lock_playback();
            let active = matches!(
                pb.state,
                PlaybackState::Synthesizing { .. } | PlaybackState::Playing { .. }
            );
            VoiceDomainManager::cancel_active_playback_locked(&mut pb);
            pb.state = PlaybackState::Idle;
            active
        };
        if was_active {
            self.release_supertonic_after_playback();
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

    /// Starts on-device dictation while capturing `current_draft` as `initial_prefix`.
    ///
    /// Returns an honest error on Linux or when no local dictation helper binary is staged,
    /// without clobbering `current_draft` or contacting any cloud service.
    pub fn voice_start_dictation(&self, current_draft: &str) -> Result<DictationState, String> {
        let mgr = self.voice_manager();
        let os = self.platform_capabilities().os;
        let cap = DictationCapability::for_os_with_data_dir(os, Some(&mgr.data_dir));
        if !cap.available {
            let reason = cap.unavailable_reason.unwrap_or_else(|| {
                "On-device dictation is unavailable on this operating system.".to_owned()
            });
            self.set_dictation_error(&reason);
            return Err(reason);
        }
        let Some(helper_bin) = locate_dictation_helper(Some(&mgr.data_dir)) else {
            let reason = match os {
                "macos" => concat!(
                    "On-device FluidAudio / Apple Speech helper (`cloak-dictate`) is not ",
                    "staged in this GPUI build yet. Your draft was preserved."
                )
                .to_owned(),
                "windows" => concat!(
                    "Live microphone dictation requires the staged `cloak-dictate` helper ",
                    "(use Import Local WAV in Local -> Voice for Windows Speech offline ",
                    "transcription). Your draft was preserved."
                )
                .to_owned(),
                _ => "On-device dictation is unavailable on this platform.".to_owned(),
            };
            self.set_dictation_error(&reason);
            return Err(reason);
        };

        let dict_gen = self.voice_begin_dictation_session(current_draft)?;
        let svc_bg = self.clone();
        let mgr_bg = Arc::clone(&mgr);
        let handle = self.runtime_bridge().spawn(async move {
            let spawn_res = tokio::task::spawn_blocking(move || {
                let mut cmd = Command::new(&helper_bin);
                cmd.arg("--stream")
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(CREATE_NO_WINDOW);
                }
                configure_child_death_signal(&mut cmd);
                cmd.spawn()
                    .map_err(|e| format!("Could not start on-device dictation helper: {e}"))
            })
            .await;

            let mut child = match spawn_res {
                Ok(Ok(c)) => c,
                Ok(Err(err)) => {
                    svc_bg.set_dictation_error_if_gen(dict_gen, err);
                    return;
                }
                Err(err) => {
                    svc_bg.set_dictation_error_if_gen(
                        dict_gen,
                        format!("On-device dictation startup interrupted: {err}"),
                    );
                    return;
                }
            };

            let stdout = child.stdout.take();
            {
                let mut dc = mgr_bg.lock_dictation();
                if dc.dictation_gen != dict_gen {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                dc.child = Some(child);
            }

            if let Some(out) = stdout {
                let svc_stream = svc_bg.clone();
                let mgr_stream = Arc::clone(&mgr_bg);
                let _ = tokio::task::spawn_blocking(move || {
                    let reader = BufReader::new(out);
                    for line in reader.lines().map_while(Result::ok) {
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
                        let live = mgr_stream.lock_dictation().last_emitted_draft.clone();
                        if svc_stream
                            .voice_apply_dictation_update(dict_gen, &live, text, is_final)
                            .is_none()
                        {
                            break;
                        }
                    }
                })
                .await;
            }

            let mut dc = mgr_bg.lock_dictation();
            if dc.dictation_gen == dict_gen {
                if let Some(mut c) = dc.child.take() {
                    let _ = c.wait();
                }
                dc.state = DictationState::Idle;
                dc.task_abort = None;
                drop(dc);
                svc_bg.notify_workspace_updated(None);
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
        let os = self.platform_capabilities().os;
        let cap = DictationCapability::for_os(os);
        if !cap.available {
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
            dc.prefix_text = current_draft.to_owned();
            dc.finalized_text.clear();
            dc.last_emitted_draft = current_draft.to_owned();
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

    /// Applies a partial or final on-device transcript chunk fenced by `generation`, preserving
    /// `initial_prefix` and any live user edits made in the Chat composer while listening.
    pub fn voice_apply_dictation_update(
        &self,
        generation: u64,
        live_draft_now: &str,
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
            if live_draft_now != dc.last_emitted_draft {
                dc.prefix_text = live_draft_now.to_owned();
                dc.finalized_text.clear();
            }
            let combined = compose_dictated_draft(&dc.finalized_text, chunk);
            if is_final {
                dc.finalized_text = combined.clone();
            }
            let merged = compose_dictated_draft(&dc.prefix_text, &combined);
            dc.last_emitted_draft = merged.clone();
            dc.state = DictationState::Listening {
                initial_prefix: dc.prefix_text.clone(),
                live_transcript: combined,
                composed_draft: merged.clone(),
                generation,
            };
            merged
        };
        self.notify_workspace_updated(None);
        Some(merged)
    }

    /// Stops dictation cleanly, keeping the composed draft (never losing text).
    pub fn voice_stop_dictation(&self) -> String {
        let mgr = self.voice_manager();
        let final_draft = {
            let mut dc = mgr.lock_dictation();
            let draft = match &dc.state {
                DictationState::Listening { composed_draft, .. } => composed_draft.clone(),
                _ => dc.last_emitted_draft.clone(),
            };
            VoiceDomainManager::cancel_active_dictation_locked(&mut dc);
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
            let prefix = match &dc.state {
                DictationState::Listening { initial_prefix, .. } => initial_prefix.clone(),
                _ => dc.prefix_text.clone(),
            };
            VoiceDomainManager::cancel_active_dictation_locked(&mut dc);
            dc.finalized_text.clear();
            dc.last_emitted_draft = prefix.clone();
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
        let os = self.platform_capabilities().os;
        if os == "linux" {
            return Err(concat!(
                "Offline WAV transcription is not yet available on Linux ",
                "(no local offline STT worker is staged; cloud speech is never used)."
            )
            .to_owned());
        }
        #[cfg(windows)]
        {
            use std::io::Write;
            use std::os::windows::process::CommandExt;
            let ps = find_in_path("powershell.exe").unwrap_or_else(|| {
                PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
            });
            let mut cmd = Command::new(ps);
            cmd.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                WINDOWS_TRANSCRIBE_PS1,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
            configure_child_death_signal(&mut cmd);
            let mut child = cmd
                .spawn()
                .map_err(|_| "Windows Speech could not start.".to_owned())?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(&data)
                    .map_err(|_| "Windows Speech did not accept this recording.".to_owned())?;
            }
            let out = child
                .wait_with_output()
                .map_err(|_| "Windows Speech stopped.".to_owned())?;
            if !out.status.success() {
                return Err(concat!(
                    "Offline recognition could not process this WAV. ",
                    "Install English speech recognition in Windows language settings."
                )
                .to_owned());
            }
            let text = String::from_utf8(out.stdout)
                .map_err(|_| "Windows Speech returned unreadable text.".to_owned())?;
            let cleaned = text.trim().trim_start_matches('\u{feff}').trim();
            if cleaned.is_empty() {
                return Err("Windows Speech found no words in this recording.".to_owned());
            }
            Ok(cleaned.to_owned())
        }
        #[cfg(not(windows))]
        {
            let mgr = self.voice_manager();
            let Some(helper_bin) = locate_dictation_helper(Some(&mgr.data_dir)) else {
                return Err(concat!(
                    "WAV file verified as valid PCM RIFF/WAVE, but no local FluidAudio / ",
                    "Apple Speech helper (`cloak-dictate`) is staged yet. ",
                    "Paste or type the transcript below to save an encrypted Voice Note."
                )
                .to_owned());
            };
            let mut cmd = Command::new(helper_bin);
            cmd.args(["--wav", &wav_path.to_string_lossy()])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            configure_child_death_signal(&mut cmd);
            let out = cmd
                .output()
                .map_err(|e| format!("Local speech helper failed to start: {e}"))?;
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                return Err(if err.is_empty() {
                    "Local speech helper could not transcribe this WAV.".to_owned()
                } else {
                    err
                });
            }
            let text = String::from_utf8(out.stdout)
                .map_err(|_| "Local speech helper returned unreadable UTF-8.".to_owned())?;
            let cleaned = text.trim();
            if cleaned.is_empty() {
                return Err("No speech was detected in this WAV recording.".to_owned());
            }
            Ok(cleaned.to_owned())
        }
    }

    // -------------------------------------------------------------------------
    // Capability C — Encrypted Voice Notes (`voice-inbox.sqlite3`)
    // -------------------------------------------------------------------------

    /// Lists all encrypted voice notes from `voice-inbox.sqlite3` (strictly side-effect free).
    pub fn voice_list_notes(&self) -> Result<Vec<VoiceNote>, String> {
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
        self.notify_workspace_updated(None);
        Ok(saved)
    }

    /// Reopens and decrypts a single voice note fresh from `voice-inbox.sqlite3`.
    pub fn voice_reopen_note(&self, id: Uuid) -> Result<VoiceNote, String> {
        let root = self.data_dir();
        let Some(db) = open_voice_notes_db_readonly(&root)? else {
            return Err("This voice note is unavailable.".to_owned());
        };
        read_saved_note(&db, &root, id)
    }

    /// Permanently deletes a voice note from `voice-inbox.sqlite3` (`PRAGMA secure_delete = ON`).
    pub fn voice_delete_note(&self, id: Uuid) -> Result<(), String> {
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
                    "Refused non-loopback summary endpoint '{explicit}'. Voice Note summaries only run on 127.0.0.1."
                ));
            }
            let m = model_override
                .or_else(|| managed_model.clone())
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
                // Field-scoped update: re-read latest live note inside TX and commit summary fields only.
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
        self.notify_workspace_updated(None);
        Ok(updated)
    }

    /// Spawns a local-loopback Voice Note summarization task on the shared `RuntimeBridge`
    /// and delivers the outcome over a bounded `smol::channel`.
    pub fn voice_spawn_summarize_note_loopback(
        &self,
        id: Uuid,
        explicit_loopback_url: Option<String>,
        model_override: Option<String>,
    ) -> smol::channel::Receiver<Result<VoiceNote, String>> {
        let (tx, rx) = smol::channel::bounded(1);
        let svc = self.clone();
        self.runtime_bridge().spawn(async move {
            let res = svc
                .voice_summarize_note_loopback_async(id, explicit_loopback_url, model_override)
                .await;
            let _ = tx.send(res).await;
        });
        rx
    }

    /// Spawns an off-UI-thread local WAV transcription job on the shared `RuntimeBridge`
    /// and delivers the transcript over a bounded `smol::channel`.
    pub fn voice_spawn_transcribe_local_wav(
        &self,
        wav_path: PathBuf,
    ) -> smol::channel::Receiver<Result<String, String>> {
        let (tx, rx) = smol::channel::bounded(1);
        let svc = self.clone();
        self.runtime_bridge().spawn(async move {
            let res =
                tokio::task::spawn_blocking(move || svc.voice_transcribe_local_wav(&wav_path))
                    .await
                    .unwrap_or_else(|_| Err("WAV transcription interrupted.".to_owned()));
            let _ = tx.send(res).await;
        });
        rx
    }
}
