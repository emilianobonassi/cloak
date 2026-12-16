//! Schema-driven catalog for Cloud & Credits (Overview, 18 provider groups incl. Antseed &
//! Arcium Blackthorn GPU-CC, and Activity). Every route resolves strictly by stable `route_id`
//! from `ProviderRegistry::bundled()` — missing routes NEVER silently substitute another provider.

use super::state::{OpenGradientTab, OrbioModeTab};
use cloak_core::hyperv_guest::zkapi_supported_on_platform;
use cloak_core::provider_catalog::{CatalogModelEntry, CatalogPricing, SignedCatalog};
use cloak_core::provider_registry::{
    AccountLinkage, CancellationSemantics, CloudPrivacyTag, DiscoveryMode, EndpointCapabilities,
    EvaluatedPrivacyTaxonomy, EvaluatedProviderMode, EvaluatedProviderTaxonomy, ExecutionLocation,
    PaymentVisibility, PlaintextAccess, PlatformSupport, PrivacyFactMatrix, PrivacyTagMeta,
    ProtocolFamily, ProviderAuthType, ProviderDefinition, ProviderRegistry, RetentionPolicyKind,
    RetentionPolicyRecord, RuntimePrivacyContext, TorSupportPolicy, VerificationStatus,
};
use cloak_core::security_profile::{PlatformKind, SecurityProfile};
use cloak_core::trust_bundle::sha256_hex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CloudTab {
    Overview,
    Provider(CloudProviderKey),
    Activity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CloudProviderKey {
    Zkapi,
    Near,
    Phala,
    Orbio,
    OpenGradient,
    Venice,
    Surplus,
    Pearl,
    Boundless,
    PrimeInference,
    OpenRouter,
    Engy,
    DeepInfra,
    AkashMl,
    Malibu,
    Antseed,
    Chutes,
    Blackthorn,
}

const PROVIDER_META: &[(&str, &str, &str)] = &[
    (
        "zkapi",
        "zkAPI",
        "Unlinkable one-time ETH tickets over Tor via macOS Sealed VM.",
    ),
    (
        "near",
        "NEAR AI",
        "Whole-body E2EE v4 with hardware TDX/GPU attestation & Ed25519 receipts.",
    ),
    (
        "phala",
        "Phala",
        "Hardware-attested ACI gateway with signed per-reply receipts & ZDR.",
    ),
    (
        "orbio",
        "Orbio",
        "Rotating OAuth PKCE serving Attested Incognito TEE & 737-Model Gateway.",
    ),
    (
        "opengradient",
        "OpenGradient",
        "Oblivious HTTP relay (OHTTP) & Base $OPG Permit2 x402 with RSA-PSS.",
    ),
    (
        "venice",
        "Venice",
        "Venice Account DIEM/USD credits or Base USDC x402 with contract ZDR.",
    ),
    (
        "surplus",
        "Surplus",
        "Base USDC Permit2 x402 & strict :zdr multi-provider inference router.",
    ),
    (
        "pearl",
        "Pearl",
        "Global, Enterprise EU, or validated custom HTTPS with durable daily caps.",
    ),
    (
        "tempo",
        "Boundless",
        "Accountless Tempo MPP channels settled in USDC.e (Chain 4217).",
    ),
    (
        "prime_inference",
        "Prime",
        "Direct Prime Hosted models and optional Prime Gateway routing.",
    ),
    (
        "openrouter",
        "OpenRouter",
        "Multi-model router with OAuth PKCE & pinned ZDR (no fallbacks).",
    ),
    (
        "engy",
        "Engy (SN53)",
        "Bittensor SN53 direct API with Certified ZDR (HTTP 503) & region pinning.",
    ),
    (
        "deepinfra",
        "DeepInfra",
        "Direct open-model API with transparent third-party retention notice.",
    ),
    (
        "akashml",
        "AkashML",
        "Managed AkashML credits with honest 30-day error-log notice.",
    ),
    (
        "malibu",
        "Malibu",
        "Apple Silicon MLX inference pool with coding-agent routing.",
    ),
    (
        "antseed",
        "Antseed",
        "Local P2P buyer proxy (127.0.0.1:8377/v1, auth: none) over clearnet serving peers.",
    ),
    (
        "chutes",
        "Chutes (SN64)",
        "Bittensor SN64 Standard HTTPS; ML-KEM-768 E2EE stops cleanly until wired.",
    ),
    (
        "blackthorn",
        "Blackthorn",
        "GPU-only NVIDIA H100/B300 CC sealed by 3-party Arcium Ed25519 MPC.",
    ),
];

impl CloudProviderKey {
    pub const ALL: &'static [Self] = &[
        Self::Zkapi,
        Self::Near,
        Self::Phala,
        Self::Orbio,
        Self::OpenGradient,
        Self::Venice,
        Self::Surplus,
        Self::Pearl,
        Self::Boundless,
        Self::PrimeInference,
        Self::OpenRouter,
        Self::Engy,
        Self::DeepInfra,
        Self::AkashMl,
        Self::Malibu,
        Self::Antseed,
        Self::Chutes,
        Self::Blackthorn,
    ];

    pub const fn id(self) -> &'static str {
        PROVIDER_META[self as usize].0
    }
    pub const fn short_label(self) -> &'static str {
        PROVIDER_META[self as usize].1
    }
    pub const fn catalog_ids(self) -> &'static [&'static str] {
        match self {
            Self::Orbio => &["orbio_incognito", "orbio_gateway"],
            Self::OpenGradient => &["opengradient_private", "opengradient_verified"],
            _ => std::slice::from_ref(&PROVIDER_META[self as usize].0),
        }
    }
    pub const fn subtitle(self) -> &'static str {
        PROVIDER_META[self as usize].2
    }

    /// Stable active catalog `route_id` for this provider group (never positional indexing).
    pub const fn active_route_id(self, orbio: OrbioModeTab, og: OpenGradientTab) -> &'static str {
        match self {
            Self::Orbio => match orbio {
                OrbioModeTab::Incognito => "orbio_incognito",
                OrbioModeTab::Gateway => "orbio_gateway",
            },
            Self::OpenGradient => match og {
                OpenGradientTab::PrivateOhttp => "opengradient_private",
                OpenGradientTab::VerifiedX402 => "opengradient_verified",
            },
            _ => self.catalog_ids()[0],
        }
    }
}

