//! Schema-driven catalog for all 19 Cloud & Credits tabs / 21 routes (Local + 20 cloud routes),
//! including Arcium Blackthorn GPU-only CC + 3-party Ed25519 MPC.

use cloak_core::hyperv_guest::zkapi_supported_on_platform;
use cloak_core::provider_catalog::{CatalogModelEntry, SignedCatalog};
use cloak_core::provider_registry::{
    AccountLinkage, CancellationSemantics, CloudPrivacyTag, DiscoveryMode, EndpointCapabilities,
    EvaluatedPrivacyTaxonomy, EvaluatedProviderMode, EvaluatedProviderTaxonomy, ExecutionLocation,
    PaymentVisibility, PlaintextAccess, PlatformSupport, PrivacyFactMatrix, PrivacyTagMeta,
    ProtocolFamily, ProviderAuthType, ProviderDefinition, ProviderRegistry, RetentionPolicyKind,
    RetentionPolicyRecord, RuntimePrivacyContext, TorSupportPolicy, VerificationStatus,
};
use cloak_core::security_profile::{PlatformKind, SecurityProfile};
use cloak_core::trust_bundle::sha256_hex;

/// Top-level navigation tabs inside the Cloud & Credits sphere (19 total tabs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CloudTab {
    Overview,
    Provider(CloudProviderKey),
    Activity,
}

/// All 17 cloud provider groups spanning 20 cloud routes (+ Local = 21 total routes).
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
    Chutes,
    Blackthorn,
}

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
        Self::Chutes,
        Self::Blackthorn,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Zkapi => "zkapi",
            Self::Near => "near",
            Self::Phala => "phala",
            Self::Orbio => "orbio",
            Self::OpenGradient => "opengradient",
            Self::Venice => "venice",
            Self::Surplus => "surplus",
            Self::Pearl => "pearl",
            Self::Boundless => "boundless",
            Self::PrimeInference => "prime_inference",
            Self::OpenRouter => "openrouter",
            Self::Engy => "engy",
            Self::DeepInfra => "deepinfra",
            Self::AkashMl => "akashml",
            Self::Malibu => "malibu",
            Self::Chutes => "chutes",
            Self::Blackthorn => "blackthorn",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Zkapi => "zkAPI",
            Self::Near => "NEAR AI",
            Self::Phala => "Phala",
            Self::Orbio => "Orbio",
            Self::OpenGradient => "OpenGradient",
            Self::Venice => "Venice",
            Self::Surplus => "Surplus",
            Self::Pearl => "Pearl",
            Self::Boundless => "Boundless",
            Self::PrimeInference => "Prime",
            Self::OpenRouter => "OpenRouter",
            Self::Engy => "Engy (SN53)",
            Self::DeepInfra => "DeepInfra",
            Self::AkashMl => "AkashML",
            Self::Malibu => "Malibu",
            Self::Chutes => "Chutes (SN64)",
            Self::Blackthorn => "Blackthorn",
        }
    }

    pub const fn catalog_ids(self) -> &'static [&'static str] {
        match self {
            Self::Zkapi => &["zkapi"],
            Self::Near => &["near"],
            Self::Phala => &["phala"],
            Self::Orbio => &["orbio_incognito", "orbio_gateway"],
            Self::OpenGradient => &["opengradient_private", "opengradient_verified"],
            Self::Venice => &["venice"],
            Self::Surplus => &["surplus"],
            Self::Pearl => &["pearl"],
            Self::Boundless => &["tempo"],
            Self::PrimeInference => &["prime_inference"],
            Self::OpenRouter => &["openrouter"],
            Self::Engy => &["engy"],
            Self::DeepInfra => &["deepinfra"],
            Self::AkashMl => &["akashml"],
            Self::Malibu => &["malibu"],
            Self::Chutes => &["chutes"],
            Self::Blackthorn => &["blackthorn"],
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Zkapi => "Unlinkable one-time ETH tickets over Tor via macOS Sealed VM.",
            Self::Near => {
                "Whole-body E2EE v4 with hardware TDX/GPU attestation & Ed25519 receipts."
            }
            Self::Phala => "Hardware-attested ACI gateway with signed per-reply receipts & ZDR.",
            Self::Orbio => {
                "Rotating OAuth PKCE serving Attested Incognito TEE & 737-Model Gateway."
            }
            Self::OpenGradient => {
                "Oblivious HTTP relay (OHTTP) & Base $OPG Permit2 x402 with RSA-PSS."
            }
            Self::Venice => "Venice Account DIEM/USD credits or Base USDC x402 with contract ZDR.",
            Self::Surplus => {
                "Base USDC Permit2 x402 & strict :zdr multi-provider inference router."
            }
            Self::Pearl => {
                "Global, Enterprise EU, or validated custom HTTPS with durable daily caps."
            }
            Self::Boundless => "Accountless Tempo MPP channels settled in USDC.e (Chain 4217).",
            Self::PrimeInference => {
                "Direct Prime Hosted models and optional Prime Gateway routing."
            }
            Self::OpenRouter => "Multi-model router with OAuth PKCE & pinned ZDR (no fallbacks).",
            Self::Engy => {
                "Bittensor SN53 direct API with Certified ZDR (HTTP 503) & region pinning."
            }
            Self::DeepInfra => {
                "Direct open-model API with transparent third-party retention notice."
            }
            Self::AkashMl => "Managed AkashML credits with honest 30-day error-log notice.",
            Self::Malibu => "Apple Silicon MLX inference pool with coding-agent routing.",
            Self::Chutes => {
                "Bittensor SN64 Standard HTTPS; ML-KEM-768 E2EE stops cleanly until wired."
            }
            Self::Blackthorn => {
                "GPU-only NVIDIA H100/B300 CC sealed by 3-party Arcium Ed25519 MPC."
            }
        }
    }
}

