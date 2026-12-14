//! Zama network capability gate, SSRF + pinned-origin endpoint checks, and input validation.
//!
//! Strictly compile-time gated (`#[cfg(feature = "dev-private-funds")]`).
//! Live Zama operations are permitted ONLY under `SecurityProfile::PrivateCloud` ("All modes",
//! Strict Offline off) and hard-blocked under `LocalOnly` AND `AnonCloud` ("Anon only") because
//! Zama encrypts balances/amounts while addresses and transaction activity stay public onchain.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::regents_work::validate_tor_socks_proxy;
use crate::security_profile::SecurityProfile;
use crate::taskmarket_tempo::is_non_public_ip;

pub const ZAMA_MAINNET_AUDITED: bool = option_env!("CLOAK_ZAMA_MAINNET_AUDITED").is_some();
pub const ZAMA_BLOCKED_TELEMETRY_HEADER_PREFIX: &str = "x-zama-sdk-";
pub const ZAMA_MAX_ENDPOINT_URL_LEN: usize = 2_048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZamaNetwork {
    Sepolia,
    EthereumMainnet,
    PolygonMainnet,
}

impl ZamaNetwork {
    pub const fn chain_id(self) -> u64 {
        match self {
            Self::Sepolia => 11_155_111,
            Self::EthereumMainnet => 1,
            Self::PolygonMainnet => 137,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sepolia => "sepolia",
            Self::EthereumMainnet => "ethereumMainnet",
            Self::PolygonMainnet => "polygonMainnet",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Sepolia => "Sepolia Testnet",
            Self::EthereumMainnet => "Ethereum Mainnet",
            Self::PolygonMainnet => "Polygon Mainnet",
        }
    }

    pub const fn is_mainnet(self) -> bool {
        !matches!(self, Self::Sepolia)
    }

    pub const fn requires_relayer_api_key(self) -> bool {
        self.is_mainnet()
    }

