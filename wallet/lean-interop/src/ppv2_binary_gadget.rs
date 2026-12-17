//! Executable `GF(2)` binary-field ripple-carry constraint gadget for Privacy Pools v2
//! `ValueConservation(1, 2)` (`61fac03`).
//!
//! Bit-for-bit Rust twin of `formal/lean/CloakPPv2/BinaryCarryGadget.lean`:
//! - Encodes 128-bit amounts as explicit Boolean wires (`w ∈ {0, 1}`) and explicit 129-bit
//!   carry-witness vectors (`carry1`, `carry2`), verifying all 256 degree-2 `GF(2)`
//!   full-adder polynomial equations, 4 boundary carry constraints (`c[0] = c[128] = 0`),
//!   and AW-L-01 output-label inheritance.
//! - Under `--features leanpcs-whir`, commits and opens the packed witness polynomial via
//!   upstream `pcs_claim`, honestly reporting `EvidenceLevel::PcsOpeningVerified` (never
//!   claiming zero-knowledge or full `Transact(1, 2)` `ApplicationRelationVerified`).

use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};

use crate::{InteropError, hex0x};
#[cfg(feature = "leanpcs-whir")]
use crate::{
    prover::{UpstreamWhirProofTelemetry, commit_open_verify_whir},
    spec_profile::SpecFingerprint,
    traits::WitnessClassification,
};

pub const AMOUNT_BITS: usize = 128;
pub const CARRY_BITS: usize = 129;
pub const GF2_FULL_ADDER_CONSTRAINTS: usize = 256;
pub const BOUNDARY_CARRY_CONSTRAINTS: usize = 4;

#[inline]
pub const fn full_adder_sum(a: u8, b: u8, cin: u8) -> u8 {
    (a ^ b) ^ cin
}

#[inline]
pub const fn full_adder_carry(a: u8, b: u8, cin: u8) -> u8 {
    (a & b) ^ (cin & (a ^ b))
}

pub fn u128_to_le_bits(val: u128) -> Vec<u8> {
    (0..AMOUNT_BITS).map(|i| ((val >> i) & 1) as u8).collect()
}

fn check_boolean_wires(tag: &str, bits: &[u8], expected_len: usize) -> Result<(), InteropError> {
    if bits.len() != expected_len {
        return Err(InteropError::VerifierPrecheckFailed(format!(
            "{tag}: expected {expected_len} bit wires, got {}",
            bits.len()
        )));
    }
    if let Some((i, &b)) = bits.iter().enumerate().find(|(_, b)| **b > 1) {
        return Err(InteropError::VerifierPrecheckFailed(format!(
            "{tag}: non-Boolean wire value {b} at bit {i} violates w*(w+1)=0 in GF(2)"
        )));
    }
    Ok(())
}