/// Unified schema consumed by the single parameterized `CloudProviderDetailView`.
#[derive(Debug, Clone)]
pub struct CloudProviderSchema {
    pub key: CloudProviderKey,
    pub display_name: String,
    pub subtitle: &'static str,
    /// All catalog route definitions belonging to this provider group (e.g., Orbio Incognito + Gateway).
    pub route_defs: Vec<ProviderDefinition>,
    pub modes: Vec<EvaluatedProviderMode>,
    pub models: Vec<CatalogModelEntry>,
    pub platform_supported: bool,
    pub platform_note: Option<String>,
}

impl CloudProviderSchema {
    /// Returns the active route `ProviderDefinition` by index (falling back to index 0).
    pub fn route_def(&self, route_idx: usize) -> &ProviderDefinition {
        self.route_defs
            .get(route_idx)
            .unwrap_or(&self.route_defs[0])
    }

    pub fn route_labels(&self) -> Vec<&str> {
        self.route_defs
            .iter()
            .map(|d| d.display_name.as_str())
            .collect()
    }
}

/// Pinned 3-party Arcium Blackthorn Ed25519 MPC roster (`origin/feat/blackthorn-cloud-provider`).
pub const BLACKTHORN_PINNED_MPC_PARTIES: [&str; 3] = [
    "1b883e5e7630dbdaadf98b3e8af085b361fcdb9536be60766c483650e2fad6e1",
    "3949a1c05ed361a648c28efa0e8d09584e413f25daa4589699a869dffeb7d58e",
    "78f340eb309ceeac89bfadf8ba7395f944b99696c4da65df0fffcf3b110c1c3b",
];

/// Exact transparency-logged SHA-256 of `BLACKTHORN_LIVE_POLICY` (`bllm gateway policy v1\0`).
pub const BLACKTHORN_EXPECTED_POLICY_SHA256: &str =
    "538eff8bc0ee572ee6859d37326a46335cbd06bbc435afdfecee316e24f9f14d";

