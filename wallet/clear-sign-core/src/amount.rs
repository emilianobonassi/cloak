//! Exact unsigned 256-bit integer arithmetic and lossless decimal parsing/formatting.
//!
//! No floating-point (`f32`/`f64`) math is ever used for wallet amounts or limits.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;
use thiserror::Error;

/// Exact unsigned 256-bit integer represented as four little-endian `u64` limbs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct U256(pub [u64; 4]);

impl U256 {
    pub const ZERO: Self = Self([0, 0, 0, 0]);
    pub const ONE: Self = Self([1, 0, 0, 0]);
    pub const MAX: Self = Self([u64::MAX, u64::MAX, u64::MAX, u64::MAX]);
    /// Threshold at or above which an ERC-20 allowance is classified as unlimited (`2^255`).
    pub const UNLIMITED_FLOOR: Self = Self([0, 0, 0, 1u64 << 63]);

    pub const fn from_u64(v: u64) -> Self {
        Self([v, 0, 0, 0])
    }

    pub const fn from_u128(v: u128) -> Self {
        Self([v as u64, (v >> 64) as u64, 0, 0])
    }

    pub const fn from_limbs(limbs: [u64; 4]) -> Self {
        Self(limbs)
    }

    pub const fn is_zero(self) -> bool {
        self.0[0] == 0 && self.0[1] == 0 && self.0[2] == 0 && self.0[3] == 0
    }

    pub fn is_unlimited_approval(self) -> bool {
        self >= Self::UNLIMITED_FLOOR
    }

    pub fn from_be_bytes(bytes: [u8; 32]) -> Self {
        let l3 = u64::from_be_bytes(bytes[0..8].try_into().expect("8 bytes"));
        let l2 = u64::from_be_bytes(bytes[8..16].try_into().expect("8 bytes"));
        let l1 = u64::from_be_bytes(bytes[16..24].try_into().expect("8 bytes"));
        let l0 = u64::from_be_bytes(bytes[24..32].try_into().expect("8 bytes"));
        Self([l0, l1, l2, l3])
    }

    pub fn to_be_bytes(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        out[0..8].copy_from_slice(&self.0[3].to_be_bytes());
        out[8..16].copy_from_slice(&self.0[2].to_be_bytes());
        out[16..24].copy_from_slice(&self.0[1].to_be_bytes());
        out[24..32].copy_from_slice(&self.0[0].to_be_bytes());
        out
    }

    pub fn checked_add(self, rhs: Self) -> Option<Self> {
        let mut out = [0u64; 4];
        let mut carry = 0u128;
        for (i, slot) in out.iter_mut().enumerate() {
            let sum = u128::from(self.0[i]) + u128::from(rhs.0[i]) + carry;
            *slot = sum as u64;
            carry = sum >> 64;
        }
        if carry != 0 { None } else { Some(Self(out)) }
    }

    pub fn checked_sub(self, rhs: Self) -> Option<Self> {
        let mut out = [0u64; 4];
        let mut borrow = 0u128;
        for (i, slot) in out.iter_mut().enumerate() {
            let lhs_i = u128::from(self.0[i]);
            let rhs_i = u128::from(rhs.0[i]) + borrow;
            if lhs_i >= rhs_i {
                *slot = (lhs_i - rhs_i) as u64;
                borrow = 0;
            } else {
                *slot = ((1u128 << 64) + lhs_i - rhs_i) as u64;
                borrow = 1;
            }
        }
        if borrow != 0 { None } else { Some(Self(out)) }
    }

    pub fn saturating_sub(self, rhs: Self) -> Self {
        self.checked_sub(rhs).unwrap_or(Self::ZERO)
    }

    pub fn checked_mul_u64(self, rhs: u64) -> Option<Self> {
        let mut out = [0u64; 4];
        let mut carry = 0u128;
        let factor = u128::from(rhs);
        for (i, slot) in out.iter_mut().enumerate() {
            let prod = u128::from(self.0[i]) * factor + carry;
            *slot = prod as u64;
            carry = prod >> 64;
        }
        if carry != 0 { None } else { Some(Self(out)) }
    }

    pub fn checked_mul(self, rhs: Self) -> Option<Self> {
        let mut out = [0u64; 4];
        for i in 0..4 {
            let mut carry = 0u128;
            for j in 0..4 {
                let prod = u128::from(self.0[i]) * u128::from(rhs.0[j]);
                if i + j < 4 {
                    let sum = u128::from(out[i + j]) + (prod & u128::from(u64::MAX)) + carry;
                    out[i + j] = sum as u64;
                    carry = (prod >> 64) + (sum >> 64);
                } else if prod != 0 {
                    return None;
                }
            }
            if carry != 0 {
                return None;
            }
        }
        Some(Self(out))
    }

