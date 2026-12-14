//! Unified cross-platform `MemoryGovernor` enforcing strict single-active-model
//! mutual exclusion and deterministic idle eviction across Cloak's heavy and
//! auxiliary AI runtimes.
//!
//! # Invariants
//! 1. **Heavy-model mutual exclusion:** At most one heavy inference runtime
//!    (`Rewriter`, `LocalChat`, or standalone `LocalVision`) holds a lease at any
//!    instant across all host RAM tiers, eliminating the 16–24 GB overlap between
//!    the local prompt rewriter and local chat models.
//! 2. **Ephemeral vision & auxiliary leases:** `VisionProjector` (`mmproj`),
//!    `Supertonic` TTS, `NeuralPii`, `RagEmbedder`, and `PrivacyPoolsWorker` are
//!    leased on demand and deterministically evicted after short idle windows
//!    (default 60s; 30s for `PrivacyPoolsWorker`).
//! 3. **Memory-pressure fail-safe:** An OS warning/critical memory-pressure signal
//!    immediately revokes every idle heavy and auxiliary lease so the host never
//!    swaps under unified or shared memory contention.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::gguf::GgufMetadata;

/// Default idle eviction window for heavy LLM workers (`llama-worker`, `vmlx-worker`, `llama-server`).
pub const DEFAULT_HEAVY_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// Default idle eviction window for auxiliary on-device runtimes (`Supertonic`, `NeuralPii`, `RagEmbedder`).
pub const DEFAULT_AUXILIARY_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Default idle eviction window for the System One Decision Model auxiliary runner.
pub const DEFAULT_DECISION_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
/// Default idle eviction window for ephemeral sidecar prover child processes.
pub const DEFAULT_SIDECAR_PROVER_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Default delay before destroying a closed/hidden WebView window on Windows/Linux.
pub const DEFAULT_WEBVIEW_HIBERNATE_DELAY: Duration = Duration::from_secs(30);

/// Heavy inference runtimes that contend for multi-gigabyte unified RAM or VRAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HeavyModelKind {
    Rewriter,
    LocalChat,
}

/// Secondary on-device runtimes whose weights must not remain pinned indefinitely after use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuxiliaryRuntimeKind {
    VisionProjector,
    SupertonicVoice,
    NeuralPii,
    RagEmbedder,
    DecisionModel,
    SidecarProverWorker,
    NotebookPython,
    NotebookWasm,
}

impl AuxiliaryRuntimeKind {
    pub const fn default_idle_timeout(self) -> Duration {
        match self {
            Self::VisionProjector => Duration::from_secs(0),
            Self::SidecarProverWorker => DEFAULT_SIDECAR_PROVER_IDLE_TIMEOUT,
            Self::DecisionModel => DEFAULT_DECISION_IDLE_TIMEOUT,
            Self::NotebookPython => DEFAULT_HEAVY_IDLE_TIMEOUT,
            Self::SupertonicVoice | Self::NeuralPii | Self::RagEmbedder | Self::NotebookWasm => {
                DEFAULT_AUXILIARY_IDLE_TIMEOUT
            }
        }
    }
}

/// OS memory pressure severity forwarded from macOS `DispatchSourceMemoryPressure`,
/// Windows `CreateMemoryResourceNotification`, or Linux PSI/meminfo monitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MemoryPressureLevel {
    Normal,
    Warning,
    Critical,
}

/// 4-state cancellation lifecycle holding heavy memory leases until GPU compute drains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CancellationPhase {
    Requested,
    TransportClosed,
    EngineAcknowledged,
    ComputeQuiescent,
}

/// Computes authoritative physical usable GPU/RAM ceiling:
/// `min(metal_recommended_max_working_set, physical_ram - max(4 GiB, ceil(15% of physical_ram)))`.
pub fn physical_usable_budget_bytes(
    physical_ram_bytes: u64,
    metal_recommended_max_working_set: Option<u64>,
) -> u64 {
    let fifteen_pct = ((u128::from(physical_ram_bytes) * 15).div_ceil(100)) as u64;
    let reserve = (4u64 << 30).max(fifteen_pct);
    let ram_cap = physical_ram_bytes.saturating_sub(reserve);
    metal_recommended_max_working_set
        .filter(|&w| w > 0)
        .map_or(ram_cap, |w| w.min(ram_cap))
}

#[derive(Debug, Clone)]
struct HeavySlot {
    kind: HeavyModelKind,
    model_id: String,
    estimated_bytes: u64,
    in_flight: u32,
    cancel_phase: Option<CancellationPhase>,
    last_used: Instant,
}

#[derive(Debug, Clone)]
struct AuxiliarySlot {
    estimated_bytes: u64,
    in_flight: u32,
    last_used: Instant,
    idle_timeout: Duration,
}

/// Five-tier workload priority policy (lower numeric rank = higher urgency).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LeasePriority {
    /// Policy changes, cancellation, approval handling, durable state writes, tx reconciliation.
    Reserved = 0,
    /// Foreground chat and its required local prompt rewriter.
    ForegroundUser = 1,
    /// Active interactive coding-agent jobs.
    InteractiveAgent = 2,
    /// Explicitly started research, notebook, LoRA training, and proving jobs.
    ExplicitCompute = 3,
    /// Background earning (Darkbloom/Antseed/Malibu), speculative preloading, and P2P seeding.
    BackgroundWork = 4,
}

/// Whether an active lease can safely pause/checkpoint before yielding memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Preemptibility {
    Checkpointable,
    NonPreemptible,
}

/// Cross-workload lease kinds coordinated by the unified `MemoryGovernor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkLeaseKind {
    Darkbloom,
    Antseed,
    Malibu,
    P2pSeeding,
    SpeculativePreload,
    SealedVm,
    Notebook,
    Prover,
    LoraTraining,
}

impl WorkLeaseKind {
    pub const fn is_background_gpu_serving(self) -> bool {
        matches!(self, Self::Darkbloom | Self::Antseed | Self::Malibu)
    }
}

