//! Dev-only `/break-ui` realistic worst-case, empty, single-item, and 1,284-row datasets
//! across all 7 Local pillars (data-boundary injection only; zero markup hacks).

use crate::spheres::local::catalog::{
    CategorizedOfflinePack, LocalModelEntry, LocalPqcAuditReport, LocalPqcFinding,
    ModelCategoryTab, OfflinePackGroup,
};
use cloak_ui_kit::BreakUiMode;

pub(crate) const WORST_REPO_ID: &str = "northwind-industries-holdings-research/\
DeepSeek-V4.1-Flash-1214-Distilled-Super-Extended-GGUF-Q4_K_XL-v2.0.3-rev9f8e7d6c";
pub(crate) const WORST_LONG_NAME: &str =
    "Aleksandra Wiśniewska-Kowalczyk · 日本語ドキュメント · Tiếng Việt";
pub(crate) const WORST_EMAIL: &str =
    "bartholomew.fitzgerald@northwind-industries-holdings.example.com";
pub(crate) const WORST_URL: &str = "https://huggingface.co/\
northwind-industries-holdings-research/DeepSeek-V4.1-Flash-1214-Distilled-GGUF/\
resolve/9f8e7d6c5b4a4c3d8e2f1a0b9c8d7e6f9f8e7d6c/model-00001-of-00005.gguf";

/// Swarm / OpenFace witnessed catalog row.
#[derive(Debug, Clone)]
pub(crate) struct SwarmCatalogRow {
    pub id: String,
    pub repo_id: String,
    pub revision: String,
    pub size_label: String,
    pub seeders: u32,
    pub witness_verified: bool,
    pub health_label: String,
    pub source_url: String,
}

/// Files RAG search hit row.
#[derive(Debug, Clone)]
pub(crate) struct RagHitRow {
    pub id: String,
    pub rel_path: String,
    pub citation: String,
    pub snippet: String,
    pub tags: String,
}

/// Local Benchmark signed receipt row.
#[derive(Debug, Clone)]
pub(crate) struct BenchmarkReceiptRow {
    pub id: String,
    pub model_name: String,
    pub suite: String,
    pub headline: String,
    pub sha256_short: String,
    pub submitted: bool,
}

/// Private Inbox item row.
#[derive(Debug, Clone)]
pub(crate) struct LocalInboxEntry {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub source_label: String,
    pub status: &'static str,
    pub promoted: bool,
}

/// Knowledge Snapshot version row.
#[derive(Debug, Clone)]
pub(crate) struct SnapshotRow {
    pub id: String,
    pub kind: &'static str,
    pub label: String,
    pub sha256_short: String,
    pub created_at: String,
    pub bytes: u64,
}

/// Local Media search hit row.
#[derive(Debug, Clone)]
pub(crate) struct MediaItemRow {
    pub id: String,
    pub filename: String,
    pub kind: &'static str,
    pub summary: String,
    pub size_bytes: u64,
}