    pub fn div_rem_u64(self, divisor: u64) -> (Self, u64) {
        assert!(divisor != 0, "division by zero");
        let mut q = [0u64; 4];
        let mut rem = 0u128;
        let d = u128::from(divisor);
        for i in (0..4).rev() {
            let cur = (rem << 64) | u128::from(self.0[i]);
            q[i] = (cur / d) as u64;
            rem = cur % d;
        }
        (Self(q), rem as u64)
    }

    pub fn checked_pow10(exp: u8) -> Option<Self> {
        let mut acc = Self::ONE;
        for _ in 0..exp {
            acc = acc.checked_mul_u64(10)?;
        }
        Some(acc)
    }

    /// Parses a canonical unsigned base-10 integer string (`"0"` or `[1-9][0-9]*`).
    pub fn from_canonical_dec_str(raw: &str) -> Result<Self, DecimalParseError> {
        if raw.is_empty() {
            return Err(DecimalParseError::Empty);
        }
        if raw.len() > 1 && raw.starts_with('0') {
            return Err(DecimalParseError::NonCanonicalInteger);
        }
        Self::from_ascii_digits(raw)
    }

    /// Parses an unsigned base-10 digit string (leading zeros permitted internally).
    pub fn from_ascii_digits(raw: &str) -> Result<Self, DecimalParseError> {
        if raw.is_empty() {
            return Err(DecimalParseError::Empty);
        }
        let mut acc = Self::ZERO;
        for b in raw.bytes() {
            if !b.is_ascii_digit() {
                return Err(DecimalParseError::InvalidCharacter);
            }
            let digit = u64::from(b - b'0');
            acc = acc
                .checked_mul_u64(10)
                .and_then(|v| v.checked_add(Self::from_u64(digit)))
                .ok_or(DecimalParseError::Overflow)?;
        }
        Ok(acc)
    }

    pub fn to_dec_string(self) -> String {
        if self.is_zero() {
            return "0".to_owned();
        }
        let mut chunks = Vec::new();
        let mut cur = self;
        const BASE: u64 = 1_000_000_000;
        while !cur.is_zero() {
            let (q, r) = cur.div_rem_u64(BASE);
            chunks.push(r);
            cur = q;
        }
        let mut out = String::new();
        if let Some(top) = chunks.pop() {
            out.push_str(&top.to_string());
        }
        while let Some(c) = chunks.pop() {
            out.push_str(&format!("{c:09}"));
        }
        out
    }

    pub fn to_u128_checked(self) -> Option<u128> {
        if self.0[2] != 0 || self.0[3] != 0 {
            None
        } else {
            Some(u128::from(self.0[0]) | (u128::from(self.0[1]) << 64))
        }
    }

    pub fn to_u64_checked(self) -> Option<u64> {
        if self.0[1] != 0 || self.0[2] != 0 || self.0[3] != 0 {
            None
        } else {
            Some(self.0[0])
        }
    }
}

impl Ord for U256 {
    fn cmp(&self, other: &Self) -> Ordering {
        for i in (0..4).rev() {
            match self.0[i].cmp(&other.0[i]) {
                Ordering::Equal => continue,
                ord => return ord,
            }
        }
        Ordering::Equal
    }
}

impl PartialOrd for U256 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for U256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_dec_string())
    }
}

impl fmt::Debug for U256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "U256({})", self.to_dec_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecimalParseError {
    #[error("amount is empty")]
    Empty,
    #[error("amount edit is incomplete")]
    IncompleteEdit,
    #[error("negative amounts are not allowed")]
    NegativeNotAllowed,
    #[error("ambiguous grouping or locale separator is not allowed")]
    AmbiguousSeparator,
    #[error("amount contains invalid characters")]
    InvalidCharacter,
    #[error("non-canonical integer representation")]
    NonCanonicalInteger,
    #[error("amount has {got} fractional digits; maximum for this asset is {max_decimals}")]
    ExcessPrecision { max_decimals: u8, got: usize },
    #[error("amount exceeds unsigned 256-bit range")]
    Overflow,
}

impl DecimalParseError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Empty => "amount_empty",
            Self::IncompleteEdit => "amount_incomplete",
            Self::NegativeNotAllowed => "amount_negative",
            Self::AmbiguousSeparator => "amount_ambiguous_separator",
            Self::InvalidCharacter => "amount_invalid_character",
            Self::NonCanonicalInteger => "amount_non_canonical",
            Self::ExcessPrecision { .. } => "amount_excess_precision",
            Self::Overflow => "amount_overflow",
        }
    }
}