#[derive(Debug, Clone)]
pub struct CloudProviderSchema {
    pub key: CloudProviderKey,
    pub display_name: String,
    pub subtitle: &'static str,
    pub route_defs: Vec<ProviderDefinition>,
    pub modes: Vec<EvaluatedProviderMode>,
    pub models: Vec<CatalogModelEntry>,
    pub platform_supported: bool,
    pub platform_note: Option<String>,
}

impl CloudProviderSchema {
    /// Resolves a route strictly by stable `route_id` — NEVER substitutes another provider.
    pub fn route_def_by_id(&self, route_id: &str) -> Option<&ProviderDefinition> {
        self.route_defs.iter().find(|d| d.id == route_id)
    }
}

pub const BLACKTHORN_PINNED_MPC_PARTIES: [&str; 3] = [
    "1b883e5e7630dbdaadf98b3e8af085b361fcdb9536be60766c483650e2fad6e1",
    "3949a1c05ed361a648c28efa0e8d09584e413f25daa4589699a869dffeb7d58e",
    "78f340eb309ceeac89bfadf8ba7395f944b99696c4da65df0fffcf3b110c1c3b",
];

pub const BLACKTHORN_EXPECTED_POLICY_SHA256: &str =
    "538eff8bc0ee572ee6859d37326a46335cbd06bbc435afdfecee316e24f9f14d";