/// Exact Arcium Blackthorn gateway policy from `origin/feat/blackthorn-cloud-provider`
/// (9 pinned program writes, 3 pinned launch writes, Rekor entry #4,123,639,605, rev `0ae6bfa`).
pub const BLACKTHORN_LIVE_POLICY: &str = concat!(
    "root=3c6b2801eb8488ae97eb574d35e075b74880398a01762e926ffb68ebc80badd707839f00a9e8d19a83098fa49416d364\n",
    "reveal=Lce01_h2d_user\n",
    "aaaa19000:aaaa19400=program\n",
    "aaaac0000:aaac02000=program\n",
    "aaac02000:aaac20000=data\n",
    "aaac20000:aaac22000=bulk-gpfifo:1\n",
    "aaac22000:aaac22080=data\n",
    "aaac22080:aaac22090=userd:aaac20000\n",
    "aaac22090:aaad01000=data\n",
    "aaaa00000:aaaa00040=data\n",
    "aaaa10000:aaaa10010=program\n",
    "aaaa18080:aaaa18090=program\n",
    "aaaa1c000:aaaa1c010=bulk-sem:1\n",
    "aaac04000:aaac05008=src:0\n",
    "aaac08000:aaac09008=src:0\n",
    "aaae00000:aaae01000=push:0\n",
    "aaae10000:aaae20000=bulk-push:1\n",
    "bbbb1b000:bbbb1b010=data\n",
    "4000000000:4dcd000000=bulk:1\n",
    "bbbb1a000:bbbb1a010=data\n",
    "secret=aaac02000:48:9:32:blackthorn-app-key-v1\n",
    "measurements\n",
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

/// Computes exact `SHA-256("bllm gateway policy v1\0" || policy_txt)` signed by the 3 MPC parties.
pub fn compute_blackthorn_policy_sha256(policy_txt: &[u8]) -> String {
    let mut buf = Vec::with_capacity(23 + policy_txt.len());
    buf.extend_from_slice(b"bllm gateway policy v1\0");
    buf.extend_from_slice(policy_txt);
    sha256_hex(&buf)
}

/// Checks whether a tab is enabled under the live Security Profile + Offline Session posture.
pub fn is_cloud_tab_allowed(
    tab: CloudTab,
    effective_profile: SecurityProfile,
    offline_enforced: bool,
) -> bool {
    if offline_enforced || effective_profile == SecurityProfile::LocalOnly {
        return false;
    }
    match tab {
        CloudTab::Overview | CloudTab::Activity => true,
        CloudTab::Provider(key) => match effective_profile {
            SecurityProfile::LocalOnly => false,
            SecurityProfile::AnonCloud => key == CloudProviderKey::Zkapi,
            SecurityProfile::PrivateCloud => true,
        },
    }
}

/// Returns all tabs visible for the active Security Profile (strictly empty in LocalOnly/Offline).
pub fn visible_cloud_tabs(
    effective_profile: SecurityProfile,
    offline_enforced: bool,
) -> Vec<CloudTab> {
    if offline_enforced || effective_profile == SecurityProfile::LocalOnly {
        return Vec::new();
    }
    let mut tabs = vec![CloudTab::Overview];
    for &key in CloudProviderKey::ALL {
        if is_cloud_tab_allowed(CloudTab::Provider(key), effective_profile, offline_enforced) {
            tabs.push(CloudTab::Provider(key));
        }
    }
    tabs.push(CloudTab::Activity);
    tabs
}

/// Evaluates the full 6-tag Okabe-Ito taxonomy including Arcium Blackthorn.
pub fn evaluate_full_taxonomy(
    ctx: &RuntimePrivacyContext,
    blackthorn_tor: bool,
) -> EvaluatedPrivacyTaxonomy {
    let mut eval = ProviderRegistry::bundled().evaluate_taxonomy(ctx);
    if !eval.providers.iter().any(|p| p.provider_id == "blackthorn") {
        let runnable = !blackthorn_tor || ctx.tor_running;
        let mut enforced_tags = if runnable {
            vec![CloudPrivacyTag::E2ee, CloudPrivacyTag::Attested]
        } else {
            Vec::new()
        };
        if runnable && blackthorn_tor && ctx.tor_running {
            enforced_tags.push(CloudPrivacyTag::AnonNet);
        }
        eval.providers.push(EvaluatedProviderTaxonomy {
            provider_id: "blackthorn".into(),
            modes: vec![EvaluatedProviderMode {
                id: "gpu-mpc-e2ee".into(),
                label: "GPU-Only CC + 3-Party MPC".into(),
                runnable,
                enforced_tags,
                upstream_tags: Vec::new(),
                non_privacy_badge: Some("No CPU TEE · Sigstore Rekor".into()),
                caveat: Some(
                    concat!(
                        "Removes CPU TEEs from the trust chain: prompts are AES-256-GCM ",
                        "sealed on device by blackthorn serve (127.0.0.1:8000) to NVIDIA ",
                        "H100/B300 GPU CC memory while 3 Arcium MPC parties hold SPDM key ",
                        "shares. API key remains account-linked."
                    )
                    .into(),
                ),
            }],
        });
    }
    eval
}

/// Builds the full list of 17 schema-driven provider descriptors (20 cloud routes + Local = 21).
pub fn build_provider_schemas(
    ctx: &RuntimePrivacyContext,
    blackthorn_tor: bool,
) -> Vec<CloudProviderSchema> {
    let reg = ProviderRegistry::bundled();
    let catalog = SignedCatalog::bundled();
    let tax = evaluate_full_taxonomy(ctx, blackthorn_tor);
    let platform = PlatformKind::current();

    CloudProviderKey::ALL
        .iter()
        .map(|&key| {
            if key == CloudProviderKey::Blackthorn {
                return build_blackthorn_schema(&tax);
            }
            let cids = key.catalog_ids();
            let mut route_defs: Vec<ProviderDefinition> = cids
                .iter()
                .filter_map(|cid| reg.get(cid).cloned())
                .collect();
            if route_defs.is_empty() {
                route_defs.push(blackthorn_definition());
            }
            let modes = tax
                .providers
                .iter()
                .find(|p| p.provider_id == key.id())
                .map(|p| p.modes.clone())
                .unwrap_or_default();
            let models: Vec<CatalogModelEntry> = catalog
                .models
                .iter()
                .filter(|m| cids.iter().any(|cid| m.provider_id == *cid))
                .cloned()
                .collect();
            let platform_supported = if key == CloudProviderKey::Zkapi {
                zkapi_supported_on_platform(platform)
            } else {
                route_defs[0].supported_platforms.supports(platform)
            };
            let platform_note = (key == CloudProviderKey::Zkapi).then(|| {
                if platform_supported {
                    "macOS Sealed VM ready · Tor circuit required before dispatch.".into()
                } else {
                    concat!(
                        "zkAPI Sealed VM currently requires macOS Apple Silicon ",
                        "(Windows Hyper-V / Linux KVM execution parity tracked separately)."
                    )
                    .into()
                }
            });
            let display_name = match key {
                CloudProviderKey::Orbio => "Orbio (Incognito + Gateway)".into(),
                CloudProviderKey::OpenGradient => "OpenGradient (OHTTP + $OPG x402)".into(),
                _ => route_defs[0].display_name.clone(),
            };
            CloudProviderSchema {
                key,
                display_name,
                subtitle: key.subtitle(),
                route_defs,
                modes,
                models,
                platform_supported,
                platform_note,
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
    let mk_model =
        |id: &str, name: &str, reasoning: bool, i: f64, o: f64, c: f64| CatalogModelEntry {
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
            pricing: Some(cloak_core::provider_catalog::CatalogPricing {
                input_usd_per_mtok: Some(i),
                output_usd_per_mtok: Some(o),
                cached_input_usd_per_mtok: Some(c),
            }),
        };
    CloudProviderSchema {
        key: CloudProviderKey::Blackthorn,
        display_name: "Arcium Blackthorn".into(),
        subtitle: CloudProviderKey::Blackthorn.subtitle(),
        route_defs: vec![blackthorn_definition()],
        modes,
        models: vec![
            mk_model(
                "qwen4-35b-a3b-bllm",
                "Qwen4-35B-A3B Abliterated, FP8-Dense + MTP",
                true,
                0.40,
                1.20,
                0.10,
            ),
            mk_model(
                "qwen3.8-27b-bllm",
                "Qwen 3.8 27B Abliterated (Blackthorn GPU-CC)",
                false,
                0.30,
                0.90,
                0.08,
            ),
        ],
        platform_supported: true,
        platform_note: Some(
            "Local loopback bridge blackthorn serve (127.0.0.1:8000) · No CPU TEE in trust chain."
                .into(),
        ),
    }
}

fn blackthorn_definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "blackthorn".into(),
        display_name: "Arcium Blackthorn (GPU-CC + 3-Party MPC)".into(),
        door_route: None,
        protocol: ProtocolFamily::OpenAiCompat,
        base_url: "http://127.0.0.1:8000/v1".into(),
        allowed_origins: vec![
            "http://127.0.0.1:8000".into(),
            "http://localhost:8000".into(),
            "https://bt-api.arcium.com".into(),
        ],
        allowed_path_prefixes: vec![
            "/v1/models".into(),
            "/v1/chat/completions".into(),
            "/v1/responses".into(),
            "/v1/messages".into(),
            "/v1/attestation/policy".into(),
        ],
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
                checked_at: "2026-12-16".into(),
            },
            plaintext_access: PlaintextAccess::EnclaveAfterAttestedE2ee,
            verification_status: VerificationStatus::HardwareAttestedVerified,
            payment_visibility: PaymentVisibility::AccountBilled {
                metering_delay_note: Some(
                    "Prepaid credits at arcium.com/blackthorn/portal (HTTP 402 when exhausted)."
                        .into(),
                ),
            },
        },
    }
}