pub fn le_bits_to_u128(bits: &[u8]) -> Result<u128, InteropError> {
    check_boolean_wires("amount", bits, AMOUNT_BITS)?;
    Ok(bits
        .iter()
        .enumerate()
        .fold(0u128, |acc, (i, &b)| acc | (u128::from(b) << i)))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryCarryWitness1x2 {
    pub in_val_bits: Vec<u8>,
    pub out_val0_bits: Vec<u8>,
    pub out_val1_bits: Vec<u8>,
    pub amount_out_bits: Vec<u8>,
    pub partial_sum_bits: Vec<u8>,
    pub carry1_bits: Vec<u8>,
    pub carry2_bits: Vec<u8>,
    pub in_label: String,
    pub out_label0: String,
    pub out_label1: String,
}

impl BinaryCarryWitness1x2 {
    fn bit_wires(&self) -> [&[u8]; 7] {
        [
            &self.in_val_bits,
            &self.out_val0_bits,
            &self.out_val1_bits,
            &self.amount_out_bits,
            &self.partial_sum_bits,
            &self.carry1_bits,
            &self.carry2_bits,
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BinaryCarryAudit {
    pub in_val: u128,
    pub out_val0: u128,
    pub out_val1: u128,
    pub amount_out: u128,
    pub partial_sum: u128,
    pub boolean_wires_checked: usize,
    pub gf2_full_adder_constraints_checked: usize,
    pub boundary_carry_constraints_checked: usize,
    pub label_constraints_checked: usize,
    pub witness_digest_hex: String,
}

fn synth_ripple_carry_128(a: &[u8], b: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut sum = Vec::with_capacity(AMOUNT_BITS);
    let mut carry = Vec::with_capacity(CARRY_BITS);
    carry.push(0u8);
    for i in 0..AMOUNT_BITS {
        let cin = carry[i];
        sum.push(full_adder_sum(a[i], b[i], cin));
        carry.push(full_adder_carry(a[i], b[i], cin));
    }
    (sum, carry)
}

fn check_ripple_carry_128(
    tag: &str,
    a: &[u8],
    b: &[u8],
    sum: &[u8],
    carry: &[u8],
) -> Result<(), InteropError> {
    check_boolean_wires(tag, carry, CARRY_BITS)?;
    if carry[0] != 0 || carry[AMOUNT_BITS] != 0 {
        return Err(InteropError::VerifierPrecheckFailed(format!(
            "{tag}: boundary carry violation (c[0]={}, c[128]={})",
            carry[0], carry[AMOUNT_BITS]
        )));
    }
    for i in 0..AMOUNT_BITS {
        if sum[i] != full_adder_sum(a[i], b[i], carry[i])
            || carry[i + 1] != full_adder_carry(a[i], b[i], carry[i])
        {
            return Err(InteropError::VerifierPrecheckFailed(format!(
                "{tag}: GF(2) full-adder constraint failed at bit {i}"
            )));
        }
    }
    Ok(())
}

pub fn synthesize_1x2_carry_witness(
    in_val: u128,
    out_val0: u128,
    out_val1: u128,
    amount_out: u128,
    in_label: impl Into<String>,
    out_label0: impl Into<String>,
    out_label1: impl Into<String>,
) -> Result<BinaryCarryWitness1x2, InteropError> {
    let o0 = u128_to_le_bits(out_val0);
    let o1 = u128_to_le_bits(out_val1);
    let ao = u128_to_le_bits(amount_out);
    let (partial_sum_bits, carry1_bits) = synth_ripple_carry_128(&o0, &o1);
    let (_sum2, carry2_bits) = synth_ripple_carry_128(&partial_sum_bits, &ao);
    let witness = BinaryCarryWitness1x2 {
        in_val_bits: u128_to_le_bits(in_val),
        out_val0_bits: o0,
        out_val1_bits: o1,
        amount_out_bits: ao,
        partial_sum_bits,
        carry1_bits,
        carry2_bits,
        in_label: in_label.into(),
        out_label0: out_label0.into(),
        out_label1: out_label1.into(),
    };
    let _ = verify_1x2_carry_witness(&witness)?;
    Ok(witness)
}

pub fn verify_1x2_carry_witness(
    w: &BinaryCarryWitness1x2,
) -> Result<BinaryCarryAudit, InteropError> {
    let in_val = le_bits_to_u128(&w.in_val_bits)?;
    let out_val0 = le_bits_to_u128(&w.out_val0_bits)?;
    let out_val1 = le_bits_to_u128(&w.out_val1_bits)?;
    let amount_out = le_bits_to_u128(&w.amount_out_bits)?;
    let partial_sum = le_bits_to_u128(&w.partial_sum_bits)?;

    check_ripple_carry_128(
        "adder1(out0+out1)",
        &w.out_val0_bits,
        &w.out_val1_bits,
        &w.partial_sum_bits,
        &w.carry1_bits,
    )?;
    check_ripple_carry_128(
        "adder2(partial+amountOut)",
        &w.partial_sum_bits,
        &w.amount_out_bits,
        &w.in_val_bits,
        &w.carry2_bits,
    )?;

    if w.in_label.trim().is_empty() || w.out_label0 != w.in_label || w.out_label1 != w.in_label {
        return Err(InteropError::VerifierPrecheckFailed(
            "AW-L-01 output label inheritance constraint failed".to_string(),
        ));
    }

    let mut hasher = Keccak256::new();
    hasher.update(b"cloak/ppv2-gf2-carry-1x2/v1:");
    for slice in w.bit_wires() {
        hasher.update(slice);
    }
    for lbl in [&w.in_label, &w.out_label0, &w.out_label1] {
        hasher.update((lbl.len() as u32).to_be_bytes());
        hasher.update(lbl.as_bytes());
    }
    let digest: [u8; 32] = hasher.finalize().into();

    Ok(BinaryCarryAudit {
        in_val,
        out_val0,
        out_val1,
        amount_out,
        partial_sum,
        boolean_wires_checked: AMOUNT_BITS * 5 + CARRY_BITS * 2,
        gf2_full_adder_constraints_checked: GF2_FULL_ADDER_CONSTRAINTS,
        boundary_carry_constraints_checked: BOUNDARY_CARRY_CONSTRAINTS,
        label_constraints_checked: 2,
        witness_digest_hex: hex0x(digest),
    })
}

pub fn pack_carry_witness_words(w: &BinaryCarryWitness1x2) -> Result<Vec<u64>, InteropError> {
    let audit = verify_1x2_carry_witness(w)?;
    let mut words = Vec::with_capacity(20);
    let mut pack_bits = |bits: &[u8]| {
        for chunk in bits.chunks(64) {
            let mut acc = 0u64;
            for (i, &b) in chunk.iter().enumerate() {
                acc |= u64::from(b) << i;
            }
            words.push(acc);
        }
    };
    for wire in w.bit_wires() {
        pack_bits(wire);
    }
    let digest_bytes = hex::decode(audit.witness_digest_hex.trim_start_matches("0x"))
        .map_err(|e| InteropError::InvalidEnvelope(e.to_string()))?;
    for chunk in digest_bytes.as_chunks::<8>().0 {
        words.push(u64::from_le_bytes(*chunk));
    }
    Ok(words)
}

#[cfg(feature = "leanpcs-whir")]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CarryGadgetWhirOpening {
    pub audit: BinaryCarryAudit,
    #[serde(flatten)]
    pub whir: UpstreamWhirProofTelemetry,
}

#[cfg(feature = "leanpcs-whir")]
pub fn prove_1x2_carry_witness_whir_opening(
    spec: &SpecFingerprint,
    classification: WitnessClassification,
    witness: &BinaryCarryWitness1x2,
    num_variables: u8,
) -> Result<CarryGadgetWhirOpening, InteropError> {
    let mut audit_out = None;
    let whir = commit_open_verify_whir(
        spec,
        classification,
        num_variables,
        "PPv2 GF(2) carry WHIR opening is non-ZK; real wallet notes are blocked",
        concat!(
            "Local GF(2) ValueConservation(1,2) carry constraints checked + ",
            "upstream WHIR opening verified over packed witness ",
            "(NOT ZK, NOT full Transact(1,2) ApplicationRelationVerified)",
        )
        .to_string(),
        |n| {
            let audit = verify_1x2_carry_witness(witness)?;
            let packed = pack_carry_witness_words(witness)?;
            let mut words = vec![primitives::field::F64(0); 1usize << n];
            for (idx, &w) in packed.iter().enumerate() {
                words[idx] = primitives::field::F64(w);
            }
            let mut fs_seed = Keccak256::new();
            fs_seed.update(b"cloak/ppv2-carry-whir-eval/v1:");
            fs_seed.update(spec.canonical_digest());
            fs_seed.update(audit.witness_digest_hex.as_bytes());
            let mut state: [u8; 32] = fs_seed.finalize().into();
            let point = (0..n)
                .map(|j| {
                    let mut h = Keccak256::new();
                    h.update(state);
                    h.update((j as u32).to_be_bytes());
                    state = h.finalize().into();
                    primitives::field::F192::new(
                        u64::from_le_bytes(state[0..8].try_into().unwrap()),
                        u64::from_le_bytes(state[8..16].try_into().unwrap()),
                        u64::from_le_bytes(state[16..24].try_into().unwrap()),
                    )
                })
                .collect();
            audit_out = Some(audit);
            Ok((words, point))
        },
    )?;
    Ok(CarryGadgetWhirOpening {
        audit: audit_out.expect("audit computed in build_inputs"),
        whir,
    })
}