pub const BLACKTHORN_LIVE_POLICY: &str = concat!(
    "root=3c6b2801eb8488ae97eb574d35e075b74880398a01762e926ffb68ebc80badd707839f00a9e8d19a83098fa49416d364\n",
    "reveal=Lce01_h2d_user\naaaa19000:aaaa19400=program\naaaac0000:aaac02000=program\n",
    "aaac02000:aaac20000=data\naaac20000:aaac22000=bulk-gpfifo:1\naaac22000:aaac22080=data\n",
    "aaac22080:aaac22090=userd:aaac20000\naaac22090:aaad01000=data\naaaa00000:aaaa00040=data\n",
    "aaaa10000:aaaa10010=program\naaaa18080:aaaa18090=program\naaaa1c000:aaaa1c010=bulk-sem:1\n",
    "aaac04000:aaac05008=src:0\naaac08000:aaac09008=src:0\naaae00000:aaae01000=push:0\n",
    "aaae10000:aaae20000=bulk-push:1\nbbbb1b000:bbbb1b010=data\n4000000000:4dcd000000=bulk:1\n",
    "bbbb1a000:bbbb1a010=data\nsecret=aaac02000:48:9:32:blackthorn-app-key-v1\nmeasurements\n",
    "program=aaaac0000:abc7e09606d46b0bc0977e311dde60a163289d34eb17385ebccd79b4be45960c\n",
    "program=aaab00000:e34676fa0ea15e3c18744d14354424f6f727740eb2d4cbab302e7827e2b933ad\n",
    "program=aaab40000:f162944772b0d25c1be8afb7fb404324d57ed2c8d3709e4f4ad3c4b6719a2d46\n",
    "program=aaab80000:d2c528d5452b5f97ef74e8d6ab03e016b3e35b12dd5209106a0ca08b5497f25b\n",
    "program=aaabc0000:c048621432c5133133c63c3a310bfd08c63ef559dff1777659f0c43edba21cfd\n",
    "program=aaac00000:d2de4b2774ffb3c24da14d1c7f0eb6c2b0800e93aafa792294942982cc76d990\n",
    "program=aaac00800:5fb2933335fa1d261a68d83cd865444111235044cd61ae9a20d368993daf7827\n",
    "program=aaac01000:c85525462fdcf30a2c18d6f4b92923000974355c2477f59594d2c205a1d25add\n",
    "program=aaac01800:d8b2fe2092e32df94f2ca4109353d9054803f53d8b2b944d4c49648aad42662b\n",
    "launch=aaaa19000:e625388688f771daf8c72dd8db7ed9ed9051f91482ab0dad2d478912f48ac894\n",
    "launch=aaaa10000:dec198662d252e250a8cefcb290369dc9ac4e831dc2e5ebf4b79c906b7af0d40\n",
    "launch=aaaa18080:b342c83d7060c5852f741e8e009d375103df2e1f7c76fbc512e575cd86d7b03d\n",
    "model=3692f52c127d8f4cfc768525f6bb5cba10eebfb20e3e2f75452388b98a3d6243\n",
);

pub fn compute_blackthorn_policy_sha256(policy_txt: &[u8]) -> String {
    let mut buf = Vec::with_capacity(23 + policy_txt.len());
    buf.extend_from_slice(b"bllm gateway policy v1\0");
    buf.extend_from_slice(policy_txt);
    sha256_hex(&buf)
}

pub fn is_cloud_tab_allowed(tab: CloudTab, profile: SecurityProfile, offline: bool) -> bool {
    if offline || profile == SecurityProfile::LocalOnly {
        return false;
    }
    match tab {
        CloudTab::Overview | CloudTab::Activity => true,
        CloudTab::Provider(key) => {
            profile == SecurityProfile::PrivateCloud
                || (profile == SecurityProfile::AnonCloud && key == CloudProviderKey::Zkapi)
        }
    }
}

pub fn visible_cloud_tabs(profile: SecurityProfile, offline: bool) -> Vec<CloudTab> {
    if offline || profile == SecurityProfile::LocalOnly {
        return Vec::new();
    }
    let mut tabs = vec![CloudTab::Overview];
    tabs.extend(
        CloudProviderKey::ALL
            .iter()
            .copied()
            .filter(|&k| is_cloud_tab_allowed(CloudTab::Provider(k), profile, offline))
            .map(CloudTab::Provider),
    );
    tabs.push(CloudTab::Activity);
    tabs
}