#[derive(Debug, Clone)]
struct WorkLeaseSlot {
    priority: LeasePriority,
    preemptibility: Preemptibility,
    estimated_bytes: u64,
    last_used: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveWorkLeaseInfo {
    pub kind: WorkLeaseKind,
    pub priority: LeasePriority,
    pub preemptibility: Preemptibility,
    pub estimated_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdmissionDenied {
    pub requested_bytes: u64,
    pub budget_bytes: u64,
    pub in_use_non_preemptible_bytes: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcquireAuxiliaryPlan {
    #[serde(default)] pub evict_models: Vec<(HeavyModelKind, String)>,
    #[serde(default)] pub evict_auxiliaries: Vec<AuxiliaryRuntimeKind>,
    #[serde(default)] pub preempt_work_leases: Vec<WorkLeaseKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcquireWorkLeasePlan {
    #[serde(default)] pub evict_models: Vec<(HeavyModelKind, String)>,
    #[serde(default)] pub evict_auxiliaries: Vec<AuxiliaryRuntimeKind>,
    #[serde(default)] pub preempt_work_leases: Vec<WorkLeaseKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedHeavySlotInfo {
    pub kind: HeavyModelKind,
    pub model_id: String,
    pub estimated_bytes: u64,
    pub in_flight: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel_phase: Option<CancellationPhase>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcquireHeavyPlan {
    pub evict_previous: Option<HeavyModelKind>,
    pub evict_previous_model_id: Option<String>,
    #[serde(default)] pub evict_models: Vec<(HeavyModelKind, String)>,
    pub evict_auxiliaries: Vec<AuxiliaryRuntimeKind>,
    #[serde(default)] pub preempt_work_leases: Vec<WorkLeaseKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub blocked_by_in_flight: Option<HeavyModelKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGovernorSnapshot {
    pub active_heavy: Option<HeavyModelKind>,
    pub active_heavy_model_id: Option<String>,
    pub active_heavy_bytes: u64,
    #[serde(default)] pub resident_heavy_slots: Vec<LoadedHeavySlotInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub memory_budget_bytes: Option<u64>,
    pub active_auxiliaries: Vec<AuxiliaryRuntimeKind>,
    pub active_auxiliary_bytes: u64,
    #[serde(default)] pub active_work_leases: Vec<ActiveWorkLeaseInfo>,
    #[serde(default)] pub active_work_lease_bytes: u64,
    pub total_estimated_bytes: u64,
    pub heavy_idle_timeout_secs: u64,
    pub pressure_evictions: u64,
}

#[derive(Debug, Default)]
struct GovernorState {
    heavy_slots: Vec<HeavySlot>,
    auxiliaries: BTreeMap<AuxiliaryRuntimeKind, AuxiliarySlot>,
    work_leases: BTreeMap<WorkLeaseKind, WorkLeaseSlot>,
    evicted_in_flight_heavy: BTreeMap<(HeavyModelKind, String), u32>,
    evicted_in_flight_aux: BTreeMap<AuxiliaryRuntimeKind, u32>,
    heavy_idle_timeout: Option<Duration>,
    memory_budget_bytes: Option<u64>,
    pressure_evictions: u64,
}

impl GovernorState {
    fn total_bytes(&self) -> u64 {
        let h: u64 = self.heavy_slots.iter().map(|s| s.estimated_bytes).sum();
        let a: u64 = self.auxiliaries.values().map(|s| s.estimated_bytes).sum();
        let w: u64 = self.work_leases.values().map(|s| s.estimated_bytes).sum();
        h.saturating_add(a).saturating_add(w)
    }

    fn non_preemptible_bytes_for(&self, requester_priority: LeasePriority) -> u64 {
        let h: u64 = self.heavy_slots.iter().filter(|s| s.in_flight > 0).map(|s| s.estimated_bytes).sum();
        let a: u64 = self.auxiliaries.values().filter(|s| s.in_flight > 0).map(|s| s.estimated_bytes).sum();
        let w: u64 = self.work_leases.values().filter(|s| {
            s.priority <= requester_priority || s.preemptibility == Preemptibility::NonPreemptible
        }).map(|s| s.estimated_bytes).sum();
        h.saturating_add(a).saturating_add(w)
    }

    /// Evicts idle heavy slots (excluding optional protected slot), idle auxiliaries (excluding optional kind),
    /// and checkpointable lower-priority work leases until `total_bytes() + needed_delta <= budget`.
    fn reclaim_to_fit(
        &mut self,
        budget: u64,
        needed_delta: u64,
        requester_priority: LeasePriority,
        protect_heavy: Option<(HeavyModelKind, &str)>,
        protect_aux: Option<AuxiliaryRuntimeKind>,
    ) -> (Vec<(HeavyModelKind, String)>, Vec<AuxiliaryRuntimeKind>, Vec<WorkLeaseKind>) {
        let (mut evict_models, mut evict_auxiliaries, mut preempt_work_leases) = (Vec::new(), Vec::new(), Vec::new());
        // 1. Preempt checkpointable strictly lower-priority work leases first (lowest urgency first).
        while self.total_bytes().saturating_add(needed_delta) > budget {
            let candidate = self.work_leases.iter()
                .filter(|(_, s)| s.priority > requester_priority && s.preemptibility == Preemptibility::Checkpointable)
                .max_by_key(|(_, s)| (s.priority, std::cmp::Reverse(s.last_used)))
                .map(|(k, _)| *k);
            let Some(k) = candidate else { break };
            self.work_leases.remove(&k);
            preempt_work_leases.push(k);
        }
        // 2. Evict oldest idle heavy slots (excluding protected slot).
        while self.total_bytes().saturating_add(needed_delta) > budget {
            let idx = self.heavy_slots.iter().enumerate()
                .filter(|(_, s)| s.in_flight == 0 && protect_heavy.is_none_or(|(pk, pid)| !(s.kind == pk && s.model_id == pid)))
                .min_by_key(|(_, s)| s.last_used)
                .map(|(i, _)| i);
            let Some(i) = idx else { break };
            let rem = self.heavy_slots.remove(i);
            evict_models.push((rem.kind, rem.model_id));
        }
        // 3. Evict idle auxiliaries (excluding protected kind).
        while self.total_bytes().saturating_add(needed_delta) > budget {
            let candidate = self.auxiliaries.iter()
                .filter(|(k, s)| s.in_flight == 0 && protect_aux != Some(**k))
                .min_by_key(|(_, s)| s.last_used)
                .map(|(k, _)| *k);
            let Some(k) = candidate else { break };
            self.auxiliaries.remove(&k);
            evict_auxiliaries.push(k);
        }
        (evict_models, evict_auxiliaries, preempt_work_leases)
    }
}

#[derive(Debug)]
pub struct MemoryGovernor { state: Mutex<GovernorState> }
impl Default for MemoryGovernor { fn default() -> Self { Self::new(Some(DEFAULT_HEAVY_IDLE_TIMEOUT)) } }

impl MemoryGovernor {
    pub fn new(heavy_idle_timeout: Option<Duration>) -> Self {
        Self { state: Mutex::new(GovernorState { heavy_idle_timeout, ..Default::default() }) }
    }

    pub fn set_memory_budget(&self, usable_ram: u64, sealed_vm_bytes: u64, darkbloom_reserve: u64, margin_bytes: u64) {
        if let Ok(mut g) = self.state.lock() {
            g.memory_budget_bytes = (usable_ram > 0).then(|| usable_ram.saturating_sub(sealed_vm_bytes).saturating_sub(darkbloom_reserve).saturating_sub(margin_bytes));
        }
    }

    pub fn set_heavy_idle_timeout(&self, timeout: Option<Duration>) {
        if let Ok(mut g) = self.state.lock() { g.heavy_idle_timeout = timeout; }
    }

    pub fn acquire_heavy(&self, kind: HeavyModelKind, model_id: impl Into<String>, estimated_bytes: u64, now: Instant) -> AcquireHeavyPlan {
        let model_id = model_id.into();
        let mut g = self.state.lock().expect("memory governor lock");
        // Reacquiring / resizing an already-resident model MUST still pass the universal budget admission rule!
        if let Some(existing_idx) = g.heavy_slots.iter().position(|s| s.kind == kind && s.model_id == model_id) {
            let old_bytes = g.heavy_slots[existing_idx].estimated_bytes;
            let delta = estimated_bytes.saturating_sub(old_bytes);
            if delta > 0
                && let Some(budget) = g.memory_budget_bytes
            {
                let base_non_preempt = g.non_preemptible_bytes_for(LeasePriority::ForegroundUser);
                let extra_if_idle = if g.heavy_slots[existing_idx].in_flight == 0 { old_bytes } else { 0 };
                if base_non_preempt.saturating_add(extra_if_idle).saturating_add(delta) > budget {
                    return AcquireHeavyPlan {
                        evict_previous: None, evict_previous_model_id: None,
                        evict_models: Vec::new(), evict_auxiliaries: Vec::new(), preempt_work_leases: Vec::new(),
                        blocked_by_in_flight: Some(g.heavy_slots.iter().find(|s| s.in_flight > 0).map_or(kind, |s| s.kind)),
                    };
                }
                let (evict_models, evict_auxiliaries, preempt_work_leases) =
                    g.reclaim_to_fit(budget, delta, LeasePriority::ForegroundUser, Some((kind, &model_id)), None);
                if g.total_bytes().saturating_add(delta) > budget {
                    return AcquireHeavyPlan {
                        evict_previous: None, evict_previous_model_id: None,
                        evict_models, evict_auxiliaries, preempt_work_leases,
                        blocked_by_in_flight: Some(kind),
                    };
                }
                if let Some(s) = g.heavy_slots.iter_mut().find(|s| s.kind == kind && s.model_id == model_id) {
                    s.in_flight = s.in_flight.saturating_add(1);
                    s.last_used = now;
                    s.estimated_bytes = estimated_bytes;
                }
                let (evict_previous, evict_previous_model_id) = evict_models.first().map_or((None, None), |(k, id)| (Some(*k), Some(id.clone())));
                return AcquireHeavyPlan { evict_previous, evict_previous_model_id, evict_models, evict_auxiliaries, preempt_work_leases, blocked_by_in_flight: None };
            }
            let s = &mut g.heavy_slots[existing_idx];
            s.in_flight = s.in_flight.saturating_add(1);
            s.last_used = now;
            s.estimated_bytes = estimated_bytes;
            return AcquireHeavyPlan { evict_previous: None, evict_previous_model_id: None, evict_models: Vec::new(), evict_auxiliaries: Vec::new(), preempt_work_leases: Vec::new(), blocked_by_in_flight: None };
        }
        let (mut evict_models, mut evict_auxiliaries, mut preempt_work_leases, mut blocked_by_in_flight) = (Vec::new(), Vec::new(), Vec::new(), None);
        if let Some(budget) = g.memory_budget_bytes {
            let non_preempt = g.non_preemptible_bytes_for(LeasePriority::ForegroundUser);
            if non_preempt.saturating_add(estimated_bytes) > budget {
                blocked_by_in_flight = Some(
                    g.heavy_slots.iter().find(|s| s.in_flight > 0).map_or(kind, |s| s.kind),
                );
            } else {
                let (em, ea, pw) = g.reclaim_to_fit(budget, estimated_bytes, LeasePriority::ForegroundUser, None, None);
                evict_models = em;
                evict_auxiliaries = ea;
                preempt_work_leases = pw;
                if g.total_bytes().saturating_add(estimated_bytes) > budget {
                    blocked_by_in_flight = Some(
                        g.heavy_slots.iter().find(|s| s.in_flight > 0).map_or(kind, |s| s.kind),
                    );
                } else {
                    g.heavy_slots.push(HeavySlot { kind, model_id, estimated_bytes, in_flight: 1, cancel_phase: None, last_used: now });
                }
            }
        } else if let Some(busy) = g.heavy_slots.iter().find(|s| s.in_flight > 0) {
            blocked_by_in_flight = Some(busy.kind);
        } else {
            evict_models.extend(g.heavy_slots.drain(..).map(|p| (p.kind, p.model_id)));
            g.heavy_slots.push(HeavySlot { kind, model_id, estimated_bytes, in_flight: 1, cancel_phase: None, last_used: now });
            if !evict_models.is_empty() {
                g.auxiliaries.retain(|k, s| if s.in_flight == 0 { evict_auxiliaries.push(*k); false } else { true });
            }
        }
        let (evict_previous, evict_previous_model_id) = evict_models.first().map_or((None, None), |(k, id)| (Some(*k), Some(id.clone())));
        AcquireHeavyPlan { evict_previous, evict_previous_model_id, evict_models, evict_auxiliaries, preempt_work_leases, blocked_by_in_flight }
    }

    /// Begins a 4-state cancellation for an in-flight heavy lease, holding `in_flight`
    /// and its byte reservation until [`Self::advance_cancel_phase`] reaches `ComputeQuiescent`.
    pub fn begin_cancel(&self, kind: HeavyModelKind, model_id: &str, now: Instant) -> bool {
        let mut g = self.state.lock().expect("memory governor lock");
        let Some(slot) = g.heavy_slots.iter_mut().find(|s| s.kind == kind && s.model_id == model_id && s.in_flight > 0) else {
            return false;
        };
        if slot.cancel_phase.is_none() {
            slot.cancel_phase = Some(CancellationPhase::Requested);
        }
        slot.last_used = now;
        true
    }

    /// Monotonically advances an active cancellation phase (`Requested -> TransportClosed ->
    /// EngineAcknowledged -> ComputeQuiescent`). The heavy lease is only released once
    /// `ComputeQuiescent` is reached.
    pub fn advance_cancel_phase(
        &self,
        kind: HeavyModelKind,
        model_id: &str,
        phase: CancellationPhase,
        now: Instant,
    ) -> bool {
        let mut g = self.state.lock().expect("memory governor lock");
        let key = (kind, model_id.to_string());
        if phase == CancellationPhase::ComputeQuiescent
            && let Some(cnt) = g.evicted_in_flight_heavy.get_mut(&key)
            && *cnt > 0
        {
            *cnt = cnt.saturating_sub(1);
            if *cnt == 0 {
                g.evicted_in_flight_heavy.remove(&key);
            }
            return true;
        }
        let Some(slot) = g.heavy_slots.iter_mut().find(|s| s.kind == kind && s.model_id == model_id && s.in_flight > 0) else {
            return false;
        };
        if let Some(current) = slot.cancel_phase
            && phase < current
        {
            return false;
        }
        slot.last_used = now;
        if phase == CancellationPhase::ComputeQuiescent {
            slot.cancel_phase = None;
            slot.in_flight = slot.in_flight.saturating_sub(1);
        } else {
            slot.cancel_phase = Some(phase);
        }
        true
    }

    pub fn release_heavy(&self, kind: HeavyModelKind, now: Instant) {
        let mut g = self.state.lock().expect("memory governor lock");
        if let Some(evicted_key) = g.evicted_in_flight_heavy.iter().find(|((k, _), c)| *k == kind && **c > 0).map(|(k, _)| k.clone()) {
            if let Some(cnt) = g.evicted_in_flight_heavy.get_mut(&evicted_key) {
                *cnt = cnt.saturating_sub(1);
                if *cnt == 0 { g.evicted_in_flight_heavy.remove(&evicted_key); }
            }
            return;
        }
        if let Some(s) = g.heavy_slots.iter_mut().filter(|s| s.kind == kind && s.in_flight > 0 && s.cancel_phase.is_none()).max_by_key(|s| s.last_used) {
            s.in_flight = s.in_flight.saturating_sub(1);
            s.last_used = now;
        }
    }

    pub fn release_heavy_model(&self, kind: HeavyModelKind, model_id: &str, now: Instant) {
        let mut g = self.state.lock().expect("memory governor lock");
        let key = (kind, model_id.to_string());
        if let Some(cnt) = g.evicted_in_flight_heavy.get_mut(&key)
            && *cnt > 0
        {
            *cnt = cnt.saturating_sub(1);
            if *cnt == 0 { g.evicted_in_flight_heavy.remove(&key); }
            return;
        }
        if let Some(s) = g.heavy_slots.iter_mut().find(|s| s.kind == kind && s.model_id == model_id && s.cancel_phase.is_none()) {
            s.in_flight = s.in_flight.saturating_sub(1);
            s.last_used = now;
        }
    }

    pub fn clear_heavy(&self, kind: Option<HeavyModelKind>) {
        let mut g = self.state.lock().expect("memory governor lock");
        match kind {
            Some(t) => {
                g.heavy_slots.retain(|s| s.kind != t);
                g.evicted_in_flight_heavy.retain(|(k, _), _| *k != t);
            }
            None => {
                g.heavy_slots.clear();
                g.evicted_in_flight_heavy.clear();
            }
        }
    }

    /// Budget-enforced auxiliary admission (evicts idle lower-priority slots or rejects cleanly).
    pub fn try_acquire_auxiliary(
        &self,
        kind: AuxiliaryRuntimeKind,
        estimated_bytes: u64,
        priority: LeasePriority,
        now: Instant,
    ) -> Result<AcquireAuxiliaryPlan, AdmissionDenied> {
        let mut g = self.state.lock().expect("memory governor lock");
        let existing_bytes = g.auxiliaries.get(&kind).map_or(0, |s| s.estimated_bytes);
        let delta = estimated_bytes.saturating_sub(existing_bytes);
        let (mut evict_models, mut evict_auxiliaries, mut preempt_work_leases) = (Vec::new(), Vec::new(), Vec::new());
        if delta > 0
            && let Some(budget) = g.memory_budget_bytes
        {
            let non_preempt = g.non_preemptible_bytes_for(priority);
            let extra_if_idle = g.auxiliaries.get(&kind).filter(|s| s.in_flight == 0).map_or(0, |s| s.estimated_bytes);
            if non_preempt.saturating_add(extra_if_idle).saturating_add(delta) > budget {
                return Err(AdmissionDenied {
                    requested_bytes: estimated_bytes,
                    budget_bytes: budget,
                    in_use_non_preemptible_bytes: non_preempt,
                    reason: format!("auxiliary {kind:?} exceeds configured memory budget"),
                });
            }
            let (em, ea, pw) = g.reclaim_to_fit(budget, delta, priority, None, Some(kind));
            evict_models = em;
            evict_auxiliaries = ea;
            preempt_work_leases = pw;
            if g.total_bytes().saturating_add(delta) > budget {
                return Err(AdmissionDenied {
                    requested_bytes: estimated_bytes,
                    budget_bytes: budget,
                    in_use_non_preemptible_bytes: g.total_bytes(),
                    reason: format!("insufficient reclaimable memory for auxiliary {kind:?}"),
                });
            }
        }
        let e = g.auxiliaries.entry(kind).or_insert(AuxiliarySlot {
            estimated_bytes,
            in_flight: 0,
            last_used: now,
            idle_timeout: kind.default_idle_timeout(),
        });
        e.estimated_bytes = estimated_bytes;
        e.in_flight = e.in_flight.saturating_add(1);
        e.last_used = now;
        Ok(AcquireAuxiliaryPlan { evict_models, evict_auxiliaries, preempt_work_leases })
    }

    /// Legacy auxiliary entry point now routed through the universal budget admission gate
    /// (never records an over-budget reservation).
    pub fn acquire_auxiliary(&self, kind: AuxiliaryRuntimeKind, estimated_bytes: u64, now: Instant) {
        let _ = self.try_acquire_auxiliary(kind, estimated_bytes, LeasePriority::ExplicitCompute, now);
    }

    /// Universal resource authority admission for Work hosts (Darkbloom/Antseed/Malibu),
    /// provers, notebooks, VMs, and background seeding. Enforces default max 1 active
    /// background GPU-serving lease and checkpoint-aware preemption.
    pub fn try_acquire_work_lease(
        &self,
        kind: WorkLeaseKind,
        priority: LeasePriority,
        preemptibility: Preemptibility,
        estimated_bytes: u64,
        now: Instant,
    ) -> Result<AcquireWorkLeasePlan, AdmissionDenied> {
        let mut g = self.state.lock().expect("memory governor lock");
        if kind.is_background_gpu_serving() && priority == LeasePriority::BackgroundWork {
            let conflicting = g.work_leases.keys().any(|k| *k != kind && k.is_background_gpu_serving());
            if conflicting {
                return Err(AdmissionDenied {
                    requested_bytes: estimated_bytes,
                    budget_bytes: g.memory_budget_bytes.unwrap_or(0),
                    in_use_non_preemptible_bytes: g.total_bytes(),
                    reason: "conservative default permits at most 1 active background GPU-serving lease".into(),
                });
            }
        }
        let existing_bytes = g.work_leases.get(&kind).map_or(0, |s| s.estimated_bytes);
        let delta = estimated_bytes.saturating_sub(existing_bytes);
        let (mut evict_models, mut evict_auxiliaries, mut preempt_work_leases) = (Vec::new(), Vec::new(), Vec::new());
        if delta > 0
            && let Some(budget) = g.memory_budget_bytes
        {
            let non_preempt = g.non_preemptible_bytes_for(priority);
            if non_preempt.saturating_add(delta) > budget {
                return Err(AdmissionDenied {
                    requested_bytes: estimated_bytes,
                    budget_bytes: budget,
                    in_use_non_preemptible_bytes: non_preempt,
                    reason: format!("work lease {kind:?} exceeds configured memory budget"),
                });
            }
            let (em, ea, pw) = g.reclaim_to_fit(budget, delta, priority, None, None);
            evict_models = em;
            evict_auxiliaries = ea;
            preempt_work_leases = pw;
            if g.total_bytes().saturating_add(delta) > budget {
                return Err(AdmissionDenied {
                    requested_bytes: estimated_bytes,
                    budget_bytes: budget,
                    in_use_non_preemptible_bytes: g.total_bytes(),
                    reason: format!("insufficient reclaimable memory for work lease {kind:?}"),
                });
            }
        }
        g.work_leases.insert(kind, WorkLeaseSlot { priority, preemptibility, estimated_bytes, last_used: now });
        Ok(AcquireWorkLeasePlan { evict_models, evict_auxiliaries, preempt_work_leases })
    }

    pub fn release_work_lease(&self, kind: WorkLeaseKind) -> bool {
        let mut g = self.state.lock().expect("memory governor lock");
        g.work_leases.remove(&kind).is_some()
    }

    pub fn release_auxiliary(&self, kind: AuxiliaryRuntimeKind, now: Instant) -> bool {
        let mut g = self.state.lock().expect("memory governor lock");
        if let Some(cnt) = g.evicted_in_flight_aux.get_mut(&kind)
            && *cnt > 0
        {
            *cnt = cnt.saturating_sub(1);
            if *cnt == 0 { g.evicted_in_flight_aux.remove(&kind); }
            return false;
        }
        let remove = g.auxiliaries.get_mut(&kind).is_some_and(|s| {
            s.in_flight = s.in_flight.saturating_sub(1);
            s.last_used = now;
            s.in_flight == 0 && s.idle_timeout.is_zero()
        });
        if remove { g.auxiliaries.remove(&kind); }
        remove
    }

    pub fn sweep_idle(&self, now: Instant) -> (Option<HeavyModelKind>, Vec<AuxiliaryRuntimeKind>) {
        let (heavy, aux) = self.sweep_idle_all(now);
        (heavy.first().map(|(k, _)| *k), aux)
    }

    pub fn sweep_idle_all(&self, now: Instant) -> (Vec<(HeavyModelKind, String)>, Vec<AuxiliaryRuntimeKind>) {
        let mut g = self.state.lock().expect("memory governor lock");
        let (mut evicted_heavy, mut evicted_aux) = (Vec::new(), Vec::new());
        if let Some(timeout) = g.heavy_idle_timeout {
            g.heavy_slots.retain(|s| if s.in_flight == 0 && now.saturating_duration_since(s.last_used) >= timeout {
                evicted_heavy.push((s.kind, s.model_id.clone())); false
            } else { true });
        }
        g.auxiliaries.retain(|k, s| if s.in_flight == 0 && now.saturating_duration_since(s.last_used) >= s.idle_timeout {
            evicted_aux.push(*k); false
        } else { true });
        (evicted_heavy, evicted_aux)
    }

    pub fn handle_memory_pressure(&self, level: MemoryPressureLevel) -> (Option<HeavyModelKind>, Vec<AuxiliaryRuntimeKind>) {
        let (heavy, aux) = self.handle_memory_pressure_all(level);
        (heavy.into_iter().next(), aux)
    }

    pub fn handle_memory_pressure_all(&self, level: MemoryPressureLevel) -> (Vec<HeavyModelKind>, Vec<AuxiliaryRuntimeKind>) {
        if level == MemoryPressureLevel::Normal { return (Vec::new(), Vec::new()); }
        let mut g = self.state.lock().expect("memory governor lock");
        let (mut evicted_heavy, mut evicted_aux) = (Vec::new(), Vec::new());
        let mut newly_evicted_heavy: Vec<((HeavyModelKind, String), u32)> = Vec::new();
        let mut newly_evicted_aux: Vec<(AuxiliaryRuntimeKind, u32)> = Vec::new();
        g.heavy_slots.retain(|s| if level == MemoryPressureLevel::Critical || s.in_flight == 0 {
            if s.in_flight > 0 { newly_evicted_heavy.push(((s.kind, s.model_id.clone()), s.in_flight)); }
            evicted_heavy.push(s.kind); false
        } else { true });
        g.auxiliaries.retain(|k, s| if level == MemoryPressureLevel::Critical || s.in_flight == 0 {
            if s.in_flight > 0 { newly_evicted_aux.push((*k, s.in_flight)); }
            evicted_aux.push(*k); false
        } else { true });
        for (key, cnt) in newly_evicted_heavy {
            *g.evicted_in_flight_heavy.entry(key).or_insert(0) += cnt;
        }
        for (key, cnt) in newly_evicted_aux {
            *g.evicted_in_flight_aux.entry(key).or_insert(0) += cnt;
        }
        g.work_leases.retain(|_, s| {
            !(s.priority == LeasePriority::BackgroundWork && s.preemptibility == Preemptibility::Checkpointable)
        });
        if !evicted_heavy.is_empty() || !evicted_aux.is_empty() { g.pressure_evictions = g.pressure_evictions.saturating_add(1); }
        (evicted_heavy, evicted_aux)
    }

    pub fn snapshot(&self) -> MemoryGovernorSnapshot {
        let g = self.state.lock().expect("memory governor lock");
        let primary = g.heavy_slots.iter().max_by_key(|s| s.last_used);
        let active_heavy_bytes: u64 = g.heavy_slots.iter().map(|s| s.estimated_bytes).sum();
        let active_auxiliary_bytes: u64 = g.auxiliaries.values().map(|s| s.estimated_bytes).sum();
        let active_work_lease_bytes: u64 = g.work_leases.values().map(|s| s.estimated_bytes).sum();
        MemoryGovernorSnapshot {
            active_heavy: primary.map(|s| s.kind),
            active_heavy_model_id: primary.map(|s| s.model_id.clone()),
            active_heavy_bytes,
            resident_heavy_slots: g.heavy_slots.iter().map(|s| LoadedHeavySlotInfo {
                kind: s.kind,
                model_id: s.model_id.clone(),
                estimated_bytes: s.estimated_bytes,
                in_flight: s.in_flight,
                cancel_phase: s.cancel_phase,
            }).collect(),
            memory_budget_bytes: g.memory_budget_bytes,
            active_auxiliaries: g.auxiliaries.keys().copied().collect(),
            active_auxiliary_bytes,
            active_work_leases: g.work_leases.iter().map(|(k, s)| ActiveWorkLeaseInfo {
                kind: *k,
                priority: s.priority,
                preemptibility: s.preemptibility,
                estimated_bytes: s.estimated_bytes,
            }).collect(),
            active_work_lease_bytes,
            total_estimated_bytes: active_heavy_bytes.saturating_add(active_auxiliary_bytes).saturating_add(active_work_lease_bytes),
            heavy_idle_timeout_secs: g.heavy_idle_timeout.map_or(0, |d| d.as_secs()),
            pressure_evictions: g.pressure_evictions,
        }
    }
}

pub fn autofit_context_tokens(meta: &GgufMetadata, free_bytes: u64, kv_type: &str, parallel_slots: u32) -> u32 {
    let cap = meta.context_length.unwrap_or(32_768).max(512);
    let usable = free_bytes.saturating_mul(85) / 100;
    let denom = meta.estimated_kv_bytes_per_token(kv_type).saturating_mul(u64::from(parallel_slots.max(1))).max(1);
    (((usable / denom).min(u64::from(cap)) as u32) / 512 * 512).clamp(512, cap)
}

pub fn moe_offload_override_arg(meta: &GgufMetadata, budget_bytes: u64, model_bytes: u64, resident_ratio: Option<f32>) -> Option<String> {
    let blocks = meta.block_count.filter(|&b| b > 0 && meta.expert_count.unwrap_or(0) > 0)?;
    if !(resident_ratio.is_some_and(|r| r < 0.999) || (budget_bytes > 0 && model_bytes > budget_bytes.saturating_mul(3) / 4)) {
        return None;
    }
    let ratio = resident_ratio.unwrap_or_else(|| if model_bytes == 0 { 0.5 } else { ((budget_bytes as f32 * 0.70) / model_bytes as f32).clamp(0.1, 0.95) }).clamp(0.0, 0.99);
    let keep = ((blocks as f32) * ratio).floor() as u32;
    (keep < blocks).then(|| format!(r"blk\.({})\.ffn_.*_exps\.=CPU", (keep..blocks).map(|b| b.to_string()).collect::<Vec<_>>().join("|")))
}

fn pressure_rank(level: MemoryPressureLevel) -> u8 {
    match level {
        MemoryPressureLevel::Normal => 0,
        MemoryPressureLevel::Warning => 1,
        MemoryPressureLevel::Critical => 2,
    }
}

pub fn max_memory_pressure(a: MemoryPressureLevel, b: MemoryPressureLevel) -> MemoryPressureLevel {
    if pressure_rank(a) >= pressure_rank(b) { a } else { b }
}

/// Classifies Linux `/proc/pressure/memory` (PSI) lines (`some avg10=...`, `full avg10=...`).
pub fn classify_linux_psi(contents: &str) -> MemoryPressureLevel {
    let parse_avg10 = |prefix: &str| -> f64 {
        contents
            .lines()
            .find(|l| l.starts_with(prefix))
            .and_then(|l| l.split_whitespace().find_map(|tok| tok.strip_prefix("avg10=")))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let some = parse_avg10("some ");
    let full = parse_avg10("full ");
    if full >= 5.0 || some >= 30.0 {
        MemoryPressureLevel::Critical
    } else if some >= 10.0 {
        MemoryPressureLevel::Warning
    } else {
        MemoryPressureLevel::Normal
    }
}

/// Classifies cgroup v2 `memory.events` counter deltas (`oom`/`oom_kill` -> Critical, `high`/`low` -> Warning).
pub fn classify_linux_cgroup_events(prev: &str, curr: &str) -> MemoryPressureLevel {
    fn parse(raw: &str) -> BTreeMap<&str, u64> {
        raw.lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                Some((it.next()?, it.next()?.parse::<u64>().ok()?))
            })
            .collect()
    }
    let (a, b) = (parse(prev), parse(curr));
    let delta = |k: &str| b.get(k).copied().unwrap_or(0).saturating_sub(a.get(k).copied().unwrap_or(0));
    if delta("oom") > 0 || delta("oom_kill") > 0 {
        MemoryPressureLevel::Critical
    } else if delta("high") > 0 || delta("low") > 0 {
        MemoryPressureLevel::Warning
    } else {
        MemoryPressureLevel::Normal
    }
}

/// Classifies Linux `/proc/meminfo` free-headroom ratio (`MemAvailable / MemTotal`).
pub fn classify_linux_meminfo(contents: &str) -> MemoryPressureLevel {
    let kb = |key: &str| -> Option<u64> {
        contents
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
    };
    let (Some(total), Some(avail)) = (kb("MemTotal:"), kb("MemAvailable:")) else {
        return MemoryPressureLevel::Normal;
    };
    if total == 0 {
        return MemoryPressureLevel::Normal;
    }
    let pct = (avail as f64 / total as f64) * 100.0;
    if pct < 6.0 {
        MemoryPressureLevel::Critical
    } else if pct < 12.0 {
        MemoryPressureLevel::Warning
    } else {
        MemoryPressureLevel::Normal
    }
}

/// Resolves the current process's cgroup v2 `memory.events` path from `/proc/self/cgroup`.
#[cfg(any(target_os = "linux", test))]
fn linux_cgroup_memory_events_path(proc_self_cgroup: &str) -> std::path::PathBuf {
    let rel = proc_self_cgroup.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("0::")?;
        let trimmed = rest.trim().trim_start_matches('/');
        if trimmed.split('/').any(|seg| seg == "..") { return None; }
        Some(trimmed)
    });
    match rel {
        Some(r) if !r.is_empty() => std::path::Path::new("/sys/fs/cgroup").join(r).join("memory.events"),
        _ => std::path::PathBuf::from("/sys/fs/cgroup/memory.events"),
    }
}

/// Samples live Linux OS memory pressure from PSI (`/proc/pressure/memory`),
/// cgroup v2 (`memory.events`), and `/proc/meminfo`. Returns `Normal` on non-Linux hosts.
pub fn probe_linux_memory_pressure(prev_cgroup_events: &mut Option<String>) -> MemoryPressureLevel {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = prev_cgroup_events;
        MemoryPressureLevel::Normal
    }
    #[cfg(target_os = "linux")]
    {
        let mut level = MemoryPressureLevel::Normal;
        if let Ok(psi) = std::fs::read_to_string("/proc/pressure/memory") {
            level = max_memory_pressure(level, classify_linux_psi(&psi));
        }
        let cg_path = std::fs::read_to_string("/proc/self/cgroup")
            .map(|c| linux_cgroup_memory_events_path(&c))
            .unwrap_or_else(|_| std::path::PathBuf::from("/sys/fs/cgroup/memory.events"));
        if let Ok(cg) = std::fs::read_to_string(&cg_path).or_else(|_| std::fs::read_to_string("/sys/fs/cgroup/memory.events")) {
            if let Some(prev) = prev_cgroup_events.as_deref() {
                level = max_memory_pressure(level, classify_linux_cgroup_events(prev, &cg));
            }
            *prev_cgroup_events = Some(cg);
        }
        if let Ok(mi) = std::fs::read_to_string("/proc/meminfo") {
            level = max_memory_pressure(level, classify_linux_meminfo(&mi));
        }
        level
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_strict_mutual_exclusion_between_rewriter_and_local_chat() {
        let gov = MemoryGovernor::default();
        let t0 = Instant::now();

        let p1 = gov.acquire_heavy(HeavyModelKind::Rewriter, "small-lead", 5_690_000_000, t0);
        assert_eq!(p1.evict_previous, None);
        gov.release_heavy(HeavyModelKind::Rewriter, t0);

        // Switching to LocalChat MUST evict Rewriter across every RAM tier.
        let p2 = gov.acquire_heavy(HeavyModelKind::LocalChat, "inkling-mini-jangh2", 10_210_000_000, t0);
        assert_eq!(p2.evict_previous, Some(HeavyModelKind::Rewriter));
        assert_eq!(p2.evict_previous_model_id.as_deref(), Some("small-lead"));

        let snap = gov.snapshot();
        assert_eq!(snap.active_heavy, Some(HeavyModelKind::LocalChat));
        assert_eq!(snap.active_heavy_bytes, 10_210_000_000);
    }

    #[test]
    fn evicts_vision_projector_immediately_and_auxiliaries_after_idle() {
        let gov = MemoryGovernor::default();
        let t0 = Instant::now();

        gov.acquire_auxiliary(AuxiliaryRuntimeKind::VisionProjector, 1_200_000_000, t0);
        assert!(gov.release_auxiliary(AuxiliaryRuntimeKind::VisionProjector, t0));
        assert!(gov.snapshot().active_auxiliaries.is_empty());

        gov.acquire_auxiliary(AuxiliaryRuntimeKind::SupertonicVoice, 240_000_000, t0);
        gov.acquire_auxiliary(AuxiliaryRuntimeKind::SidecarProverWorker, 280_000_000, t0);
        assert!(!gov.release_auxiliary(AuxiliaryRuntimeKind::SupertonicVoice, t0));
        assert!(!gov.release_auxiliary(AuxiliaryRuntimeKind::SidecarProverWorker, t0));

        // After 31s, SidecarProverWorker reaps while Supertonic remains warm until 60s.
        let (_, aux_31) = gov.sweep_idle(t0 + Duration::from_secs(31));
        assert_eq!(aux_31, vec![AuxiliaryRuntimeKind::SidecarProverWorker]);

        let (_, aux_61) = gov.sweep_idle(t0 + Duration::from_secs(61));
        assert_eq!(aux_61, vec![AuxiliaryRuntimeKind::SupertonicVoice]);
    }

    #[test]
    fn heavy_model_evicts_at_two_minute_default_and_on_memory_pressure() {
        let gov = MemoryGovernor::default();
        let t0 = Instant::now();

        gov.acquire_heavy(HeavyModelKind::Rewriter, "small-lead", 5_690_000_000, t0);
        gov.release_heavy(HeavyModelKind::Rewriter, t0);

        let (h_early, _) = gov.sweep_idle(t0 + Duration::from_secs(119));
        assert_eq!(h_early, None);

        let (h_due, _) = gov.sweep_idle(t0 + Duration::from_secs(120));
        assert_eq!(h_due, Some(HeavyModelKind::Rewriter));

        // In-flight heavy models must NOT be evicted by acquire_heavy or Warning pressure.
        gov.acquire_heavy(HeavyModelKind::LocalChat, "inkling-mini", 9_090_000_000, t0);
        let blocked = gov.acquire_heavy(HeavyModelKind::Rewriter, "small-lead", 5_690_000_000, t0);
        assert_eq!(blocked.evict_previous, None);
        assert_eq!(blocked.blocked_by_in_flight, Some(HeavyModelKind::LocalChat));
        assert_eq!(gov.snapshot().active_heavy, Some(HeavyModelKind::LocalChat));

        let (h_warn_busy, _) = gov.handle_memory_pressure(MemoryPressureLevel::Warning);
        assert_eq!(h_warn_busy, None);

        // Once idle (in_flight == 0), Warning pressure evicts immediately.
        gov.release_heavy(HeavyModelKind::LocalChat, t0);
        let (h_warn, _) = gov.handle_memory_pressure(MemoryPressureLevel::Warning);
        assert_eq!(h_warn, Some(HeavyModelKind::LocalChat));
        assert_eq!(gov.snapshot().pressure_evictions, 1);
    }

    #[test]
    fn classifies_linux_psi_cgroup_events_and_meminfo_pressure() {
        assert_eq!(
            classify_linux_psi("some avg10=2.50 avg60=1.00 avg300=0.00 total=10\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"),
            MemoryPressureLevel::Normal
        );
        assert_eq!(
            classify_linux_psi("some avg10=14.20 avg60=3.00 avg300=0.00 total=100\nfull avg10=1.00 avg60=0.00 avg300=0.00 total=5\n"),
            MemoryPressureLevel::Warning
        );
        assert_eq!(
            classify_linux_psi("some avg10=18.00 avg60=5.00 avg300=0.00 total=100\nfull avg10=6.10 avg60=2.00 avg300=0.00 total=20\n"),
            MemoryPressureLevel::Critical
        );

        let cg_base = "low 0\nhigh 1\nmax 0\noom 0\noom_kill 0\n";
        let cg_high = "low 0\nhigh 3\nmax 0\noom 0\noom_kill 0\n";
        let cg_oom = "low 0\nhigh 3\nmax 0\noom 1\noom_kill 1\n";
        assert_eq!(classify_linux_cgroup_events(cg_base, cg_base), MemoryPressureLevel::Normal);
        assert_eq!(classify_linux_cgroup_events(cg_base, cg_high), MemoryPressureLevel::Warning);
        assert_eq!(classify_linux_cgroup_events(cg_high, cg_oom), MemoryPressureLevel::Critical);

        assert_eq!(
            classify_linux_meminfo("MemTotal:       16000000 kB\nMemAvailable:    4000000 kB\n"),
            MemoryPressureLevel::Normal
        );
        assert_eq!(
            classify_linux_meminfo("MemTotal:       16000000 kB\nMemAvailable:    1600000 kB\n"),
            MemoryPressureLevel::Warning
        );
        assert_eq!(
            classify_linux_meminfo("MemTotal:       16000000 kB\nMemAvailable:     800000 kB\n"),
            MemoryPressureLevel::Critical
        );
    }

    #[test]
    fn multi_model_lru_pool_evicts_only_idle_and_computes_autofit_and_moe_offload() {
        let gov = MemoryGovernor::default();
        let gib = 1024u64 * 1024 * 1024;
        // 32 GiB usable - 2 GiB Sealed VM - 2 GiB Darkbloom - 4 GiB margin = 24 GiB budget.
        gov.set_memory_budget(32 * gib, 2 * gib, 2 * gib, 4 * gib);
        let t0 = Instant::now();

        let p1 = gov.acquire_heavy(HeavyModelKind::Rewriter, "rewriter-4b", 4 * gib, t0);
        assert!(p1.evict_models.is_empty());
        gov.release_heavy_model(HeavyModelKind::Rewriter, "rewriter-4b", t0);

        let p2 = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-12b", 10 * gib, t0 + Duration::from_secs(1));
        assert!(p2.evict_models.is_empty());
        assert_eq!(gov.snapshot().resident_heavy_slots.len(), 2);
        gov.release_heavy_model(HeavyModelKind::LocalChat, "chat-12b", t0 + Duration::from_secs(1));

        // Loading a 14 GiB model (4 + 10 + 14 = 28 > 24 GiB) evicts oldest idle (`rewriter-4b`) while keeping `chat-12b`.
        let p3 = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-27b", 14 * gib, t0 + Duration::from_secs(2));
        assert_eq!(p3.evict_models, vec![(HeavyModelKind::Rewriter, "rewriter-4b".into())]);
        assert_eq!(gov.snapshot().resident_heavy_slots.len(), 2);

        // DecisionModel auxiliary has 90s idle timeout.
        assert_eq!(AuxiliaryRuntimeKind::DecisionModel.default_idle_timeout(), Duration::from_secs(90));

        let meta = GgufMetadata {
            context_length: Some(32_768),
            block_count: Some(32),
            embedding_length: Some(4096),
            head_count_kv: Some(8),
            expert_count: Some(64),
            expert_used_count: Some(8),
            ..Default::default()
        };
        let ctx_q8 = autofit_context_tokens(&meta, 2 * gib, "q8_0", 4);
        let ctx_f16 = autofit_context_tokens(&meta, 2 * gib, "f16", 4);
        assert!(ctx_q8 >= 512 && ctx_q8 % 512 == 0 && ctx_q8 >= ctx_f16);

        let ot = moe_offload_override_arg(&meta, 16 * gib, 20 * gib, Some(0.5)).unwrap();
        assert!(ot.starts_with(r"blk\.(16|17|") && ot.ends_with(r"31)\.ffn_.*_exps\.=CPU"));
        assert!(moe_offload_override_arg(&GgufMetadata::default(), 16 * gib, 20 * gib, None).is_none());
    }

    #[test]
    fn budget_blocks_auxiliary_contention_oversized_models_and_guards_critical_stale_release() {
        let gov = MemoryGovernor::default();
        let gib = 1024u64 * 1024 * 1024;
        // 10 GiB budget
        gov.set_memory_budget(10 * gib, 0, 0, 0);
        let t0 = Instant::now();

        // Single oversized model (> 10 GiB budget) must be blocked without being pushed.
        let over = gov.acquire_heavy(HeavyModelKind::LocalChat, "huge-32b", 12 * gib, t0);
        assert!(over.blocked_by_in_flight.is_some());
        assert!(gov.snapshot().resident_heavy_slots.is_empty());

        // In-flight auxiliary (4 GiB) + incoming heavy (8 GiB) > 10 GiB must block without pushing.
        gov.acquire_auxiliary(AuxiliaryRuntimeKind::RagEmbedder, 4 * gib, t0);
        let blocked_aux = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-8b", 8 * gib, t0);
        assert!(blocked_aux.blocked_by_in_flight.is_some());
        assert!(gov.snapshot().resident_heavy_slots.is_empty());
        gov.release_auxiliary(AuxiliaryRuntimeKind::RagEmbedder, t0);

        // Critical pressure stale-decrement guard: evict in-flight heavy, load new heavy,
        // stale release from old task must not decrement new task's in_flight to 0.
        let p_old = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-4b", 4 * gib, t0);
        assert!(p_old.blocked_by_in_flight.is_none());
        let (evicted, _) = gov.handle_memory_pressure_all(MemoryPressureLevel::Critical);
        assert_eq!(evicted, vec![HeavyModelKind::LocalChat]);

        let p_new = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-4b", 4 * gib, t0 + Duration::from_secs(1));
        assert!(p_new.blocked_by_in_flight.is_none());
        // Old request unwinds and releases -> absorbed by evicted_in_flight_heavy.
        gov.release_heavy_model(HeavyModelKind::LocalChat, "chat-4b", t0 + Duration::from_secs(2));
        assert_eq!(gov.snapshot().resident_heavy_slots[0].in_flight, 1);
        // New request finishes and releases -> now 0.
        gov.release_heavy_model(HeavyModelKind::LocalChat, "chat-4b", t0 + Duration::from_secs(3));
        assert_eq!(gov.snapshot().resident_heavy_slots[0].in_flight, 0);
    }

    #[test]
    fn parses_linux_cgroup_v2_memory_events_path_and_rejects_traversal() {
        let p = linux_cgroup_memory_events_path("1:name=systemd:/foo\n0::/user.slice/user-1000.slice/session-2.scope\n");
        assert_eq!(p, std::path::PathBuf::from("/sys/fs/cgroup/user.slice/user-1000.slice/session-2.scope/memory.events"));
        assert_eq!(linux_cgroup_memory_events_path("0::/\n"), std::path::PathBuf::from("/sys/fs/cgroup/memory.events"));
        assert_eq!(linux_cgroup_memory_events_path("0::/../../etc\n"), std::path::PathBuf::from("/sys/fs/cgroup/memory.events"));
    }

    #[test]
    fn universal_admission_closes_auxiliary_and_reacquire_resize_bypasses_and_enforces_priority() {
        let gov = MemoryGovernor::default();
        let gib = 1024u64 * 1024 * 1024;
        gov.set_memory_budget(10 * gib, 0, 0, 0);
        let t0 = Instant::now();

        // 1. Auxiliary exceeding budget MUST fail closed instead of recording blindly.
        let aux_over = gov.try_acquire_auxiliary(AuxiliaryRuntimeKind::RagEmbedder, 12 * gib, LeasePriority::ExplicitCompute, t0);
        assert!(aux_over.is_err());
        assert_eq!(gov.snapshot().active_auxiliary_bytes, 0);

        // 2. Reacquiring an existing resident heavy model with a larger KV/context size exceeding budget MUST be blocked!
        let p1 = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-4b", 4 * gib, t0);
        assert!(p1.blocked_by_in_flight.is_none());
        let p_resize_over = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-4b", 12 * gib, t0 + Duration::from_secs(1));
        assert!(p_resize_over.blocked_by_in_flight.is_some());
        assert_eq!(gov.snapshot().resident_heavy_slots[0].estimated_bytes, 4 * gib);
        assert_eq!(gov.snapshot().resident_heavy_slots[0].in_flight, 1);
        gov.release_heavy_model(HeavyModelKind::LocalChat, "chat-4b", t0 + Duration::from_secs(2));

        // 3. Conservative single active background GPU-serving lease default (Darkbloom blocks concurrent Malibu).
        let wk1 = gov.try_acquire_work_lease(WorkLeaseKind::Darkbloom, LeasePriority::BackgroundWork, Preemptibility::Checkpointable, 5 * gib, t0 + Duration::from_secs(3));
        assert!(wk1.is_ok());
        let wk2 = gov.try_acquire_work_lease(WorkLeaseKind::Malibu, LeasePriority::BackgroundWork, Preemptibility::Checkpointable, 2 * gib, t0 + Duration::from_secs(4));
        assert!(wk2.is_err());

        // 4. ForegroundUser heavy model preempts Checkpointable BackgroundWork cleanly when budget requires headroom.
        let fg = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-8b", 8 * gib, t0 + Duration::from_secs(5));
        assert!(fg.blocked_by_in_flight.is_none());
        assert_eq!(fg.preempt_work_leases, vec![WorkLeaseKind::Darkbloom]);
        assert!(gov.snapshot().active_work_leases.is_empty());
        gov.release_heavy_model(HeavyModelKind::LocalChat, "chat-8b", t0 + Duration::from_secs(6));

        // 5. NonPreemptible ExplicitCompute (e.g. active Prover) is NEVER preempted by ForegroundUser.
        gov.clear_heavy(None);
        assert!(gov.try_acquire_work_lease(WorkLeaseKind::Prover, LeasePriority::ExplicitCompute, Preemptibility::NonPreemptible, 6 * gib, t0 + Duration::from_secs(7)).is_ok());
        let blocked_by_prover = gov.acquire_heavy(HeavyModelKind::LocalChat, "chat-8b", 6 * gib, t0 + Duration::from_secs(8));
        assert!(blocked_by_prover.blocked_by_in_flight.is_some());
        assert_eq!(gov.snapshot().active_work_leases.len(), 1);
    }
}
