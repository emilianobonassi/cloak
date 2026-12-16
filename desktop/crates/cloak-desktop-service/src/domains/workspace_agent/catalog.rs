//! Schema-driven Cloak Route & Model Catalog (`PRD §3.2, §4.2, §7.3`) covering built-in Local,
//! External Loopback Server, Antseed local P2P buyer, and all Cloud routes.
//!
//! Resolves canonical provider metadata (`auth_type`, `required_profile`, `tor_support`, `base_url`)
//! from `cloak_core::ProviderRegistry::bundled()` by stable `route_id` (never positional index).

use cloak_core::models::{CatalogModelSpec, DEFAULT_HUGGINGFACE_BASE_URL, load_curated_catalog};
use cloak_core::provider_registry::{
    ProviderAuthType, ProviderDefinition, ProviderRegistry, TorSupportPolicy,
};
use cloak_core::security_profile::SecurityProfile;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteModelDef {
    pub id: &'static str,
    pub display_name: &'static str,
    pub context_k: u32,
    pub input_micro_usd_per_1k: u64,
    pub output_micro_usd_per_1k: u64,
    pub supports_tools: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteCatalogDef {
    pub route_id: &'static str,
    pub provider_group: &'static str,
    pub display_name: &'static str,
    pub privacy_label: &'static str,
    pub destination_host: &'static str,
    pub retention_summary: &'static str,
    pub required_profile: SecurityProfile,
    pub is_cloud: bool,
    pub is_external_loopback: bool,
    pub requires_tor: bool,
    pub supports_tools: bool,
    pub privacy_tags: &'static [&'static str],
    pub models: &'static [RouteModelDef],
}

/// Looks up canonical bundled provider metadata from `cloak-core` by stable `route_id`.
pub fn provider_definition(route_id: &str) -> Option<&'static ProviderDefinition> {
    ProviderRegistry::bundled().get(route_id)
}

impl RouteCatalogDef {
    pub fn effective_required_profile(&self) -> SecurityProfile {
        provider_definition(self.route_id)
            .map(|p| p.required_profile)
            .unwrap_or(self.required_profile)
    }

    pub fn requires_api_key(&self) -> bool {
        provider_definition(self.route_id).is_none_or(|p| p.auth_type != ProviderAuthType::None)
    }

    pub fn blocks_tor(&self) -> bool {
        provider_definition(self.route_id)
            .is_some_and(|p| p.tor_support == TorSupportPolicy::BlockedByProvider)
    }

    pub fn is_allowed(&self, profile: SecurityProfile, offline: bool) -> bool {
        if offline && (self.is_cloud || self.is_external_loopback) {
            return false;
        }
        match (profile, self.effective_required_profile()) {
            (SecurityProfile::LocalOnly, SecurityProfile::LocalOnly) => true,
            (SecurityProfile::LocalOnly, _) => false,
            (SecurityProfile::AnonCloud, SecurityProfile::PrivateCloud) => false,
            _ => true,
        }
    }
}

/// Live built-in / imported local model surfaced in Chat's model picker and default selection.
/// Backed directly by `cloak_core::models::load_curated_catalog(None)`,
/// `scan_all_installed_models(&models_dir, None)`, `imported_local_models`, and
/// `ManagedLlamaRuntime::status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPickerModel {
    pub model_id: String,
    pub manifest_name: String,
    pub display_name: String,
    pub engine: String,
    pub total_bytes: u64,
    pub context_tokens: u32,
    pub installed: bool,
    pub runnable_on_host: bool,
    pub running: bool,
    pub imported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingModelRecommendation {
    pub model_id: String,
    pub display_name: String,
    pub quant_label: String,
    pub size_bytes: u64,
    pub available_disk_bytes: u64,
    pub download_url: String,
    pub sha256_prefix: String,
    pub alternative_models: Vec<String>,
    pub offline_blocked_reason: &'static str,
}

const RECOMMENDED_CURATED_IDS: &[&str] =
    &["qwen3-4b", "smollm2-360m-instruct", "qwen4-35b-a3b-ud-q3"];

/// Cached embedded curated model catalog (`load_curated_catalog(None)` parses static manifests,
/// so parsing once per process eliminates repeated JSON parsing on UI/service calls).
pub(crate) fn curated_catalog() -> &'static [CatalogModelSpec] {
    static CATALOG: OnceLock<Vec<CatalogModelSpec>> = OnceLock::new();
    CATALOG.get_or_init(|| load_curated_catalog(None).unwrap_or_default())
}