pub(crate) fn apply_models_break_ui(
    live: Vec<LocalModelEntry>,
    mode: BreakUiMode,
) -> Vec<LocalModelEntry> {
    match mode {
        BreakUiMode::Normal => live,
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => live.into_iter().take(1).collect(),
        BreakUiMode::WorstCase => vec![
            LocalModelEntry {
                id: "worst-nemotron-long".into(),
                display_name: format!("NVIDIA Nemotron-3.5-Decision-8B-NVFP4 ({WORST_LONG_NAME})"),
                category: ModelCategoryTab::FastDecisions,
                engine: "llama.cpp (b12858 · NVFP4 + Metal + CUDA + Vulkan)".into(),
                repo: WORST_REPO_ID.into(),
                revision: "9f8e7d6c5b4a4c3d8e2f1a0b9c8d7e6f9f8e7d6c".into(),
                download_url: WORST_URL.into(),
                license: "NVIDIA Open Model License Agreement v1.2".into(),
                summary: format!(
                    "Worst-case stress row for owner {WORST_EMAIL}: verifies wrapping, \
                     non-Latin diacritics, unbreakable repo paths, and narrow 320px cards."
                ),
                download_gb: 250.4,
                working_memory_gb: 64.0,
                min_ram_gib: 64,
                context_tokens: 131_072,
                installed: false,
                has_partials: true,
                partial_bytes: 42_000_000,
                pinned_catalog_id: None,
                opt_in_large: true,
                supports_vision: true,
                supports_tools: true,
                recommended_for_host: true,
                highlight_tag: Some("64 GB+ · Stress Test".into()),
            },
            LocalModelEntry {
                id: "worst-short-name".into(),
                display_name: "Jo".into(),
                category: ModelCategoryTab::EverydayAgentic,
                engine: "MLX".into(),
                repo: "a/b".into(),
                revision: "main".into(),
                download_url: "https://huggingface.co/a/b/tree/main".into(),
                license: "MIT".into(),
                summary: "Minimal 2-character name testing orphaned dashes and pluralization."
                    .into(),
                download_gb: 0.4,
                working_memory_gb: 1.0,
                min_ram_gib: 8,
                context_tokens: 4_096,
                installed: true,
                has_partials: false,
                partial_bytes: 0,
                pinned_catalog_id: None,
                opt_in_large: false,
                supports_vision: false,
                supports_tools: false,
                recommended_for_host: false,
                highlight_tag: None,
            },
            LocalModelEntry {
                id: "worst-smarter-deepseek".into(),
                display_name: format!("DeepSeek-V4.1-Flash-1214 ({WORST_LONG_NAME})"),
                category: ModelCategoryTab::SmarterSlower,
                engine: "llama.cpp (b12858 · Engram mmap 5-shard)".into(),
                repo: WORST_REPO_ID.into(),
                revision: "d84dcdef7b153330554f89c54070152486b12b8f".into(),
                download_url: WORST_URL.into(),
                license: "MIT".into(),
                summary: format!(
                    "64 GB+ opt-in 1-bit frontier MoE stress row for {WORST_EMAIL} with 5-shard Engram streaming."
                ),
                download_gb: 250.4,
                working_memory_gb: 48.0,
                min_ram_gib: 64,
                context_tokens: 32_768,
                installed: false,
                has_partials: true,
                partial_bytes: 42_000_000,
                pinned_catalog_id: None,
                opt_in_large: true,
                supports_vision: false,
                supports_tools: true,
                recommended_for_host: false,
                highlight_tag: Some("64 GB+ · 1-bit MoE".into()),
            },
            LocalModelEntry {
                id: "worst-scientific-bioemu".into(),
                display_name: format!("BioEmu2-MLX Conformational Ensemble ({WORST_LONG_NAME})"),
                category: ModelCategoryTab::Scientific,
                engine: "MLX + Metal (Python 3.12 / marimo 0.26.1)".into(),
                repo: "bios-labs/BioEmu2-MLX-Conformational-Sampling-Ensemble".into(),
                revision: "pending-pin-mlx".into(),
                download_url: WORST_URL.into(),
                license: "MIT".into(),
                summary: "Offline protein conformational sampling stress row verifying narrow 320px scientific cards."
                    .into(),
                download_gb: 2.0,
                working_memory_gb: 10.7,
                min_ram_gib: 16,
                context_tokens: 0,
                installed: false,
                has_partials: false,
                partial_bytes: 0,
                pinned_catalog_id: None,
                opt_in_large: false,
                supports_vision: false,
                supports_tools: false,
                recommended_for_host: false,
                highlight_tag: Some("Recommended for Science".into()),
            },
        ],
        BreakUiMode::Huge => {
            let mut out = live;
            for i in 0..1_024usize {
                let cat = ModelCategoryTab::ALL[i % 4];
                out.push(LocalModelEntry {
                    id: format!("huge-model-{i:04}"),
                    display_name: format!("Catalog Stress Model #{:04} ({})", i + 1, cat.label()),
                    category: cat,
                    engine: "llama.cpp".into(),
                    repo: format!("org-{i:04}/model-checkpoint-gguf-q4-k-m"),
                    revision: format!("{i:040x}"),
                    download_url: format!(
                        "https://huggingface.co/org-{i:04}/model-checkpoint/resolve/main/weights.gguf"
                    ),
                    license: "Apache-2.0".into(),
                    summary: "Virtualized catalog stress entry verifying smooth 1,000+ row scroll."
                        .into(),
                    download_gb: 8.5,
                    working_memory_gb: 10.2,
                    min_ram_gib: 16,
                    context_tokens: 32_768,
                    installed: i % 11 == 0,
                    has_partials: false,
                    partial_bytes: 0,
                    pinned_catalog_id: None,
                    opt_in_large: false,
                    supports_vision: i % 3 == 0,
                    supports_tools: true,
                    recommended_for_host: false,
                    highlight_tag: None,
                });
            }
            out
        }
    }
}