/// Provenance of decimal precision metadata. Policy comparisons require verified precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PrecisionProvenance {
    VerifiedRegistry,
    VerifiedFixture,
    VerifiedOnChainMetadata,
    UnverifiedMetadata,
}

impl PrecisionProvenance {
    pub const fn is_verified(self) -> bool {
        !matches!(self, Self::UnverifiedMetadata)
    }
}

/// Canonical asset amount using a stable chain+asset identity and exact atomic decimal string.
///
/// Symbols are display hints only and must never be used for equality or policy enforcement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetAmount {
    pub chain_ref: String,
    pub asset_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_symbol: Option<String>,
    pub atomic_decimal: String,
    pub decimals: u8,
    pub precision: PrecisionProvenance,
}

impl AssetAmount {
    pub fn new(
        chain_ref: impl Into<String>,
        asset_id: impl Into<String>,
        display_symbol: Option<String>,
        atomic_decimal: impl Into<String>,
        decimals: u8,
        precision: PrecisionProvenance,
    ) -> Result<Self, DecimalParseError> {
        let atomic_str = atomic_decimal.into();
        let _ = U256::from_canonical_dec_str(&atomic_str)?;
        Ok(Self {
            chain_ref: chain_ref.into(),
            asset_id: asset_id.into(),
            display_symbol,
            atomic_decimal: atomic_str,
            decimals,
            precision,
        })
    }

    pub fn from_u256(
        chain_ref: impl Into<String>,
        asset_id: impl Into<String>,
        display_symbol: Option<String>,
        amount: U256,
        decimals: u8,
        precision: PrecisionProvenance,
    ) -> Self {
        Self {
            chain_ref: chain_ref.into(),
            asset_id: asset_id.into(),
            display_symbol,
            atomic_decimal: amount.to_dec_string(),
            decimals,
            precision,
        }
    }

    pub fn atomic_u256(&self) -> Result<U256, DecimalParseError> {
        U256::from_canonical_dec_str(&self.atomic_decimal)
    }

    pub fn same_asset(&self, other: &Self) -> bool {
        self.chain_ref == other.chain_ref && self.asset_id == other.asset_id
    }

    pub fn is_policy_comparable(&self) -> bool {
        self.precision.is_verified()
    }

    /// Formats the exact display quantity without losing any significant fractional digits.
    pub fn format_exact(&self) -> Result<String, DecimalParseError> {
        let v = self.atomic_u256()?;
        Ok(format_exact_decimal(v, self.decimals, true))
    }

    /// Formats with explicit locale decimal separator without altering semantic identity.
    pub fn format_for_locale(&self, locale: DisplayLocale) -> Result<String, DecimalParseError> {
        let v = self.atomic_u256()?;
        Ok(format_exact_decimal_with_locale(v, self.decimals, locale))
    }

    /// Formats `"<exact_amount> <unit>"` using verified unit label or explicit unverified note.
    pub fn format_with_unit(&self, locale: DisplayLocale) -> Result<String, DecimalParseError> {
        let qty = self.format_for_locale(locale)?;
        match (&self.display_symbol, self.precision.is_verified()) {
            (Some(sym), true) => Ok(format!("{qty} {sym}")),
            (Some(sym), false) => Ok(format!("{qty} {sym} (unverified decimals)")),
            (None, _) => Ok(format!(
                "{} atomic units ({})",
                self.atomic_decimal, self.asset_id
            )),
        }
    }
}

/// Display locale affecting only presentation formatting, never canonical JCS digests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DisplayLocale {
    #[default]
    EnUs,
    DeDe,
    FrFr,
}

impl DisplayLocale {
    pub const fn decimal_separator(self) -> char {
        match self {
            Self::EnUs => '.',
            Self::DeDe | Self::FrFr => ',',
        }
    }
}

/// Parses user-entered decimal text into exact atomic `U256` units.
///
/// Rejects commas/ambiguous separators, scientific notation, whitespace tricks, negative signs,
/// excess fractional digits beyond `decimals`, and `U256` overflow. Preserves incomplete edits
/// (such as `"."` or `"25."`) as `DecimalParseError::IncompleteEdit`.
pub fn parse_checked_decimal(input: &str, decimals: u8) -> Result<U256, DecimalParseError> {
    parse_decimal_with_sep(input, decimals, '.')
}