fn find_spec<'a>(catalog: &'a [CatalogModelSpec], id: &str) -> Option<&'a CatalogModelSpec> {
    catalog.iter().find(|m| m.id == id || m.manifest_name == id)
}

impl MissingModelRecommendation {
    pub fn tested_default(available_disk_bytes: u64) -> Self {
        let catalog = curated_catalog();
        let qwen3_4b = find_spec(catalog, "qwen3-4b");
        let smol = find_spec(catalog, "smollm2-360m-instruct");
        let primary = if available_disk_bytes > 0
            && qwen3_4b.is_some_and(|s| available_disk_bytes < s.total_bytes)
        {
            smol.or(qwen3_4b)
        } else {
            qwen3_4b.or(smol)
        }
        .or_else(|| catalog.iter().find(|m| m.is_gguf))
        .or_else(|| catalog.first());

        let offline_blocked_reason = concat!(
            "Offline mode is active — downloads are blocked. ",
            "Import a local GGUF or MLX folder from disk instead."
        );

        let Some(spec) = primary else {
            return Self {
                model_id: "qwen3-4b".into(),
                display_name: "Qwen3 4B".into(),
                quant_label: "GGUF · llama.cpp".into(),
                size_bytes: 2_497_280_256,
                available_disk_bytes,
                download_url: concat!(
                    "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/",
                    "bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf"
                )
                .into(),
                sha256_prefix: "sha256:7485fe6f...verified".into(),
                alternative_models: vec![
                    "SmolLM2 360M Instruct (smollm2-360m-instruct)".into(),
                    "Qwen4 35B-A3B (Vision · MoE) (qwen4-35b-a3b-ud-q3)".into(),
                ],
                offline_blocked_reason,
            };
        };

        let weights_file = spec
            .files
            .iter()
            .find(|f| f.is_weights_gguf())
            .or_else(|| spec.files.first());
        let download_url = weights_file
            .map(|f| f.download_url(DEFAULT_HUGGINGFACE_BASE_URL))
            .unwrap_or_else(|| {
                format!(
                    "{}/{}/tree/{}",
                    DEFAULT_HUGGINGFACE_BASE_URL, spec.repo, spec.revision
                )
            });
        let sha256_prefix = weights_file
            .map(|f| {
                let prefix = &f.sha256[..8.min(f.sha256.len())];
                format!("sha256:{prefix}...verified")
            })
            .unwrap_or_else(|| "Pinned SHA-256 verified".into());
        let quant_label = if spec.is_gguf {
            format!("GGUF · {} · Pinned SHA-256", spec.engine)
        } else {
            format!("{} · Pinned SHA-256", spec.engine)
        };
        let alternative_models = RECOMMENDED_CURATED_IDS
            .iter()
            .filter(|&&cid| cid != spec.id)
            .filter_map(|&cid| find_spec(catalog, cid))
            .map(|alt| format!("{} ({})", alt.display_name, alt.id))
            .collect();

        Self {
            model_id: spec.id.clone(),
            display_name: spec.display_name.clone(),
            quant_label,
            size_bytes: spec.total_bytes,
            available_disk_bytes,
            download_url,
            sha256_prefix,
            alternative_models,
            offline_blocked_reason,
        }
    }
}

const fn m(
    id: &'static str,
    display_name: &'static str,
    context_k: u32,
    input_micro_usd_per_1k: u64,
    output_micro_usd_per_1k: u64,
    supports_tools: bool,
) -> RouteModelDef {
    RouteModelDef {
        id,
        display_name,
        context_k,
        input_micro_usd_per_1k,
        output_micro_usd_per_1k,
        supports_tools,
    }
}

const fn cloud_route(
    id_group: (&'static str, &'static str),
    display_name: &'static str,
    privacy_label: &'static str,
    destination_host: &'static str,
    retention_summary: &'static str,
    privacy_tags: &'static [&'static str],
    models: &'static [RouteModelDef],
) -> RouteCatalogDef {
    RouteCatalogDef {
        route_id: id_group.0,
        provider_group: id_group.1,
        display_name,
        privacy_label,
        destination_host,
        retention_summary,
        required_profile: SecurityProfile::PrivateCloud,
        is_cloud: true,
        is_external_loopback: false,
        requires_tor: false,
        supports_tools: true,
        privacy_tags,
        models,
    }
}