pub(crate) fn swarm_rows_for_mode(mode: BreakUiMode) -> Vec<SwarmCatalogRow> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![SwarmCatalogRow {
            id: "of-1".into(),
            repo_id: "nvidia/Nemotron-3.5-Decision-8B-NVFP4".into(),
            revision: "9f8e7d6c5b4a".into(),
            size_label: "5.1 GB".into(),
            seeders: 1,
            witness_verified: true,
            health_label: "1 peer".into(),
            source_url: "https://huggingface.co/nvidia/Nemotron-3.5-Decision-8B-NVFP4".into(),
        }],
        BreakUiMode::Normal => vec![
            SwarmCatalogRow {
                id: "of-nemotron".into(),
                repo_id: "nvidia/Nemotron-3.5-Decision-8B-NVFP4".into(),
                revision: "9f8e7d6c5b4a".into(),
                size_label: "5.1 GB".into(),
                seeders: 42,
                witness_verified: true,
                health_label: "Available".into(),
                source_url: "https://huggingface.co/nvidia/Nemotron-3.5-Decision-8B-NVFP4".into(),
            },
            SwarmCatalogRow {
                id: "of-qwen4".into(),
                repo_id: "Qwen/Qwen4-35B-A3B".into(),
                revision: "c93e56b88723".into(),
                size_label: "31.8 GB".into(),
                seeders: 128,
                witness_verified: true,
                health_label: "Available".into(),
                source_url: "https://huggingface.co/Qwen/Qwen4-35B-A3B".into(),
            },
            SwarmCatalogRow {
                id: "of-deepseek".into(),
                repo_id: "unsloth/DeepSeek-V4.1-Flash-1214-GGUF".into(),
                revision: "d84dcdef7b15".into(),
                size_label: "250.4 GB".into(),
                seeders: 19,
                witness_verified: true,
                health_label: "Limited peers".into(),
                source_url: "https://huggingface.co/unsloth/DeepSeek-V4.1-Flash-1214-GGUF".into(),
            },
            SwarmCatalogRow {
                id: "of-inkling".into(),
                repo_id: "oracomputing/Inkling-2-Mini-Ora-GGUF".into(),
                revision: "bb3f8842fbaa".into(),
                size_label: "9.1 GB".into(),
                seeders: 64,
                witness_verified: true,
                health_label: "Available".into(),
                source_url: "https://huggingface.co/oracomputing/Inkling-2-Mini-Ora-GGUF".into(),
            },
        ],
        BreakUiMode::WorstCase => vec![
            SwarmCatalogRow {
                id: "of-worst-1".into(),
                repo_id: WORST_REPO_ID.into(),
                revision: "9f8e7d6c5b4a4c3d8e2f1a0b9c8d7e6f9f8e7d6c".into(),
                size_label: "250.4 GB".into(),
                seeders: 999_999,
                witness_verified: true,
                health_label: "Available".into(),
                source_url: WORST_URL.into(),
            },
            SwarmCatalogRow {
                id: "of-worst-2".into(),
                repo_id: format!("mirror/{WORST_LONG_NAME}"),
                revision: "unverified-unsigned".into(),
                size_label: "1.2 TB".into(),
                seeders: 0,
                witness_verified: false,
                health_label: "0 P2P peers · HTTPS WebSeed only".into(),
                source_url: "https://mirror.northwind-industries-holdings.example.test/archive"
                    .into(),
            },
        ],
        BreakUiMode::Huge => (0..1_284usize)
            .map(|i| SwarmCatalogRow {
                id: format!("of-huge-{i:04}"),
                repo_id: format!("openface-community/verified-model-pack-{i:04}-gguf"),
                revision: format!("{i:012x}"),
                size_label: format!("{:.1} GB", 2.4 + (i % 40) as f64 * 0.7),
                seeders: ((i * 17) % 500) as u32 + 1,
                witness_verified: i % 19 != 0,
                health_label: if i % 7 == 0 {
                    "Limited peers".into()
                } else {
                    "Available".into()
                },
                source_url: format!(
                    "https://huggingface.co/openface-community/verified-model-pack-{i:04}-gguf"
                ),
            })
            .collect(),
    }
}