pub fn evaluate_full_taxonomy(
    ctx: &RuntimePrivacyContext,
    blackthorn_tor: bool,
) -> EvaluatedPrivacyTaxonomy {
    let mut eval = ProviderRegistry::bundled().evaluate_taxonomy(ctx);
    if !eval.providers.iter().any(|p| p.provider_id == "blackthorn") {
        let runnable = !blackthorn_tor || ctx.tor_running;
        let mut tags = if runnable {
            vec![CloudPrivacyTag::E2ee, CloudPrivacyTag::Attested]
        } else {
            Vec::new()
        };
        if runnable && blackthorn_tor && ctx.tor_running {
            tags.push(CloudPrivacyTag::AnonNet);
        }
        eval.providers.push(EvaluatedProviderTaxonomy {
            provider_id: "blackthorn".into(),
            modes: vec![EvaluatedProviderMode {
                id: "gpu-mpc-e2ee".into(),
                label: "GPU-Only CC + 3-Party MPC".into(),
                runnable,
                enforced_tags: tags,
                upstream_tags: Vec::new(),
                non_privacy_badge: Some("No CPU TEE · Sigstore Rekor".into()),
                caveat: Some(
                    concat!(
                        "Removes CPU TEEs from the trust chain: prompts seal via AES-256-GCM on ",
                        "device by blackthorn serve (127.0.0.1:8000) to NVIDIA H100/B300 GPU CC ",
                        "memory while 3 Arcium MPC parties hold SPDM key shares. API key remains ",
                        "account-linked."
                    )
                    .into(),
                ),
            }],
        });
    }
    eval
}

/// Builds all 18 provider schemas from `ProviderRegistry::bundled()` + `SignedCatalog::bundled()`
/// with ZERO silent Blackthorn substitution when a route is absent.
pub fn build_provider_schemas(
    ctx: &RuntimePrivacyContext,
    blackthorn_tor: bool,
) -> Vec<CloudProviderSchema> {
    let (reg, catalog) = (ProviderRegistry::bundled(), SignedCatalog::bundled());
    let (tax, platform) = (
        evaluate_full_taxonomy(ctx, blackthorn_tor),
        PlatformKind::current(),
    );
    CloudProviderKey::ALL
        .iter()
        .map(|&key| {
            if key == CloudProviderKey::Blackthorn {
                return build_blackthorn_schema(&tax);
            }
            let cids = key.catalog_ids();
            let route_defs: Vec<_> = cids.iter().filter_map(|c| reg.get(c).cloned()).collect();
            let modes = tax
                .providers
                .iter()
                .filter(|p| p.provider_id == key.id() || cids.contains(&p.provider_id.as_str()))
                .flat_map(|p| p.modes.iter().cloned())
                .collect();
            let models = catalog
                .models
                .iter()
                .filter(|m| cids.iter().any(|c| m.provider_id == *c))
                .cloned()
                .collect();
            let supported = if route_defs.is_empty() {
                false
            } else if key == CloudProviderKey::Zkapi {
                zkapi_supported_on_platform(platform)
            } else {
                route_defs
                    .iter()
                    .any(|d| d.supported_platforms.supports(platform))
            };
            let note = if route_defs.is_empty() {
                Some(format!(
                    "Provider route '{}' is unavailable in the bundled registry.",
                    key.id()
                ))
            } else if key == CloudProviderKey::Zkapi {
                Some(if supported {
                    "macOS Sealed VM ready · Tor circuit required before dispatch.".into()
                } else {
                    concat!(
                        "zkAPI Sealed VM currently requires macOS Apple Silicon (Windows Hyper-V ",
                        "/ Linux KVM execution parity tracked separately)."
                    )
                    .into()
                })
            } else {
                None
            };
            let display_name = match key {
                CloudProviderKey::Orbio => "Orbio (Incognito + Gateway)".into(),
                CloudProviderKey::OpenGradient => "OpenGradient (OHTTP + $OPG x402)".into(),
                _ => route_defs
                    .first()
                    .map(|d| d.display_name.clone())
                    .unwrap_or_else(|| key.short_label().to_owned()),
            };
            CloudProviderSchema {
                key,
                display_name,
                subtitle: key.subtitle(),
                route_defs,
                modes,
                models,
                platform_supported: supported,
                platform_note: note,
            }
        })
        .collect()
}