/// Parses an Okabe-Ito `#RRGGBB` hex string from `PrivacyTagMeta` into `u32`.
pub fn tag_accent_hex(meta: &PrivacyTagMeta, dark: bool) -> u32 {
    let raw = if dark {
        &meta.dark_hex
    } else {
        &meta.light_hex
    };
    u32::from_str_radix(raw.trim_start_matches('#'), 16).unwrap_or(0x6B7280)
}

/// Non-color shape prefix for each Okabe-Ito privacy tag (colorblind accessibility).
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
        ExecutionLocation::ExternalLoopback => "Local bridge -> GPU Confidential Compute",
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
        PlaintextAccess::GatewayAndServingHost => "Gateway and serving host over TLS",
        PlaintextAccess::RouterMemoryAndHost => "Router memory and serving host",
    }
}

pub const fn verification_status_label(v: VerificationStatus) -> &'static str {
    match v {
        VerificationStatus::LocalRuntime => "Local on-device runtime",
        VerificationStatus::HardwareAttestedVerified => "Hardware attestation verified locally",
        VerificationStatus::SignatureVerified => "Registry cryptographic signature verified",
        VerificationStatus::ProofReceivedUnverified => "Model math proof received (unverified)",
        VerificationStatus::None => "Standard TLS only (no hardware proof)",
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