pub(crate) fn rag_hits_for_mode(mode: BreakUiMode) -> Vec<RagHitRow> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![RagHitRow {
            id: "rag-1".into(),
            rel_path: "workshop.md".into(),
            citation: "workshop.md:L1-L8".into(),
            snippet: "Saturday wheel-throwing workshop starts at 2 pm.".into(),
            tags: "#juniper".into(),
        }],
        BreakUiMode::Normal => vec![
            RagHitRow {
                id: "rag-n1".into(),
                rel_path: "juniper-pottery/workshop.md".into(),
                citation: "workshop.md:L1-L12".into(),
                snippet: "Updated workshop time: Saturday at 2 pm. Keep kiln room clear.".into(),
                tags: "#events #schedule".into(),
            },
            RagHitRow {
                id: "rag-n2".into(),
                rel_path: "docs/offline-architecture.md".into(),
                citation: "offline-architecture.md:L42-L68".into(),
                snippet: "All local indexes use owner-only SQLite FTS5 with zero cloud sync."
                    .into(),
                tags: "#architecture #privacy".into(),
            },
            RagHitRow {
                id: "rag-n3".into(),
                rel_path: "notes/quarterly-checklist.md".into(),
                citation: "quarterly-checklist.md:L14-L29".into(),
                snippet: "Export encrypted .cloaklibrary v2 archive before OS upgrades.".into(),
                tags: "#backup".into(),
            },
        ],
        BreakUiMode::WorstCase => vec![
            RagHitRow {
                id: "rag-w1".into(),
                rel_path: format!("archive/2026/{WORST_LONG_NAME}/Q3-final-report-v12-signed.md"),
                citation: "Q3-final-report-v12-signed.md:L1024-L1089".into(),
                snippet: format!(
                    "Contact {WORST_EMAIL} for unbreakable reference URL {WORST_URL}."
                ),
                tags: "#long-tag-without-spaces-for-overflow-verification #diacritics".into(),
            },
            RagHitRow {
                id: "rag-w2".into(),
                rel_path: "a.md".into(),
                citation: "a.md:L1".into(),
                snippet: "Short single-line note.".into(),
                tags: String::new(),
            },
        ],
        BreakUiMode::Huge => (0..1_284usize)
            .map(|i| RagHitRow {
                id: format!("rag-huge-{i:04}"),
                rel_path: format!("knowledge/batch-{:02}/document-{i:04}.md", i % 24),
                citation: format!("document-{i:04}.md:L{}-L{}", (i % 90) + 1, (i % 90) + 18),
                snippet: format!(
                    "Indexed local excerpt #{}: cited directly from approved folder with zero cloud egress.",
                    i + 1
                ),
                tags: format!("#batch-{} #local", i % 24),
            })
            .collect(),
    }
}