    pub fn parse(raw: &str) -> Result<Self, ZamaError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sepolia" | "11155111" => Ok(Self::Sepolia),
            "ethereum" | "ethereummainnet" | "ethereum_mainnet" | "mainnet" | "1" => {
                Ok(Self::EthereumMainnet)
            }
            "polygon" | "polygonmainnet" | "polygon_mainnet" | "137" => Ok(Self::PolygonMainnet),
            other => Err(ZamaError::UnsupportedNetwork(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ZamaEndpointRole {
    ChainRpc,
    FheCoprocessorRpc,
    RelayerApi,
}

impl ZamaEndpointRole {
    pub const fn broker_role(self) -> &'static str {
        match self {
            Self::ChainRpc => "zama_chain_rpc",
            Self::FheCoprocessorRpc => "zama_fhe_rpc",
            Self::RelayerApi => "zama_relayer",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZamaEgressDecision {
    pub allowed: bool,
    pub use_tor: bool,
    pub code: String,
    pub reason: Option<String>,
    pub identity_privacy_caveat: String,
    pub telemetry_disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ZamaError {
    #[error("unsupported Zama network '{0}'")]
    UnsupportedNetwork(String),
    #[error("invalid EVM address for {field}: expected non-zero 0x + 40 hex chars")]
    InvalidAddress { field: &'static str },
    #[error("invalid 32-byte transaction hash for {field}: expected non-zero 0x + 64 hex chars")]
    InvalidTxHash { field: &'static str },
    #[error("invalid positive atomic integer for {field}")]
    InvalidAmount { field: &'static str },
    #[error("disallowed Zama endpoint URL for {role:?}: {reason}")]
    DisallowedEndpointUrl {
        role: ZamaEndpointRole,
        reason: String,
    },
    #[error("wrapper contract is unverified or revoked in Zama registry")]
    WrapperRevokedOrInvalid,
    #[error("wildcard decryption grant requires explicit opt-in")]
    WildcardOptInRequired,
    #[error("explicit expiry is required by default")]
    ExpiryRequiredByDefault,
    #[error("duplicate in-flight operation '{0}' — reconcile existing activity first")]
    DuplicateInFlightOperation(String),
    #[error("balance disclosure to agents requires an explicit owner grant")]
    BalanceDisclosureGrantRequired,
    #[error(
        "onchain transaction hash is required before marking {action} active, submitted, or revoked"
    )]
    OnchainTxHashRequired { action: &'static str },
    #[error("approval revalidation failed ({code}): {message}")]
    ApprovalRevalidationFailed { code: String, message: String },
    #[error("journal I/O error: {0}")]
    JournalIo(String),
}

impl ZamaError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedNetwork(_) => "unsupported_network",
            Self::InvalidAddress { .. } => "invalid_address",
            Self::InvalidTxHash { .. } => "invalid_tx_hash",
            Self::InvalidAmount { .. } => "invalid_amount",
            Self::DisallowedEndpointUrl { .. } => "disallowed_endpoint_url",
            Self::WrapperRevokedOrInvalid => "wrapper_revoked_or_invalid",
            Self::WildcardOptInRequired => "wildcard_opt_in_required",
            Self::ExpiryRequiredByDefault => "expiry_required_by_default",
            Self::DuplicateInFlightOperation(_) => "duplicate_in_flight_operation",
            Self::BalanceDisclosureGrantRequired => "balance_disclosure_grant_required",
            Self::OnchainTxHashRequired { .. } => "onchain_tx_hash_required",
            Self::ApprovalRevalidationFailed { .. } => "approval_revalidation_failed",
            Self::JournalIo(_) => "zama_journal_error",
        }
    }
}

/// Evaluates live Zama network eligibility with separate identity-privacy, Mainnet audit-lock,
/// and Tor (`socks5h://` or verified Unix socket — NEVER plain `socks5://`) checks.
pub fn evaluate_zama_egress(
    profile: SecurityProfile,
    offline_enforced: bool,
    prefer_tor: bool,
    tor_socks_proxy: Option<&str>,
    network: ZamaNetwork,
    has_user_relayer_api_key: bool,
) -> ZamaEgressDecision {
    let caveat = "Zama keeps balances and transfer amounts confidential, while addresses and transaction activity remain publicly visible onchain.".to_string();
    let deny = |code: &str, msg: &str| ZamaEgressDecision {
        allowed: false,
        use_tor: false,
        code: code.to_string(),
        reason: Some(msg.to_string()),
        identity_privacy_caveat: caveat.clone(),
        telemetry_disabled: true,
    };

    if offline_enforced {
        return deny(
            "offline_session_active",
            "Strict Offline Session blocks all Zama RPC, FHE, and relayer traffic.",
        );
    }
    match profile {
        SecurityProfile::LocalOnly => deny(
            "local_only_profile",
            "Local only blocks Zama network access. Switch Connections to All modes.",
        ),
        SecurityProfile::AnonCloud => deny(
            "anon_profile_linkable_activity",
            "Live Zama operations are blocked under Anon only because wallet addresses and transaction activity remain public onchain. Switch to All modes to use Zama.",
        ),
        SecurityProfile::PrivateCloud => {
            if network.is_mainnet() && !ZAMA_MAINNET_AUDITED {
                return deny(
                    "mainnet_not_audited",
                    "Zama Mainnet is compile-locked off in this preview build; Sepolia testnet only until security sign-off.",
                );
            }
            if network.requires_relayer_api_key() && !has_user_relayer_api_key {
                return deny(
                    "mainnet_relayer_key_required",
                    "Mainnet Zama relayer access requires a user-provided relayer API key stored in Cloak Keychain (never embedded).",
                );
            }
            if prefer_tor {
                let raw_proxy = tor_socks_proxy.map(str::trim).unwrap_or("");
                if raw_proxy.is_empty() {
                    return deny(
                        "tor_not_running",
                        "Tor routing is enabled for Zama, but no verified Tor circuit is running.",
                    );
                }
                let lower = raw_proxy.to_ascii_lowercase();
                let is_remote_dns_tor =
                    lower.starts_with("socks5h://") || raw_proxy.starts_with('/');
                if !is_remote_dns_tor
                    || validate_tor_socks_proxy(true, Some(raw_proxy), "invalid_tor_proxy").is_err()
                {
                    return deny(
                        "invalid_tor_proxy",
                        "Tor proxy must be a loopback socks5h:// URL (remote DNS) or safe Unix socket path; plain socks5:// is refused.",
                    );
                }
                ZamaEgressDecision {
                    allowed: true,
                    use_tor: true,
                    code: "allowed_tor".to_string(),
                    reason: None,
                    identity_privacy_caveat: caveat,
                    telemetry_disabled: true,
                }
            } else {
                ZamaEgressDecision {
                    allowed: true,
                    use_tor: false,
                    code: "allowed_direct".to_string(),
                    reason: None,
                    identity_privacy_caveat: caveat,
                    telemetry_disabled: true,
                }
            }
        }
    }
}

pub fn is_blocked_zama_telemetry_header(header_name: &str) -> bool {
    let lower = header_name.trim().to_ascii_lowercase();
    lower.starts_with(ZAMA_BLOCKED_TELEMETRY_HEADER_PREFIX)
        || matches!(
            lower.as_str(),
            "host" | "cookie" | "proxy-authorization" | "proxy-connection"
        )
}

pub fn validate_evm_address(raw: &str, field: &'static str) -> Result<String, ZamaError> {
    let trimmed = raw.trim();
    let Some(hex_part) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    else {
        return Err(ZamaError::InvalidAddress { field });
    };
    if hex_part.len() != 40
        || !hex_part.bytes().all(|b| b.is_ascii_hexdigit())
        || hex_part.bytes().all(|b| b == b'0')
    {
        return Err(ZamaError::InvalidAddress { field });
    }
    Ok(format!("0x{hex_part}"))
}

/// Validates a non-zero 32-byte EVM transaction hash (`0x` + 64 ASCII hex chars).
pub fn validate_tx_hash(raw: &str, field: &'static str) -> Result<String, ZamaError> {
    let trimmed = raw.trim();
    let Some(hex_part) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    else {
        return Err(ZamaError::InvalidTxHash { field });
    };
    if hex_part.len() != 64
        || !hex_part.bytes().all(|b| b.is_ascii_hexdigit())
        || hex_part.bytes().all(|b| b == b'0')
    {
        return Err(ZamaError::InvalidTxHash { field });
    }
    Ok(format!("0x{}", hex_part.to_ascii_lowercase()))
}

pub fn validate_positive_atomic_u128(raw: &str, field: &'static str) -> Result<u128, ZamaError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ZamaError::InvalidAmount { field });
    }
    let parsed = trimmed
        .parse::<u128>()
        .map_err(|_| ZamaError::InvalidAmount { field })?;
    if parsed == 0 {
        return Err(ZamaError::InvalidAmount { field });
    }
    Ok(parsed)
}

fn is_non_canonical_numeric_host(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    !labels.is_empty()
        && labels.iter().all(|label| {
            if label.is_empty() {
                return false;
            }
            if let Some(hex_body) = label
                .strip_prefix("0x")
                .or_else(|| label.strip_prefix("0X"))
            {
                !hex_body.is_empty() && hex_body.bytes().all(|b| b.is_ascii_hexdigit())
            } else {
                label.bytes().all(|b| b.is_ascii_digit())
            }
        })
}

/// Validates a Zama endpoint URL against SSRF, scheme downgrades, userinfo smuggling,
/// and non-public IP literals (reusing `taskmarket_tempo::is_non_public_ip`).
pub fn validate_zama_endpoint_url(
    raw_url: &str,
    role: ZamaEndpointRole,
    allow_loopback_http: bool,
) -> Result<String, ZamaError> {
    let trimmed = raw_url.trim();
    let err = |reason: &str| ZamaError::DisallowedEndpointUrl {
        role,
        reason: reason.to_string(),
    };
    if trimmed.is_empty() || trimmed.len() > ZAMA_MAX_ENDPOINT_URL_LEN {
        return Err(err("URL is empty or exceeds 2048 bytes"));
    }
    let parsed = Url::parse(trimmed).map_err(|_| err("URL could not be parsed"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(err("URL userinfo is forbidden"));
    }
    let raw_host = parsed.host_str().ok_or_else(|| err("URL missing host"))?;
    let lower_host = raw_host.to_ascii_lowercase();
    let unbracketed = lower_host.trim_start_matches('[').trim_end_matches(']');
    if unbracketed.contains('%') {
        return Err(err("IPv6 zone identifiers are forbidden"));
    }
    if allow_loopback_http && parsed.scheme() == "http" && unbracketed == "127.0.0.1" {
        return Ok(parsed.to_string());
    }
    if parsed.scheme() != "https" {
        return Err(err("HTTPS is required"));
    }
    let host = unbracketed.trim_end_matches('.');
    if host.is_empty()
        || host == "localhost"
        || [".localhost", ".local", ".internal", ".home.arpa"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
    {
        return Err(err("local or internal hostnames are blocked"));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_non_public_ip(ip) {
            return Err(err("private, loopback, or reserved IP literal is blocked"));
        }
    } else if is_non_canonical_numeric_host(host) {
        return Err(err("non-canonical numeric IP literal is blocked"));
    }
    Ok(parsed.to_string())
}

/// Pins a worker broker URL strictly to the host-configured `(scheme, host, port)` for `role`,
/// preventing a compromised worker from exfiltrating data to arbitrary public HTTPS origins.
pub fn validate_zama_broker_url_for_role(
    raw_url: &str,
    role: ZamaEndpointRole,
    pinned_endpoint_url: &str,
    allow_loopback_http: bool,
) -> Result<String, ZamaError> {
    let valid_req = validate_zama_endpoint_url(raw_url, role, allow_loopback_http)?;
    let valid_pin = validate_zama_endpoint_url(pinned_endpoint_url, role, allow_loopback_http)?;
    let req_u = Url::parse(&valid_req).map_err(|_| ZamaError::DisallowedEndpointUrl {
        role,
        reason: "request URL parse failed".into(),
    })?;
    let pin_u = Url::parse(&valid_pin).map_err(|_| ZamaError::DisallowedEndpointUrl {
        role,
        reason: "pinned URL parse failed".into(),
    })?;
    if req_u.scheme() != pin_u.scheme()
        || req_u.host_str() != pin_u.host_str()
        || req_u.port_or_known_default() != pin_u.port_or_known_default()
    {
        return Err(ZamaError::DisallowedEndpointUrl {
            role,
            reason: "destination origin does not match pinned endpoint for this role".into(),
        });
    }
    Ok(valid_req)
}
