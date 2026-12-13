//! Canonical USB-only Ledger & Trezor hardware-derived custody policy shared
//! across Cloak desktop runtimes (Windows/Linux Tauri & future FFI surfaces).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

pub const HW_CUSTODY_MODEL: &str = "hardware_derived_software";
pub const HW_DISCLOSURE_SUMMARY: &str = "Hardware-derived software custody: your Ledger or Trezor signs a one-time USB message to deterministically derive your RAILGUN 0zk wallet. Derived 0zk spending keys are stored encrypted on this device; this is NOT on-device 0zk signing. Physical USB device signing has not yet been independently verified on real hardware.";
pub const LEDGER_USB_VID: u16 = 0x2C97;
pub const TREZOR_LEGACY_USB_VID: u16 = 0x534C;
pub const TREZOR_USB_VID: u16 = 0x1209;
pub const MIN_LEDGER_ETH_APP: &str = "1.11.0";

pub const MIN_FW_VERSIONS: &[(HardwareVendor, &str, &str, &str)] = &[
    (HardwareVendor::Ledger, "nano_s_plus", "ledgerNanoSPlus", "1.1.0"),
    (HardwareVendor::Ledger, "nano_x", "ledgerNanoX", "2.2.3"),
    (HardwareVendor::Ledger, "stax", "ledgerStax", "1.3.0"),
    (HardwareVendor::Ledger, "flex", "ledgerFlex", "1.1.0"),
    (HardwareVendor::Trezor, "trezor_one", "trezorOne", "1.12.1"),
    (HardwareVendor::Trezor, "trezor_model_t", "trezorModelT", "2.6.4"),
    (HardwareVendor::Trezor, "trezor_safe_3", "trezorSafe3", "2.7.0"),
    (HardwareVendor::Trezor, "trezor_safe_5", "trezorSafe5", "2.7.0"),
];

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HardwarePolicyError {
    #[error("{0}")]
    TransportBlocked(String),
    #[error("{0}")]
    ModelBlocked(String),
    #[error("{0}")]
    VersionBlocked(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareVendor {
    Ledger,
    Trezor,
}

impl HardwareVendor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ledger => "ledger",
            Self::Trezor => "trezor",
        }
    }

    pub fn from_str_strict(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ledger" => Some(Self::Ledger),
            "trezor" => Some(Self::Trezor),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareTransport {
    UsbHid,
    Bluetooth,
    Network,
    Nfc,
    Unknown,
}

impl HardwareTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UsbHid => "usb_hid",
            Self::Bluetooth => "bluetooth",
            Self::Network => "network",
            Self::Nfc => "nfc",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "usb_hid" | "usbhid" | "usb" => Self::UsbHid,
            "bluetooth" | "ble" | "bt" | "bth" => Self::Bluetooth,
            "network" | "tcp" | "udp" | "http" | "https" | "ws" | "wifi" | "bridge" => {
                Self::Network
            }
            "nfc" => Self::Nfc,
            _ => Self::Unknown,
        }
    }
}

pub fn hardware_challenge_message(account_index: u32) -> String {
    format!(
        "Cloak Shielded Wallet Key Derivation v1\nAccount: {account_index}\nChain: RAILGUN 0zk\nOnly sign this message in Cloak to derive your shielded wallet viewing and spending keys."
    )
}

pub fn hardware_derivation_path(account_index: u32) -> String {
    format!("m/44'/60'/0'/0/{account_index}")
}

pub fn hardware_minimum_versions_json() -> Value {
    let mut map = serde_json::Map::with_capacity(MIN_FW_VERSIONS.len() + 1);
    map.insert("ledgerEthereumApp".into(), MIN_LEDGER_ETH_APP.into());
    for &(_, _, key, ver) in MIN_FW_VERSIONS {
        map.insert(key.into(), ver.into());
    }
    Value::Object(map)
}

pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let s = raw.trim();
    let mut parts = s
        .strip_prefix('v')
        .unwrap_or(s)
        .split(['-', '+'])
        .next()?
        .trim()
        .split('.');
    let ver = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    (parts.next().is_none() && ver != (0, 0, 0)).then_some(ver)
}