pub const ROUTE_CATALOG: &[RouteCatalogDef] = &[
    RouteCatalogDef {
        route_id: "local",
        provider_group: "Local",
        display_name: "On this device (Built-in)",
        privacy_label: "On this device",
        destination_host: "This computer (built-in engine)",
        retention_summary: "Nothing leaves your computer.",
        required_profile: SecurityProfile::LocalOnly,
        is_cloud: false,
        is_external_loopback: false,
        requires_tor: false,
        supports_tools: true,
        privacy_tags: &["On this device"],
        // Built-in local models are projected live on `WorkspaceAgentSnapshot.local_models`
        // directly from `cloak_core::models` + disk scans + `imported_local_models`.
        models: &[],
    },
    RouteCatalogDef {
        route_id: "external_local",
        provider_group: "Local",
        display_name: "External Local Server (127.0.0.1)",
        privacy_label: "Loopback server",
        destination_host: "http://127.0.0.1 (external server — may forward)",
        retention_summary: "Controlled by your external loopback server (Ollama / LM Studio / vLLM).",
        required_profile: SecurityProfile::LocalOnly,
        is_cloud: false,
        is_external_loopback: true,
        requires_tor: false,
        supports_tools: true,
        privacy_tags: &["Loopback"],
        models: &[m(
            "ollama:qwen3:8b",
            "Ollama · qwen3:8b (127.0.0.1:11434)",
            32,
            0,
            0,
            true,
        )],
    },
    RouteCatalogDef {
        required_profile: SecurityProfile::AnonCloud,
        requires_tor: true,
        ..cloud_route(
            ("zkapi", "Anonymous Cloud"),
            "zkAPI (Unlinkable · Tor)",
            "Anonymous cloud",
            "zkapi.regents.sh (via Tor)",
            "Unlinkable one-time ZK tickets over Tor; upstream host retention varies.",
            &["Unlinkable", "Anon Net"],
            &[m(
                "zkapi:qwen3-235b",
                "Qwen3 235B (zkAPI)",
                128,
                450,
                1_800,
                true,
            )],
        )
    },
    cloud_route(
        ("blackthorn", "Private Cloud"),
        "Blackthorn",
        "Private cloud · E2EE",
        "api.blackthorn.ai",
        "Confidential enclave inference with zero-retention policy.",
        &["E2EE", "Attested", "ZDR"],
        &[m(
            "blackthorn:bt-coder-32b",
            "Blackthorn Coder 32B",
            128,
            400,
            1_200,
            true,
        )],
    ),
    cloud_route(
        ("near", "Private Cloud"),
        "NEAR AI (TEE · E2EE v4)",
        "Hardware TEE · E2EE",
        "cloud-api.near.ai",
        "Whole-body E2EE v4 to attested Intel TDX/GPU enclave; ZDR contract.",
        &["E2EE", "Attested", "ZDR"],
        &[
            m(
                "near:deepseek-v3.1",
                "DeepSeek V3.1 (NEAR TEE)",
                128,
                400,
                1_250,
                true,
            ),
            m(
                "near:glm-5.3-flash",
                "GLM 5.3 Flash (NEAR TEE)",
                128,
                200,
                600,
                true,
            ),
        ],
    ),
    cloud_route(
        ("venice", "Private Cloud"),
        "Venice (Private ZDR)",
        "Private ZDR",
        "api.venice.ai",
        "Contractual zero retention; Venice proxy sees plaintext over TLS.",
        &["ZDR"],
        &[m(
            "venice:llama-3.3-70b",
            "Llama 3.3 70B (Venice Private)",
            128,
            350,
            1_100,
            true,
        )],
    ),
    cloud_route(
        ("phala", "Private Cloud"),
        "Phala (Verified TEE)",
        "Verified TEE · ZDR",
        "inference.phala.com",
        "Gateway hardware verified locally + signed receipts; ZDR requested.",
        &["Attested", "ZDR"],
        &[m(
            "phala:deepseek-v3.2",
            "DeepSeek V3.2 (Phala TEE)",
            128,
            350,
            1_100,
            true,
        )],
    ),
    cloud_route(
        ("pearl", "Private Cloud"),
        "Pearl Inference Platform",
        "Prepaid Cloud (US/EU)",
        "inference.pearlresearch.ai",
        "Prepaid USD balance; supports strict Enterprise EU host pinning.",
        &["Standard"],
        &[m(
            "pearl:qwen3-coder-480b",
            "Qwen3 Coder 480B (Pearl)",
            128,
            450,
            1_500,
            true,
        )],
    ),
    cloud_route(
        ("malibu", "Private Cloud"),
        "Malibu (Apple Silicon Pool)",
        "Apple Silicon Pool",
        "api.malibu.tech",
        "1M free tokens/day on GLM 5.3 Flash; serving hosts read plaintext.",
        &["Standard"],
        &[m(
            "malibu:glm-5.3-flash-uncensored",
            "GLM 5.3 Flash Uncensored (Malibu)",
            128,
            0,
            0,
            true,
        )],
    ),
    cloud_route(
        ("gray", "Private Cloud"),
        "MegaETH Gray.ai",
        "Intel TDX Gateway (gCREDIT)",
        "api.gray.ai",
        "Zero-retention Intel TDX gateway settled in MegaETH gCREDIT; upstream hosts see plaintext.",
        &["Standard"],
        &[
            m(
                "gray:deepseek/deepseek-v4.1-flash",
                "DeepSeek V4.1 Flash (Gray.ai)",
                128,
                173,
                693,
                true,
            ),
            m(
                "gray:anthropic/claude-sonnet-5.5",
                "Claude Sonnet 5.5 (Gray.ai)",
                1000,
                3_150,
                15_750,
                true,
            ),
            m(
                "gray:anthropic/claude-opus-5.5",
                "Claude Opus 5.5 (Gray.ai)",
                1000,
                5_250,
                26_250,
                true,
            ),
            m(
                "gray:openai/gpt-6.3-astra",
                "GPT-6.3 Astra (Gray.ai)",
                1000,
                2_625,
                15_750,
                true,
            ),
        ],
    ),
    RouteCatalogDef {
        is_external_loopback: true,
        ..cloud_route(
            ("antseed", "Private Cloud"),
            "Antseed (P2P Buyer)",
            "Antseed P2P (127.0.0.1:8377)",
            "http://127.0.0.1:8377/v1",
            "Local Antseed P2P buyer proxy; forwards plaintext to remote P2P peers (no API key).",
            &["Standard", "Loopback"],
            &[m(
                "antseed:qwen3-32b",
                "Antseed P2P Peer (127.0.0.1:8377)",
                128,
                0,
                0,
                true,
            )],
        )
    },
    cloud_route(
        ("surplus", "Private Cloud"),
        "Surplus (:zdr x402)",
        "Zero Retention",
        "api.surplusintelligence.ai",
        "Strict /zdr route with x-si-require: data.zdr.",
        &["ZDR"],
        &[m(
            "surplus:claude-sonnet-4.5:zdr",
            "Claude Sonnet 4.5 (:zdr)",
            200,
            3_000,
            15_000,
            true,
        )],
    ),
    cloud_route(
        ("tempo", "Private Cloud"),
        "Boundless (Tempo MPP)",
        "Accountless Wallet",
        "api.boundless.computer",
        "Accountless pay-per-prompt in USDC.e; wallet remains linkable.",
        &["Standard"],
        &[m(
            "tempo:qwen3-235b",
            "Qwen3 235B (Boundless)",
            128,
            450,
            1_800,
            true,
        )],
    ),
    cloud_route(
        ("prime_inference", "Private Cloud"),
        "Prime Inference",
        "Standard Cloud",
        "api.pinference.ai",
        "Prime Hosted / Prime Gateway; Cloak local spend cap enforced.",
        &["Standard"],
        &[m(
            "prime_inference:qwen/qwen3-235b-a22b",
            "Qwen3 235B A22B (Prime Hosted)",
            131,
            450,
            1_800,
            true,
        )],
    ),
    cloud_route(
        ("openrouter", "Private Cloud"),
        "OpenRouter",
        "Routed Gateway",
        "openrouter.ai",
        "Supports ZDR pinning (allow_fallbacks: false); check account settings.",
        &["ZDR", "Standard"],
        &[m(
            "openrouter:anthropic/claude-sonnet-4.5",
            "Claude Sonnet 4.5 (OpenRouter)",
            200,
            3_000,
            15_000,
            true,
        )],
    ),
    cloud_route(
        ("engy", "Private Cloud"),
        "Engy (SN53 · Certified ZDR)",
        "Certified ZDR",
        "api.engy.ai",
        "Certified ZDR (strict 503 if unavailable) + TOPLOC math proof.",
        &["ZDR"],
        &[m(
            "engy:deepseek-ai/DeepSeek-V3",
            "DeepSeek V3 (Engy SN53)",
            131,
            300,
            900,
            true,
        )],
    ),
    cloud_route(
        ("deepinfra", "Private Cloud"),
        "DeepInfra",
        "Direct API",
        "api.deepinfra.com",
        "Direct hosted models document ZDR with third-party exceptions.",
        &["Standard"],
        &[m(
            "deepinfra:Qwen/Qwen3-235B-A22B",
            "Qwen3 235B A22B (DeepInfra)",
            131,
            250,
            950,
            true,
        )],
    ),
    cloud_route(
        ("akashml", "Private Cloud"),
        "AkashML",
        "Direct API",
        "api.akashml.com",
        "Transient inputs with up to 30-day error-log retention exception.",
        &["Standard"],
        &[m(
            "akashml:meta-llama/Llama-3.3-70B-Instruct",
            "Llama 3.3 70B (AkashML)",
            131,
            200,
            600,
            true,
        )],
    ),
    cloud_route(
        ("chutes", "Private Cloud"),
        "Chutes (SN64)",
        "Standard HTTPS",
        "llm.chutes.ai",
        "Standard HTTPS active; gateway sees routing & billing metadata.",
        &["Standard"],
        &[m(
            "chutes:deepseek-ai/DeepSeek-R1-TEE",
            "DeepSeek R1 TEE (Chutes)",
            131,
            500,
            2_000,
            true,
        )],
    ),
    RouteCatalogDef {
        supports_tools: false,
        ..cloud_route(
            ("orbio_incognito", "Orbio"),
            "Orbio Incognito (TEE)",
            "Attested TEE · E2EE",
            "api.orbio.so",
            "Encrypted to attested enclave; text-only (tools unsupported).",
            &["E2EE", "Attested", "ZDR"],
            &[m(
                "orbio_incognito:phala/deepseek/deepseek-v3.2",
                "DeepSeek V3.2 (Orbio TEE)",
                131,
                350,
                1_100,
                false,
            )],
        )
    },
    cloud_route(
        ("orbio_gateway", "Orbio"),
        "Orbio Gateway (737 Models)",
        "Standard Gateway",
        "api.orbio.so",
        "Standard OAuth gateway over TLS; gateway & host see plaintext.",
        &["Standard"],
        &[m(
            "orbio_gateway:anthropic/claude-sonnet-4.5",
            "Claude Sonnet 4.5 (Orbio Gateway)",
            200,
            3_000,
            15_000,
            true,
        )],
    ),
    cloud_route(
        ("opengradient_private", "OpenGradient"),
        "OpenGradient Private (OHTTP)",
        "Confidential OHTTP",
        "chat-api.memchat.io",
        "OHTTP hides client IP from enclave; upstream commercial host sees plaintext.",
        &["Anon Net"],
        &[m(
            "opengradient_private:anthropic/claude-haiku-4-5",
            "Claude Haiku 4.5 (OG OHTTP)",
            200,
            1_000,
            5_000,
            true,
        )],
    ),
    cloud_route(
        ("opengradient_verified", "OpenGradient"),
        "OpenGradient Verified ($OPG x402)",
        "Signature Verified · x402",
        "ogevmdevnet.opengradient.ai",
        "Pinned TLS + RSA-PSS verification over Base $OPG x402.",
        &["Standard"],
        &[m(
            "opengradient_verified:anthropic/claude-haiku-4-5",
            "Claude Haiku 4.5 (OG $OPG)",
            200,
            1_000,
            5_000,
            true,
        )],
    ),
];

/// Resolves a route strictly by stable `route_id` (falling back to `"local"` by ID, never index).
pub fn route_by_id(route_id: &str) -> &'static RouteCatalogDef {
    ROUTE_CATALOG
        .iter()
        .find(|r| r.route_id == route_id)
        .or_else(|| ROUTE_CATALOG.iter().find(|r| r.route_id == "local"))
        .expect("local route present in ROUTE_CATALOG")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::workspace_agent::runtime::map_route_to_door;
    use cloak_core::DoorRoute;

    #[test]
    fn gray_ai_is_registered_in_route_catalog_and_door_mapping() {
        let gray = route_by_id("gray");
        assert_eq!(gray.route_id, "gray");
        assert_eq!(gray.destination_host, "api.gray.ai");
        assert!(gray.models.len() >= 4);
        assert!(gray.is_allowed(SecurityProfile::PrivateCloud, false));
        assert!(!gray.is_allowed(SecurityProfile::AnonCloud, false));
        assert!(!gray.is_allowed(SecurityProfile::LocalOnly, false));
        assert_eq!(map_route_to_door("gray"), Some(DoorRoute::Gray));
    }
}