fn build_blackthorn_schema(tax: &EvaluatedPrivacyTaxonomy) -> CloudProviderSchema {
    let modes = tax
        .providers
        .iter()
        .find(|p| p.provider_id == "blackthorn")
        .map(|p| p.modes.clone())
        .unwrap_or_default();
    let models = [
        (
            "qwen4-35b-a3b-bllm",
            "Qwen4-35B-A3B Abliterated, FP8-Dense + MTP",
            true,
            0.40,
            1.20,
            0.10,
        ),
        (
            "qwen3.8-27b-bllm",
            "Qwen 3.8 27B Abliterated (Blackthorn GPU-CC)",
            false,
            0.30,
            0.90,
            0.08,
        ),
    ]
    .into_iter()
    .map(|(id, name, reasoning, i, o, c)| CatalogModelEntry {
        stable_id: format!("blackthorn:{id}"),
        upstream_model_id: id.into(),
        provider_id: "blackthorn".into(),
        serving_provider: "arcium_blackthorn_gpu_cc".into(),
        gateway: None,
        host_class: Some("nvidia_gpu_cc_mpc".into()),
        display_name: name.into(),
        context_window: 262_144,
        max_output: 4_096,
        modalities: vec!["text".into()],
        tools: true,
        reasoning,
        pricing: Some(CatalogPricing {
            input_usd_per_mtok: Some(i),
            output_usd_per_mtok: Some(o),
            cached_input_usd_per_mtok: Some(c),
        }),
    })
    .collect();
    CloudProviderSchema {
        key: CloudProviderKey::Blackthorn,
        display_name: "Arcium Blackthorn".into(),
        subtitle: CloudProviderKey::Blackthorn.subtitle(),
        route_defs: vec![blackthorn_definition()],
        modes,
        models,
        platform_supported: true,
        platform_note: Some(
            "Local loopback bridge blackthorn serve (127.0.0.1:8000) · No CPU TEE in trust chain."
                .into(),
        ),
    }
}

fn blackthorn_definition() -> ProviderDefinition {
    let s = |v: &str| v.to_owned();
    ProviderDefinition {
        id: s("blackthorn"),
        display_name: s("Arcium Blackthorn (GPU-CC + 3-Party MPC)"),
        door_route: None,
        protocol: ProtocolFamily::OpenAiCompat,
        base_url: s("http://127.0.0.1:8000/v1"),
        allowed_origins: [
            "http://127.0.0.1:8000",
            "http://localhost:8000",
            "https://bt-api.arcium.com",
        ]
        .into_iter()
        .map(s)
        .collect(),
        allowed_path_prefixes: [
            "/v1/models",
            "/v1/chat/completions",
            "/v1/responses",
            "/v1/messages",
            "/v1/attestation/policy",
        ]
        .into_iter()
        .map(s)
        .collect(),
        auth_type: ProviderAuthType::BearerApiKey,
        optional_headers: Vec::new(),
        model_discovery: DiscoveryMode::LiveOpenAiModels,
        required_profile: SecurityProfile::PrivateCloud,
        tor_support: TorSupportPolicy::OptInExperimental,
        supports_live_models: true,
        capabilities: EndpointCapabilities {
            streaming: true,
            tools: true,
            structured_outputs: false,
            vision: false,
            prompt_caching: true,
            zdr_parameter: false,
            region_filter: false,
            proof_parameter: true,
            upstream_cancellation: false,
        },
        cancellation_semantics: CancellationSemantics::StreamAbortBestEffort,
        supported_platforms: PlatformSupport {
            macos: true,
            linux: true,
            windows: true,
        },
        privacy_matrix: PrivacyFactMatrix {
            execution_location: ExecutionLocation::ExternalLoopback,
            account_linkage: AccountLinkage::AccountApiKey,
            retention_policy: RetentionPolicyRecord {
                kind: RetentionPolicyKind::ZeroRetentionContract,
                policy_source: concat!(
                    "https://docs.arcium.com/blackthorn/trust-model ",
                    "(AES-256-GCM sealed to NVIDIA H100/B300 GPU CC memory; no CPU TEE)"
                )
                .into(),
                checked_at: s("2026-12-16"),
            },
            plaintext_access: PlaintextAccess::EnclaveAfterAttestedE2ee,
            verification_status: VerificationStatus::HardwareAttestedVerified,
            payment_visibility: PaymentVisibility::AccountBilled {
                metering_delay_note: Some(s(
                    "Prepaid credits at arcium.com/blackthorn/portal (HTTP 402 when exhausted).",
                )),
            },
        },
    }
}