pub fn identify_usb_hardware_wallet(
    vid: u16,
    pid: u16,
    name: Option<&str>,
) -> Option<(HardwareVendor, &'static str, Option<&'static str>)> {
    match vid {
        LEDGER_USB_VID => match pid {
            0x0001 | 0x1000..=0x101F => Some((
                HardwareVendor::Ledger,
                "nano_s",
                Some(
                    "Ledger Nano S is end-of-life and blocked fail-closed for Shielded Wallet key derivation. Use Nano S Plus, Nano X (USB-only), Stax, or Flex.",
                ),
            )),
            0x0004 | 0x4000..=0x401F => Some((HardwareVendor::Ledger, "nano_x", None)),
            0x0005 | 0x5000..=0x501F => Some((HardwareVendor::Ledger, "nano_s_plus", None)),
            0x0006 | 0x6000..=0x601F => Some((HardwareVendor::Ledger, "stax", None)),
            0x0007 | 0x7000..=0x701F => Some((HardwareVendor::Ledger, "flex", None)),
            _ => None,
        },
        TREZOR_LEGACY_USB_VID if pid == 0x0001 => {
            Some((HardwareVendor::Trezor, "trezor_one", None))
        }
        TREZOR_USB_VID if pid == 0x53C0 => Some((
            HardwareVendor::Trezor,
            "trezor_bootloader",
            Some("Trezor is connected in bootloader mode. Reconnect in normal firmware mode."),
        )),
        TREZOR_USB_VID if pid == 0x53C1 => {
            let lowered = name.unwrap_or("").to_ascii_lowercase();
            let model = if lowered.contains("safe 5") {
                "trezor_safe_5"
            } else if lowered.contains("safe 3") {
                "trezor_safe_3"
            } else {
                "trezor_model_t"
            };
            Some((HardwareVendor::Trezor, model, None))
        }
        _ => None,
    }
}

fn check_min_ver(
    raw: Option<&str>,
    min: &str,
    missing: String,
    bad_prefix: &str,
    old_prefix: &str,
) -> Result<(), HardwarePolicyError> {
    let trimmed = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(HardwarePolicyError::VersionBlocked(missing))?;
    let parsed = parse_semver(trimmed).ok_or_else(|| {
        HardwarePolicyError::VersionBlocked(format!("{bad_prefix} '{trimmed}'. Update to >= {min}."))
    })?;
    if parsed < parse_semver(min).expect("const semver") {
        return Err(HardwarePolicyError::VersionBlocked(format!(
            "{old_prefix} {trimmed}. Minimum allowed version is {min}; update over USB and retry."
        )));
    }
    Ok(())
}

pub fn evaluate_hardware_policy(
    vendor: HardwareVendor,
    model: &str,
    transport: HardwareTransport,
    fw: Option<&str>,
    app: Option<&str>,
) -> Result<(), HardwarePolicyError> {
    if transport != HardwareTransport::UsbHid {
        return Err(HardwarePolicyError::TransportBlocked(format!(
            "Refused {} transport: Shielded Wallet hardware custody is USB-only (`usb_hid`). Bluetooth/BLE, wireless, NFC, and network bridges are disabled fail-closed. Connect your device directly with a USB cable.",
            transport.as_str()
        )));
    }
    let normalized = model.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    if normalized == "nano_s" {
        return Err(HardwarePolicyError::ModelBlocked(
            "Ledger Nano S is end-of-life and blocked fail-closed. Upgrade to Nano S Plus, Nano X (USB-only), Stax, or Flex.".into(),
        ));
    }
    let min_fw = MIN_FW_VERSIONS
        .iter()
        .find(|&&(v, mn, _, _)| v == vendor && mn == normalized)
        .map(|row| row.3)
        .ok_or_else(|| {
            HardwarePolicyError::ModelBlocked(format!(
                "Unsupported or unrecognized {} hardware model '{model}'.",
                vendor.as_str()
            ))
        })?;
    let label = format!("{} ({normalized})", vendor.as_str());
    check_min_ver(
        fw,
        min_fw,
        format!("Device firmware version could not be read. Update {label} to firmware >= {min_fw} before deriving a wallet."),
        &format!("Unrecognized firmware version for {label}:"),
        &format!("Blocked outdated {label} firmware"),
    )?;
    if vendor == HardwareVendor::Ledger {
        check_min_ver(
            app,
            MIN_LEDGER_ETH_APP,
            format!("Open the Ethereum app (v{MIN_LEDGER_ETH_APP} or newer) on your Ledger over USB before deriving a Shielded Wallet."),
            "Unrecognized Ledger Ethereum app version:",
            "Blocked unsafe Ledger Ethereum app",
        )?;
    }
    Ok(())
}

pub fn has_reported_versions(vendor: HardwareVendor, fw: Option<&str>, app: Option<&str>) -> bool {
    let ok = |opt: Option<&str>| opt.map(str::trim).is_some_and(|s| parse_semver(s).is_some());
    ok(fw) && (vendor != HardwareVendor::Ledger || ok(app))
}
