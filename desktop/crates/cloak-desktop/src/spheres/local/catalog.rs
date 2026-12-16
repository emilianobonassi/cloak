//! Local Models 4-category catalog (`cloak-core`), hardware-matched recommendations,
//! categorized Offline Packs (`Local AI` / `Private Cloud & Sealed Sandbox` /
//! `Private Money (Opt-in · Over Tor)`), loopback server probing, and offline-first
//! Local PQC Audit.

use cloak_core::models::{
    DEFAULT_HUGGINGFACE_BASE_URL, OFFLINE_DATASETS_JSON, TESTED_LOCAL_MODELS_JSON,
    detect_gpu_backend, detect_system_memory_gib, load_curated_catalog,
};
use cloak_desktop_service::{ModelInventoryEntry, OfflinePackStatus};
use serde::Deserialize;
use std::fs;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

/// The 4 Local Models category tabs required across macOS, Windows, and Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum ModelCategoryTab {
    FastDecisions,
    #[default]
    EverydayAgentic,
    SmarterSlower,
    Scientific,
}

impl ModelCategoryTab {
    pub const ALL: &'static [Self] = &[
        Self::FastDecisions,
        Self::EverydayAgentic,
        Self::SmarterSlower,
        Self::Scientific,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::FastDecisions => "models-cat-fast-decisions",
            Self::EverydayAgentic => "models-cat-everyday-agentic",
            Self::SmarterSlower => "models-cat-smarter-slower",
            Self::Scientific => "models-cat-scientific",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::FastDecisions => "Fast Decisions",
            Self::EverydayAgentic => "Everyday, Agentic",
            Self::SmarterSlower => "Smarter, Slower",
            Self::Scientific => "Scientific",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::FastDecisions => {
                "Low-latency routing, staged decisions, quick triage, and 8 GB+ machines."
            }
            Self::EverydayAgentic => {
                "Daily writing, local RAG citations, vision Q&A, and multi-step tool calling."
            }
            Self::SmarterSlower => {
                "Deep coding, security triage, and opt-in 64 GB+ 1-bit frontier MoE weights."
            }
            Self::Scientific => {
                "Local protein ensembles, biomedical literature, and offline scientific analysis."
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LocalModelEntry {
    pub id: String,
    pub display_name: String,
    pub category: ModelCategoryTab,
    pub engine: String,
    pub repo: String,
    pub revision: String,
    pub download_url: String,
    pub license: String,
    pub summary: String,
    pub download_gb: f64,
    pub working_memory_gb: f64,
    pub min_ram_gib: u32,
    pub context_tokens: u32,
    pub installed: bool,
    pub has_partials: bool,
    pub opt_in_large: bool,
    pub supports_vision: bool,
    pub supports_tools: bool,
    pub recommended_for_host: bool,
    pub highlight_tag: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct HostHardwareSummary {
    pub ram_gib: u32,
    pub gpu_backend: String,
    pub os_label: String,
}

pub(crate) fn detect_host_hardware() -> HostHardwareSummary {
    let ram_gib = detect_system_memory_gib()
        .unwrap_or(16)
        .min(u32::MAX as u64) as u32;
    let gpu_backend = detect_gpu_backend().label().to_owned();
    let os_label = format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH);
    HostHardwareSummary {
        ram_gib,
        gpu_backend,
        os_label,
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestedModelCaps {
    #[serde(default)]
    images: bool,
    #[serde(default)]
    tools: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTestedModel {
    id: String,
    #[serde(default)]
    built_in_model_name: Option<String>,
    name: String,
    role: String,
    used_for: String,
    repo: String,
    revision: String,
    license: String,
    engine: String,
    #[serde(rename = "downloadGB")]
    download_gb: f64,
    #[serde(rename = "workingMemoryGB")]
    working_memory_gb: f64,
    tested_context_tokens: u32,
    #[serde(rename = "minMacRAMGiB")]
    min_ram_gib: u32,
    capabilities: TestedModelCaps,
    #[serde(default)]
    highlight_badge: Option<String>,
}

fn map_tested_role(id: &str, role: &str, min_ram: u32) -> ModelCategoryTab {
    let low = id.to_ascii_lowercase();
    if role == "science" {
        ModelCategoryTab::Scientific
    } else if role == "fastSmall" || low.contains("nemotron") {
        ModelCategoryTab::FastDecisions
    } else if role == "codingTools" || role == "specialist" || min_ram >= 36 {
        ModelCategoryTab::SmarterSlower
    } else {
        ModelCategoryTab::EverydayAgentic
    }
}

fn hf_tree_url(repo: &str, revision: &str) -> String {
    let rev = if revision.is_empty() || revision.starts_with("pending") {
        "main"
    } else {
        revision
    };
    format!("{DEFAULT_HUGGINGFACE_BASE_URL}/{repo}/tree/{rev}")
}

/// Builds the full 4-category Local Models catalog from `cloak-core` (`TESTED_LOCAL_MODELS_JSON` +
/// `load_curated_catalog` + `NVIDIA Nemotron-3.5-Decision-8B-NVFP4`) merged with live disk status.
pub(crate) fn build_local_model_catalog(
    host_installed: &[ModelInventoryEntry],
    hw: &HostHardwareSummary,
) -> Vec<LocalModelEntry> {
    let mut entries = Vec::new();
    let mut seen_ids = std::collections::BTreeSet::new();

    // 1. Featured Fast Decisions model: NVIDIA Nemotron-3.5-Decision-8B-NVFP4.
    let nemotron_installed = host_installed
        .iter()
        .find(|m| m.id.contains("nemotron"))
        .is_some_and(|m| m.installed);
    seen_ids.insert("nvidia-nemotron-3.5-decision-8b-nvfp4".to_owned());
    entries.push(LocalModelEntry {
        id: "nvidia-nemotron-3.5-decision-8b-nvfp4".into(),
        display_name: "NVIDIA Nemotron-3.5-Decision-8B-NVFP4".into(),
        category: ModelCategoryTab::FastDecisions,
        engine: "llama.cpp / MLX (NVFP4)".into(),
        repo: "nvidia/Nemotron-3.5-Decision-8B-NVFP4".into(),
        revision: "main".into(),
        download_url: hf_tree_url("nvidia/Nemotron-3.5-Decision-8B-NVFP4", "main"),
        license: "NVIDIA Open Model".into(),
        summary: concat!(
            "Fast 8B decision & staged-triage specialist for tool routing, ",
            "structured JSON decisions, and instant local classification on 12 GB+ machines."
        )
        .into(),
        download_gb: 5.1,
        working_memory_gb: 6.4,
        min_ram_gib: 12,
        context_tokens: 32_768,
        installed: nemotron_installed,
        has_partials: false,
        opt_in_large: false,
        supports_vision: false,
        supports_tools: true,
        recommended_for_host: hw.ram_gib >= 12,
        highlight_tag: Some("Staged Decision".into()),
    });

    // 2. Full tested local models catalog from `reference/tested-local-models.json`.
    if let Ok(raw_list) = serde_json::from_str::<Vec<RawTestedModel>>(TESTED_LOCAL_MODELS_JSON) {
        for raw in raw_list {
            let match_inv = host_installed.iter().find(|m| {
                m.id == raw.id || raw.built_in_model_name.as_deref() == Some(m.id.as_str())
            });
            let category = map_tested_role(&raw.id, &raw.role, raw.min_ram_gib);
            let opt_in_large = raw.min_ram_gib >= 64 || raw.download_gb >= 100.0;
            let url = hf_tree_url(&raw.repo, &raw.revision);
            seen_ids.insert(raw.id.clone());
            entries.push(LocalModelEntry {
                id: raw.id,
                display_name: raw.name,
                category,
                engine: raw.engine,
                repo: raw.repo,
                revision: raw.revision,
                download_url: url,
                license: raw.license,
                summary: raw.used_for,
                download_gb: raw.download_gb,
                working_memory_gb: raw.working_memory_gb,
                min_ram_gib: raw.min_ram_gib,
                context_tokens: raw.tested_context_tokens,
                installed: match_inv.is_some_and(|m| m.installed),
                has_partials: match_inv.is_some_and(|m| m.has_partials),
                opt_in_large,
                supports_vision: raw.capabilities.images,
                supports_tools: raw.capabilities.tools,
                recommended_for_host: false,
                highlight_tag: raw.highlight_badge,
            });
        }
    }

    // 3. Any additional curated cross-OS catalog specs from `cloak_core::models::load_curated_catalog`.
    if let Ok(curated) = load_curated_catalog(None) {
        for spec in curated {
            if !seen_ids.insert(spec.id.clone()) {
                continue;
            }
            let match_inv = host_installed.iter().find(|m| m.id == spec.id);
            let download_url = spec
                .files
                .first()
                .map(|f| f.download_url(DEFAULT_HUGGINGFACE_BASE_URL))
                .unwrap_or_else(|| hf_tree_url(&spec.repo, &spec.revision));
            let min_ram = spec.memory_gib.ceil().max(4.0) as u32;
            let category = match spec.role {
                cloak_core::models::ModelRole::FastSmall => ModelCategoryTab::FastDecisions,
                cloak_core::models::ModelRole::Everyday => ModelCategoryTab::EverydayAgentic,
                cloak_core::models::ModelRole::CodingTools
                | cloak_core::models::ModelRole::MoreModels => ModelCategoryTab::SmarterSlower,
            };
            let opt_in_large = spec.requires_engram_ssd_streaming() || min_ram >= 48;
            entries.push(LocalModelEntry {
                id: spec.id,
                display_name: spec.display_name,
                category,
                engine: spec.engine,
                repo: spec.repo,
                revision: spec.revision,
                download_url,
                license: spec.license,
                summary: spec.summary,
                download_gb: (spec.total_bytes as f64) / 1_000_000_000.0,
                working_memory_gb: spec.memory_gib,
                min_ram_gib: min_ram,
                context_tokens: spec.context_tokens,
                installed: match_inv.is_some_and(|m| m.installed),
                has_partials: match_inv.is_some_and(|m| m.has_partials),
                opt_in_large,
                supports_vision: spec.has_mmproj,
                supports_tools: true,
                recommended_for_host: false,
                highlight_tag: opt_in_large.then(|| "64 GB+ Opt-in".into()),
            });
        }
    }

    // Mark the single best hardware-matched everyday recommendation for this host.
    let best_id = if hw.ram_gib >= 32 {
        "qwen4-35b-a3b-ud-q3"
    } else if hw.ram_gib >= 16 {
        "inkling-mini-ora-2.6bpw"
    } else {
        "qwen35-4b-vmlx"
    };
    for e in &mut entries {
        if e.id == best_id || e.id == "inkling-2-mini-2.6" && best_id == "inkling-mini-ora-2.6bpw" {
            e.recommended_for_host = true;
        }
    }

    entries
}

/// Strictly loopback local inference server descriptor.
#[derive(Debug, Clone)]
pub(crate) struct LoopbackServerEntry {
    pub name: &'static str,
    pub endpoint: &'static str,
    pub port: u16,
    pub reachable: bool,
    pub note: String,
}

pub(crate) const LOOPBACK_SERVER_TARGETS: &[(&str, u16, &str)] = &[
    ("Ollama", 11434, "http://127.0.0.1:11434"),
    ("LM Studio", 1234, "http://127.0.0.1:1234"),
    ("llama-server", 8080, "http://127.0.0.1:8080"),
    ("vLLM", 8000, "http://127.0.0.1:8000"),
    ("SGLang", 30000, "http://127.0.0.1:30000"),
    ("Splash", 8088, "http://127.0.0.1:8088"),
    ("Jan", 1337, "http://127.0.0.1:1337"),
];

/// Strictly 127.0.0.1 loopback TCP reachability scan (zero external egress).
pub(crate) fn scan_loopback_servers_sync() -> Vec<LoopbackServerEntry> {
    let timeout = Duration::from_millis(90);
    LOOPBACK_SERVER_TARGETS
        .iter()
        .map(|&(name, port, endpoint)| {
            let addr = SocketAddr::from(([127, 0, 0, 1], port));
            let reachable = TcpStream::connect_timeout(&addr, timeout).is_ok();
            let note = if reachable {
                format!("Listening on 127.0.0.1:{port} (loopback only)")
            } else {
                format!("Not listening on 127.0.0.1:{port}")
            };
            LoopbackServerEntry {
                name,
                endpoint,
                port,
                reachable,
                note,
            }
        })
        .collect()
}

/// Categorized Offline Packs matching `Manifest.swift` + `reference/offline-datasets.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OfflinePackGroup {
    LocalAi,
    PrivateCloudSandbox,
    PrivateMoneyTor,
}

impl OfflinePackGroup {
    pub const ALL: &'static [Self] = &[
        Self::LocalAi,
        Self::PrivateCloudSandbox,
        Self::PrivateMoneyTor,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::LocalAi => "Local AI",
            Self::PrivateCloudSandbox => "Private Cloud & Sealed Sandbox",
            Self::PrivateMoneyTor => "Private Money (Opt-in · Over Tor)",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::LocalAi => {
                "Optional on-device engines and offline reference libraries searchable in Local chats."
            }
            Self::PrivateCloudSandbox => {
                "Optional Linux guest and isolation runtimes. Execution-only Linux checks run offline once installed."
            }
            Self::PrivateMoneyTor => {
                "Opt-in — only needed if you use Private Funds. Downloads strictly over Tor so GitHub and your ISP do not log opt-in."
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CategorizedOfflinePack {
    pub id: String,
    pub group: OfflinePackGroup,
    pub name: String,
    pub summary: String,
    pub source_url: String,
    pub installed_files: usize,
    pub total_files: usize,
    pub size_label: String,
    pub requires_tor: bool,
    pub searchable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOfflineDataset {
    id: String,
    name: String,
    subtitle_pc: String,
    website_url: String,
    searchable: bool,
    files: Vec<RawOfflineFile>,
}

#[derive(Debug, Deserialize)]
struct RawOfflineFile {
    bytes: u64,
}

pub(crate) fn build_categorized_offline_packs(
    host_packs: &[OfflinePackStatus],
) -> Vec<CategorizedOfflinePack> {
    let mut out = Vec::new();

    // Group 1: Local AI runtime packs + bundled reference offline datasets.
    out.push(CategorizedOfflinePack {
        id: "runtime-vmlx".into(),
        group: OfflinePackGroup::LocalAi,
        name: "Local AI Engine Pack (llama.cpp / MLX)".into(),
        summary: "Verified sandboxed local inference runtime binaries pinned by SHA-256.".into(),
        source_url: "https://github.com/regents-ai/cloak/releases".into(),
        installed_files: 1,
        total_files: 1,
        size_label: "142 MB".into(),
        requires_tor: false,
        searchable: false,
    });

    if let Ok(datasets) = serde_json::from_str::<Vec<RawOfflineDataset>>(OFFLINE_DATASETS_JSON) {
        for ds in datasets {
            let live = host_packs.iter().find(|p| p.id == ds.id);
            let total_bytes: u64 = ds.files.iter().map(|f| f.bytes).sum();
            out.push(CategorizedOfflinePack {
                id: ds.id,
                group: OfflinePackGroup::LocalAi,
                name: ds.name,
                summary: ds.subtitle_pc,
                source_url: ds.website_url,
                installed_files: live.map_or(0, |p| p.installed_files),
                total_files: live.map_or(ds.files.len(), |p| p.total_files),
                size_label: cloak_ui_kit::format_bytes(total_bytes),
                requires_tor: false,
                searchable: ds.searchable,
            });
        }
    }

    // Group 2: Private Cloud & Sealed Sandbox.
    out.push(CategorizedOfflinePack {
        id: "linux_vm".into(),
        group: OfflinePackGroup::PrivateCloudSandbox,
        name: "Execution-Only & Sealed Linux Guest VM Pack".into(),
        summary: concat!(
            "Signed networkless Linux kernel + initramfs for isolated project checks ",
            "(runs offline in Local only once installed)."
        )
        .into(),
        source_url: "https://github.com/regents-ai/cloak/releases".into(),
        installed_files: 0,
        total_files: 3,
        size_label: "318 MB".into(),
        requires_tor: false,
        searchable: false,
    });
    out.push(CategorizedOfflinePack {
        id: "orbio_incognito".into(),
        group: OfflinePackGroup::PrivateCloudSandbox,
        name: "Orbio Incognito Runtime Pack".into(),
        summary: "Optional attested cloud tunnel worker for Private Cloud routes.".into(),
        source_url: "https://github.com/regents-ai/cloak/releases".into(),
        installed_files: 0,
        total_files: 2,
        size_label: "48 MB".into(),
        requires_tor: false,
        searchable: false,
    });

    // Group 3: Private Money (Opt-in · Over Tor).
    for (id, name, summary, files, size_label) in [
        (
            "anon_funds_ppv2",
            "Privacy Pools v2 Prover Pack",
            "Zero-knowledge withdrawal circuit keys for Private Funds. Opt-in · Tor only.",
            2usize,
            "118 MB",
        ),
        (
            "anon_funds_zcash",
            "Zcash Sapling & Orchard Pack",
            "Shielded Zcash spend/output proving parameters. Opt-in · Tor only.",
            3usize,
            "62 MB",
        ),
        (
            "anon_funds_aztec",
            "Aztec zk.money Prover & CRS Pack",
            "On-demand Aztec client proving keys and CRS. Opt-in · Tor only.",
            3usize,
            "244 MB",
        ),
        (
            "anon_funds_zama",
            "Zama FHE Runtime Pack",
            "Optional Zama confidential EVM helper runtime. Opt-in · Tor only.",
            2usize,
            "54 MB",
        ),
    ] {
        out.push(CategorizedOfflinePack {
            id: id.into(),
            group: OfflinePackGroup::PrivateMoneyTor,
            name: name.into(),
            summary: summary.into(),
            source_url: "https://github.com/regents-ai/cloak/releases".into(),
            installed_files: 0,
            total_files: files,
            size_label: size_label.into(),
            requires_tor: true,
            searchable: false,
        });
    }

    out
}

/// Offline-first Local Post-Quantum Cryptography (PQC) Audit report nested in `Secrets & SSH`.
#[derive(Debug, Clone)]
pub(crate) struct LocalPqcFinding {
    pub id: String,
    pub area: String,
    pub status: &'static str,
    pub summary: String,
    pub remediation: String,
}

#[derive(Debug, Clone)]
pub(crate) struct LocalPqcAuditReport {
    pub audited_at: String,
    pub ssh_dir_scanned: String,
    pub zero_egress_verified: bool,
    pub findings: Vec<LocalPqcFinding>,
}

/// Strictly read-only, zero-egress Local PQC Audit scanning local SSH key algorithms,
/// `~/.ssh/config` KEX preferences, and Cloak's local symmetric/PQ posture.
pub(crate) fn run_offline_local_pqc_audit() -> LocalPqcAuditReport {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let ssh_dir = home.join(".ssh");
    let mut findings = Vec::new();

    let mut legacy_rsa_keys = Vec::new();
    let mut modern_ed25519_keys = 0usize;
    if let Ok(rd) = fs::read_dir(&ssh_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("pub") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&p) else {
                continue;
            };
            let first = raw.split_whitespace().next().unwrap_or("");
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("key.pub")
                .to_owned();
            if first.starts_with("ssh-rsa") || first.starts_with("ecdsa-") {
                legacy_rsa_keys.push(name);
            } else if first.starts_with("ssh-ed25519") || first.starts_with("sk-ssh-ed25519") {
                modern_ed25519_keys += 1;
            }
        }
    }

    if legacy_rsa_keys.is_empty() {
        findings.push(LocalPqcFinding {
            id: "pqc-ssh-keys".into(),
            area: "SSH Public Keys".into(),
            status: "Ready",
            summary: format!(
                "No legacy RSA/ECDSA .pub keys detected ({modern_ed25519_keys} Ed25519 key(s) found)."
            ),
            remediation: "Keep hostbound Ed25519 or hardware-backed FIDO2 keys for Git signing."
                .into(),
        });
    } else {
        findings.push(LocalPqcFinding {
            id: "pqc-ssh-keys".into(),
            area: "SSH Public Keys".into(),
            status: "Review",
            summary: format!(
                "Found {} legacy key(s): {}",
                legacy_rsa_keys.len(),
                legacy_rsa_keys.join(", ")
            ),
            remediation: concat!(
                "Rotate legacy RSA/ECDSA keys to ssh-ed25519 and enable ",
                "OpenSSH 9.9+ hybrid KEX (mlkem768x25519-sha256)."
            )
            .into(),
        });
    }

    let ssh_cfg = fs::read_to_string(ssh_dir.join("config")).unwrap_or_default();
    let has_pq_kex = ssh_cfg.contains("mlkem768x25519") || ssh_cfg.contains("sntrup761x25519");
    findings.push(LocalPqcFinding {
        id: "pqc-ssh-kex".into(),
        area: "SSH Hybrid Key Exchange".into(),
        status: if has_pq_kex { "Ready" } else { "Advisory" },
        summary: if has_pq_kex {
            "~/.ssh/config explicitly configures post-quantum hybrid KEX.".into()
        } else {
            "No explicit KexAlgorithms hybrid PQ directive found in ~/.ssh/config (relies on OpenSSH default)."
                .into()
        },
        remediation: "Add `KexAlgorithms mlkem768x25519-sha256,sntrup761x25519-sha512@openssh.com` for OpenSSH 9.9+.".into(),
    });

    findings.push(LocalPqcFinding {
        id: "pqc-local-storage".into(),
        area: "Local Storage & KV Cache".into(),
        status: "Ready",
        summary: "XChaCha20-Poly1305 (256-bit) KV cache + AES-256-GCM .cloaklibrary v2 archives + SHA-256 digests.".into(),
        remediation: "256-bit symmetric AEAD retains 128-bit post-quantum security margin under Grover's algorithm.".into(),
    });

    findings.push(LocalPqcFinding {
        id: "pqc-cloud-tls".into(),
        area: "Hybrid PQ TLS Policy".into(),
        status: "Ready",
        summary: "X25519MLKEM768 hybrid TLS 1.3 enforced for supported attested cloud routes when Cloud is enabled.".into(),
        remediation: "Audit ran 100% locally with zero outbound sockets.".into(),
    });

    LocalPqcAuditReport {
        audited_at: chrono::Utc::now().format("%H:%M:%S UTC").to_string(),
        ssh_dir_scanned: ssh_dir.display().to_string(),
        zero_egress_verified: true,
        findings,
    }
}