pub fn tag_accent_hex(meta: &PrivacyTagMeta, dark: bool) -> u32 {
    let raw = if dark {
        &meta.dark_hex
    } else {
        &meta.light_hex
    };
    u32::from_str_radix(raw.trim_start_matches('#'), 16).unwrap_or(0x6B7280)
}

pub const fn tag_marker(tag: CloudPrivacyTag) -> &'static str {
    match tag {
        CloudPrivacyTag::Unlinkable => "[U]",
        CloudPrivacyTag::AnonNet => "[N]",
        CloudPrivacyTag::E2ee => "[E]",
        CloudPrivacyTag::Attested => "[A]",
        CloudPrivacyTag::Zdr => "[Z]",
        CloudPrivacyTag::Standard => "[S]",
    }
}

pub const fn execution_location_label(loc: ExecutionLocation) -> &'static str {
    match loc {
        ExecutionLocation::ThisDevice => "On this device",
        ExecutionLocation::ExternalLoopback => "Local loopback bridge / proxy",
        ExecutionLocation::DirectCloudHost => "Direct cloud model host",
        ExecutionLocation::RoutedGatewayAndHost => "Routed gateway + serving host",
    }
}

pub const fn account_linkage_label(acc: AccountLinkage) -> &'static str {
    match acc {
        AccountLinkage::None => "No account or wallet",
        AccountLinkage::UnlinkableZkTicket => "One-time unlinkable ZK ticket",
        AccountLinkage::SingleWallet => "Single self-custodial wallet",
        AccountLinkage::AccountApiKey => "Account-linked API key",
    }
}

pub const fn plaintext_access_label(pt: PlaintextAccess) -> &'static str {
    match pt {
        PlaintextAccess::DeviceOnly => "Device only",
        PlaintextAccess::EnclaveAfterAttestedE2ee => "Attested enclave / GPU CC after E2EE",
        PlaintextAccess::ServingHostOnly => "Serving model host over TLS",
        PlaintextAccess::GatewayAndServingHost => "Gateway / proxy and serving host",
        PlaintextAccess::RouterMemoryAndHost => "Router memory and serving host",
    }
}

pub const fn verification_status_label(v: VerificationStatus) -> &'static str {
    match v {
        VerificationStatus::LocalRuntime => "Local on-device runtime",
        VerificationStatus::HardwareAttestedVerified => "Hardware attestation verified locally",
        VerificationStatus::SignatureVerified => "Registry cryptographic signature verified",
        VerificationStatus::ProofReceivedUnverified => "Model math proof received (unverified)",
        VerificationStatus::None => "Standard TLS / no hardware attestation",
    }
}

pub const fn tor_support_label(t: TorSupportPolicy) -> &'static str {
    match t {
        TorSupportPolicy::NotApplicable => "Not applicable (local)",
        TorSupportPolicy::Required => "Required (blocks without Tor)",
        TorSupportPolicy::TestedSupported => "Supported over Tor",
        TorSupportPolicy::OptInExperimental => "Optional Tor routing",
        TorSupportPolicy::BlockedByProvider => "Blocked by provider",
    }
}

pub const fn cancellation_label(c: CancellationSemantics) -> &'static str {
    match c {
        CancellationSemantics::LocalImmediate => "Immediate local stop",
        CancellationSemantics::StreamAbortBestEffort => "Best-effort stream abort",
        CancellationSemantics::ProviderDependent => "Provider-dependent",
        CancellationSemantics::NonCancellableOnceAccepted => "Non-cancellable once accepted",
    }
}