/// Parses a locale-formatted decimal string (with no grouping separators) back to exact atomic `U256`.
pub fn parse_localized_exact_decimal(
    input: &str,
    decimals: u8,
    locale: DisplayLocale,
) -> Result<U256, DecimalParseError> {
    parse_decimal_with_sep(input, decimals, locale.decimal_separator())
}

fn parse_decimal_with_sep(
    input: &str,
    decimals: u8,
    decimal_sep: char,
) -> Result<U256, DecimalParseError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(DecimalParseError::Empty);
    }
    if trimmed.starts_with('-') {
        return Err(DecimalParseError::NegativeNotAllowed);
    }
    if trimmed.starts_with('+') {
        return Err(DecimalParseError::InvalidCharacter);
    }
    let disallowed_sep = if decimal_sep == '.' { ',' } else { '.' };
    if trimmed.contains(disallowed_sep) || trimmed.contains('_') || trimmed.contains(' ') {
        return Err(DecimalParseError::AmbiguousSeparator);
    }
    if trimmed.contains('e') || trimmed.contains('E') {
        return Err(DecimalParseError::InvalidCharacter);
    }
    let sep_count = trimmed.chars().filter(|&c| c == decimal_sep).count();
    if sep_count > 1 {
        return Err(DecimalParseError::AmbiguousSeparator);
    }
    let (whole_str, frac_str) = match trimmed.split_once(decimal_sep) {
        Some((w, f)) => {
            if w.is_empty() && f.is_empty() {
                return Err(DecimalParseError::IncompleteEdit);
            }
            if f.is_empty() {
                return Err(DecimalParseError::IncompleteEdit);
            }
            (w, f)
        }
        None => (trimmed, ""),
    };
    if !whole_str.bytes().all(|b| b.is_ascii_digit())
        || !frac_str.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(DecimalParseError::InvalidCharacter);
    }
    if frac_str.len() > usize::from(decimals) {
        return Err(DecimalParseError::ExcessPrecision {
            max_decimals: decimals,
            got: frac_str.len(),
        });
    }
    let whole_u256 = if whole_str.is_empty() {
        U256::ZERO
    } else {
        U256::from_ascii_digits(whole_str)?
    };
    let scale = U256::checked_pow10(decimals).ok_or(DecimalParseError::Overflow)?;
    let scaled_whole = whole_u256
        .checked_mul(scale)
        .ok_or(DecimalParseError::Overflow)?;
    if frac_str.is_empty() {
        return Ok(scaled_whole);
    }
    let pad = usize::from(decimals) - frac_str.len();
    let frac_u256 = U256::from_ascii_digits(frac_str)?;
    let frac_scale = U256::checked_pow10(pad as u8).ok_or(DecimalParseError::Overflow)?;
    let scaled_frac = frac_u256
        .checked_mul(frac_scale)
        .ok_or(DecimalParseError::Overflow)?;
    scaled_whole
        .checked_add(scaled_frac)
        .ok_or(DecimalParseError::Overflow)
}

/// Formats an atomic `U256` into an exact decimal string without truncation or rounding.
///
/// When `trim_trailing_zeros` is true, `"25000000"` @ 6 decimals renders as `"25"` and
/// `"25000001"` @ 6 decimals renders as `"25.000001"` (all 6 fractional digits preserved).
pub fn format_exact_decimal(value: U256, decimals: u8, trim_trailing_zeros: bool) -> String {
    format_decimal_with_sep(value, decimals, trim_trailing_zeros, '.')
}

/// Formats an atomic `U256` with the locale's decimal separator and zero precision loss.
pub fn format_exact_decimal_with_locale(
    value: U256,
    decimals: u8,
    locale: DisplayLocale,
) -> String {
    format_decimal_with_sep(value, decimals, true, locale.decimal_separator())
}

fn format_decimal_with_sep(
    value: U256,
    decimals: u8,
    trim_trailing_zeros: bool,
    sep: char,
) -> String {
    let raw = value.to_dec_string();
    let d = usize::from(decimals);
    if d == 0 {
        return raw;
    }
    let (whole, frac) = if raw.len() <= d {
        let zeros = "0".repeat(d - raw.len());
        ("0".to_owned(), format!("{zeros}{raw}"))
    } else {
        let split = raw.len() - d;
        (raw[..split].to_owned(), raw[split..].to_owned())
    };
    let frac_out = if trim_trailing_zeros {
        frac.trim_end_matches('0')
    } else {
        frac.as_str()
    };
    if frac_out.is_empty() {
        whole
    } else {
        format!("{whole}{sep}{frac_out}")
    }
}