pub(crate) fn benchmark_receipts_for_mode(mode: BreakUiMode) -> Vec<BenchmarkReceiptRow> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![BenchmarkReceiptRow {
            id: "rcpt-1".into(),
            model_name: "NVIDIA Nemotron-3.5-Decision-8B-NVFP4".into(),
            suite: "speed-mem-v1".into(),
            headline: "148.2 tok/s · TTFT 118 ms · 6.2 GB peak".into(),
            sha256_short: "sha256:8a4f2c91e0b3".into(),
            submitted: false,
        }],
        BreakUiMode::Normal => vec![
            BenchmarkReceiptRow {
                id: "rcpt-nemotron".into(),
                model_name: "NVIDIA Nemotron-3.5-Decision-8B-NVFP4".into(),
                suite: "tool-call-v1 (12/12 pass)".into(),
                headline: "148.2 tok/s · TTFT 118 ms · 6.2 GB peak".into(),
                sha256_short: "sha256:8a4f2c91e0b3".into(),
                submitted: false,
            },
            BenchmarkReceiptRow {
                id: "rcpt-qwen4".into(),
                model_name: "Qwen4 35B-A3B (Vision · MoE)".into(),
                suite: "speed-mem-v1".into(),
                headline: "94.6 tok/s · TTFT 210 ms · 21.4 GB peak".into(),
                sha256_short: "sha256:c93e56b88723".into(),
                submitted: false,
            },
        ],
        BreakUiMode::WorstCase => vec![BenchmarkReceiptRow {
            id: "rcpt-worst".into(),
            model_name: WORST_REPO_ID.into(),
            suite: "tool-call-v1 · 12/12 strict JSON schema".into(),
            headline: "1,284.5 tok/s · TTFT 9,999 ms · 128.4 GB peak".into(),
            sha256_short: "sha256:9f8e7d6c5b4a4c3d8e2f1a0b9c8d7e6f".into(),
            submitted: true,
        }],
        BreakUiMode::Huge => (0..1_284usize)
            .map(|i| BenchmarkReceiptRow {
                id: format!("rcpt-huge-{i:04}"),
                model_name: format!("Local Benchmark Model #{:04}", i + 1),
                suite: if i % 2 == 0 {
                    "speed-mem-v1".into()
                } else {
                    "tool-call-v1".into()
                },
                headline: format!(
                    "{:.1} tok/s · TTFT {} ms",
                    42.0 + (i % 120) as f64,
                    90 + (i % 300)
                ),
                sha256_short: format!("sha256:{i:012x}"),
                submitted: i % 13 == 0,
            })
            .collect(),
    }
}

pub(crate) fn inbox_items_for_mode(
    live: &[LocalInboxEntry],
    mode: BreakUiMode,
) -> Vec<LocalInboxEntry> {
    match mode {
        BreakUiMode::Normal => live.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => live.iter().take(1).cloned().collect(),
        BreakUiMode::WorstCase => vec![
            LocalInboxEntry {
                id: "inb-w1".into(),
                title: WORST_LONG_NAME.into(),
                preview: format!("Email from {WORST_EMAIL} referencing {WORST_URL}."),
                source_label: "voice_transcript · long-recording-2026-12-16.wav".into(),
                status: "Inbox",
                promoted: false,
            },
            LocalInboxEntry {
                id: "inb-w2".into(),
                title: "Q".into(),
                preview: "Single character title test.".into(),
                source_label: "note".into(),
                status: "Triaged",
                promoted: true,
            },
        ],
        BreakUiMode::Huge => (0..1_284usize)
            .map(|i| LocalInboxEntry {
                id: format!("inb-huge-{i:04}"),
                title: format!("Captured Local Note #{:04}", i + 1),
                preview: "Triage locally or promote into an approved Library folder as Markdown."
                    .into(),
                source_label: if i % 3 == 0 {
                    "voice_transcript".into()
                } else {
                    "note".into()
                },
                status: if i % 4 == 0 { "Triaged" } else { "Inbox" },
                promoted: i % 4 == 0,
            })
            .collect(),
    }
}

pub(crate) fn snapshots_for_mode(live: &[SnapshotRow], mode: BreakUiMode) -> Vec<SnapshotRow> {
    match mode {
        BreakUiMode::Normal => live.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => live.iter().take(1).cloned().collect(),
        BreakUiMode::WorstCase => vec![SnapshotRow {
            id: "snap-worst".into(),
            kind: "Combined",
            label: format!("Pre-upgrade checkpoint for {WORST_LONG_NAME}"),
            sha256_short: "9f8e7d6c5b4a4c3d".into(),
            created_at: "2026-12-16 09:42 UTC".into(),
            bytes: 18_432_990,
        }],
        BreakUiMode::Huge => (0..1_024usize)
            .map(|i| SnapshotRow {
                id: format!("snap-huge-{i:04}"),
                kind: if i % 2 == 0 { "Profile" } else { "Combined" },
                label: format!("Versioned Knowledge Snapshot #{:04}", i + 1),
                sha256_short: format!("{i:016x}"),
                created_at: "2026-12-16 UTC".into(),
                bytes: 4_096 + (i as u64 * 512),
            })
            .collect(),
    }
}

pub(crate) fn media_items_for_mode(mode: BreakUiMode) -> Vec<MediaItemRow> {
    match mode {
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => vec![MediaItemRow {
            id: "med-1".into(),
            filename: "workshop-flyer.png".into(),
            kind: "Image · OCR",
            summary: "Detected text: Saturday Wheel-Throwing Workshop 2 pm".into(),
            size_bytes: 1_840_000,
        }],
        BreakUiMode::Normal => vec![
            MediaItemRow {
                id: "med-n1".into(),
                filename: "workshop-flyer.png".into(),
                kind: "Image · OCR",
                summary: "Detected text: Saturday Wheel-Throwing Workshop 2 pm".into(),
                size_bytes: 1_840_000,
            },
            MediaItemRow {
                id: "med-n2".into(),
                filename: "studio-voice-memo-12-16.m4a".into(),
                kind: "Audio · Transcript",
                summary: "Local transcript: Update homepage schedule before Friday afternoon."
                    .into(),
                size_bytes: 4_120_000,
            },
        ],
        BreakUiMode::WorstCase => vec![MediaItemRow {
            id: "med-w1".into(),
            filename: format!("IMG_20261216_{WORST_LONG_NAME}_final_export_v12.heic"),
            kind: "Image · Vision",
            summary: format!("Local vision caption referencing {WORST_EMAIL} and {WORST_URL}."),
            size_bytes: 1_450_220_000,
        }],
        BreakUiMode::Huge => (0..1_284usize)
            .map(|i| MediaItemRow {
                id: format!("med-huge-{i:04}"),
                filename: format!("local-capture-{i:04}.png"),
                kind: if i % 2 == 0 {
                    "Image · OCR"
                } else {
                    "Audio · Transcript"
                },
                summary: format!(
                    "On-device indexed media entry #{} (zero cloud uploads).",
                    i + 1
                ),
                size_bytes: 512_000 + (i as u64 * 4_096),
            })
            .collect(),
    }
}

pub(crate) fn pqc_report_for_mode(
    live: Option<LocalPqcAuditReport>,
    mode: BreakUiMode,
) -> Option<LocalPqcAuditReport> {
    match mode {
        BreakUiMode::Normal => live,
        BreakUiMode::Empty => None,
        BreakUiMode::One => live.map(|mut r| {
            r.findings.truncate(1);
            r
        }),
        BreakUiMode::WorstCase => Some(LocalPqcAuditReport {
            audited_at: "09:59:59 UTC".into(),
            ssh_dir_scanned: format!("/Users/{WORST_LONG_NAME}/.ssh"),
            zero_egress_verified: true,
            findings: vec![LocalPqcFinding {
                id: "pqc-worst".into(),
                area: "SSH Public Keys · Legacy RSA-2048".into(),
                status: "Review",
                summary: format!(
                    "Legacy key id_rsa_northwind_holdings_production.pub for {WORST_EMAIL} uses classical RSA."
                ),
                remediation: "Generate Ed25519 + enable mlkem768x25519-sha256 in ~/.ssh/config."
                    .into(),
            }],
        }),
        BreakUiMode::Huge => Some(LocalPqcAuditReport {
            audited_at: "09:59:59 UTC".into(),
            ssh_dir_scanned: "~/.ssh".into(),
            zero_egress_verified: true,
            findings: (0..1_024usize)
                .map(|i| LocalPqcFinding {
                    id: format!("pqc-huge-{i:04}"),
                    area: format!("Host Key #{:04}", i + 1),
                    status: if i % 5 == 0 { "Review" } else { "Ready" },
                    summary: format!("Offline known_hosts entry #{:04} verified locally.", i + 1),
                    remediation: "Prefer ssh-ed25519 and hybrid ML-KEM-768 KEX.".into(),
                })
                .collect(),
        }),
    }
}

pub(crate) fn websites_for_mode(
    live: &[(String, String, String)],
    mode: BreakUiMode,
) -> Vec<(String, String, String)> {
    match mode {
        BreakUiMode::Normal => live.to_vec(),
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => live.iter().take(1).cloned().collect(),
        BreakUiMode::WorstCase => vec![
            (
                WORST_URL.into(),
                format!("Offline Capture · {WORST_LONG_NAME}"),
                "Saved offline · 1,284 pages · searchable in Local RAG".into(),
            ),
            (
                "https://a.example/".into(),
                "A".into(),
                "Saved offline · 1 page · searchable".into(),
            ),
        ],
        BreakUiMode::Huge => (0..1_024usize)
            .map(|i| {
                (
                    format!("https://docs.example.org/guide-{i:04}/index.html"),
                    format!("Offline Docs Snapshot #{:04}", i + 1),
                    format!("Saved offline · {} pages · searchable", (i % 60) + 1),
                )
            })
            .collect(),
    }
}

pub(crate) fn apply_packs_break_ui(
    live: Vec<CategorizedOfflinePack>,
    mode: BreakUiMode,
) -> Vec<CategorizedOfflinePack> {
    match mode {
        BreakUiMode::Normal => live,
        BreakUiMode::Empty => Vec::new(),
        BreakUiMode::One => live.into_iter().take(1).collect(),
        BreakUiMode::WorstCase => vec![
            CategorizedOfflinePack {
                id: "worst-pack-local".into(),
                group: OfflinePackGroup::LocalAi,
                name: format!("Offline Reference Pack · {WORST_LONG_NAME}"),
                summary: format!(
                    "Worst-case stress pack for {WORST_EMAIL}: checks wrapped URLs, tier pills, and 320px cards."
                ),
                source_url: WORST_URL.into(),
                installed_files: 1,
                total_files: 12,
                size_label: "48.6 GB".into(),
                requires_tor: false,
                searchable: true,
            },
            CategorizedOfflinePack {
                id: "worst-pack-tor".into(),
                group: OfflinePackGroup::PrivateMoneyTor,
                name: "Private Money Prover Pack (Opt-in · Strict Tor)".into(),
                summary:
                    "Strict Tor-only proving bundle verifying clear separation from Local AI packs."
                        .into(),
                source_url: WORST_URL.into(),
                installed_files: 0,
                total_files: 3,
                size_label: "244 MB".into(),
                requires_tor: true,
                searchable: false,
            },
        ],
        BreakUiMode::Huge => (0..1_024usize)
            .map(|i| {
                let group = OfflinePackGroup::ALL[i % 3];
                CategorizedOfflinePack {
                    id: format!("huge-pack-{i:04}"),
                    group,
                    name: format!("Offline Pack #{:04} ({})", i + 1, group.title()),
                    summary:
                        "Virtualized offline pack stress row verifying smooth 1,000+ row scroll."
                            .into(),
                    source_url: format!(
                        "https://github.com/regents-ai/cloak/releases/tag/pack-{i:04}"
                    ),
                    installed_files: usize::from(i % 7 == 0),
                    total_files: 3,
                    size_label: format!("{} MB", 24 + (i % 400)),
                    requires_tor: group == OfflinePackGroup::PrivateMoneyTor,
                    searchable: group == OfflinePackGroup::LocalAi,
                }
            })
            .collect(),
    }
}
