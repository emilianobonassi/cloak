//! Byte-exact RLP encoder for Nethermind `feature/eip8288-lean` (`af50ed19` — live on
//! `daisugi-devnet-0`) EIP-8141 Frame Transactions (`type 0x06`) and EIP-8288
//! `eth_sendProofWrapper` `MempoolWrapper` payloads.
//!
//! Verified directly against:
//! - `Nethermind.Serialization.Rlp/TxDecoders/FrameTxDecoder.cs`
//! - `Nethermind.Serialization.Rlp/TxFrameDecoder.cs`
//! - `Nethermind.Consensus/ProofAggregation/MempoolWrapperDecoder.cs`
//! - `Nethermind.Core/Eip8288Constants.cs`

use sha3::{Digest, Keccak256};

use crate::{InteropError, envelope::DependencyTriple};

/// EIP-8141 Frame Transaction type byte.
pub const FRAME_TX_TYPE: u8 = 0x06;
/// EIP-8288 dependency-verification frame mode in Nethermind `af50ed19`.
pub const DEP_VERIFY_FRAME_MODE: u8 = 4;
/// EIP-8141 standard execution frame modes.
pub const FRAME_MODE_DEFAULT: u8 = 0;
pub const FRAME_MODE_VERIFY: u8 = 1;
pub const FRAME_MODE_SENDER: u8 = 2;
/// EIP-8288 dependency triple length: `31 zero bytes || scheme (1B) || data_hash (32B) || vk_hash (32B)`.
pub const DEPENDENCY_TRIPLE_LEN: usize = 96;
/// Mode 0 (direct witnesses) vs Mode 1 (recursive STARK) in `MempoolWrapperDecoder.cs`.
pub const WRAPPER_MODE_DIRECT: u8 = 0;
pub const WRAPPER_MODE_RECURSIVE: u8 = 1;

/// One EIP-8141 frame tuple: `[mode, flags, target, [execution_gas, state_gas], value, data]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaisugiFrame {
    pub mode: u8,
    pub flags: u8,
    /// `None` encodes as empty byte string (`0x80`), resolving to `tx.sender`.
    pub target: Option<[u8; 20]>,
    pub execution_gas_limit: u64,
    pub state_gas_limit: u64,
    pub value_wei: u128,
    pub data: Vec<u8>,
}

/// One EIP-8141 frame signature tuple: `[scheme, signer, msg, signature]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaisugiFrameSignature {
    pub scheme: u8,
    pub signer: Option<[u8; 20]>,
    pub msg: Vec<u8>,
    pub signature: Vec<u8>,
}

/// Complete EIP-8141 Frame Transaction (`0x06`) matching Nethermind `af50ed19`.
///
/// When `nonce_keys` is `Some(keys)`, encodes EIP-8250 keyed-nonce payload:
/// `[chain_id, nonce_keys, nonce_seq, sender, frames, signatures, fees, blob_versioned_hashes]`.
/// Daisugi `devnet-0` activates EIP-8250 from genesis and rejects legacy (`None`) nonces;
/// pass `Some(vec![])` for the account-nonce domain or `Some(vec![key_0, ...])` (strictly
/// increasing 32-byte big-endian UInt256 keys) for keyed `NONCE_MANAGER` slots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaisugiFrameTx {
    pub chain_id: u64,
    pub nonce_keys: Option<Vec<[u8; 32]>>,
    pub nonce: u64,
    pub sender: [u8; 20],
    pub frames: Vec<DaisugiFrame>,
    pub signatures: Vec<DaisugiFrameSignature>,
    pub max_fee_per_gas: u128,
    pub max_priority_fee_per_gas: u128,
    pub blob_versioned_hashes: Vec<[u8; 32]>,
}

/// Encodes a single 96-byte EIP-8288 dependency triple:
/// `31 zero bytes || scheme || data_hash (32B) || vk_hash (32B)`.
pub fn encode_dep_triple_96(dep: &DependencyTriple) -> [u8; DEPENDENCY_TRIPLE_LEN] {
    let mut out = [0u8; DEPENDENCY_TRIPLE_LEN];
    out[31] = dep.scheme;
    out[32..64].copy_from_slice(&dep.data_hash);
    out[64..96].copy_from_slice(&dep.verification_key_hash);
    out
}

/// Exact per-scheme verification gas constants in Nethermind `Eip8288Constants.cs`.
pub const LEAN_SPHINCS_VERIFICATION_GAS: u64 = 3_000;
pub const LEAN_STARK_VERIFICATION_GAS: u64 = 30_000;

pub(crate) fn encode_dep_verify_payload(triples: &[DependencyTriple], include_scheme_12: bool) -> (Vec<u8>, u64) {
    let mut data = Vec::with_capacity(triples.len() * DEPENDENCY_TRIPLE_LEN);
    let mut exec_gas = 0u64;
    for t in triples {
        data.extend_from_slice(&encode_dep_triple_96(t));
        exec_gas = exec_gas.saturating_add(match t.scheme {
            0x10 => LEAN_SPHINCS_VERIFICATION_GAS,
            0x11 => LEAN_STARK_VERIFICATION_GAS,
            0x12 if include_scheme_12 => LEAN_STARK_VERIFICATION_GAS,
            _ => 0,
        });
    }
    (data, exec_gas)
}

impl DaisugiFrame {
    /// Computes the exact EIP-8288 `DepVerifyFrameMode` gas limit required by Nethermind:
    /// sum of per-scheme verification gas (`3_000` for `0x10`, `30_000` for `0x11`).
    pub fn expected_dep_verify_gas(triples: &[DependencyTriple]) -> u64 {
        encode_dep_verify_payload(triples, false).1
    }

    /// Builds a `DEP_VERIFY_FRAME_MODE` (`mode = 4`) frame carrying one or more 96-byte triples
    /// with the exact EIP-8288 per-scheme verification gas sum.
    pub fn dep_verify(triples: &[DependencyTriple]) -> Self {
        let (data, execution_gas_limit) = encode_dep_verify_payload(triples, false);
        Self {
            mode: DEP_VERIFY_FRAME_MODE,
            flags: 0,
            target: None,
            execution_gas_limit,
            state_gas_limit: 0,
            value_wei: 0,
            data,
        }
    }

    /// Builds a `DEP_VERIFY_FRAME_MODE` (`mode = 4`) frame for a single `leanSPHINCS` (`0x10`)
    /// signature dependency whose `data_hash` resolves to `compute_sig_hash(tx)`.
    pub fn dep_verify_lean_sphincs(pk: [u8; 32]) -> Self {
        Self::dep_verify(&[DependencyTriple {
            scheme: 0x10,
            data_hash: [0u8; 32],
            verification_key_hash: pk,
        }])
    }

    pub fn rlp_encode(&self) -> Vec<u8> {
        rlp_encode_frame_tuple(self.mode, self.flags, self.target, self.execution_gas_limit, self.state_gas_limit, self.value_wei, rlp_bytes(&self.data))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn encode_eip2718_frame_envelope(
    chain_id: u64,
    nonce_keys: Option<&[[u8; 32]]>,
    nonce: u64,
    sender: &[u8; 20],
    frames_rlp: Vec<Vec<u8>>,
    sigs_rlp: Option<Vec<Vec<u8>>>,
    max_fee_per_gas: u128,
    max_priority_fee_per_gas: u128,
    blob_versioned_hashes: &[[u8; 32]],
) -> Vec<u8> {
    let mut fields = Vec::with_capacity(8);
    fields.push(rlp_u64(chain_id));
    if let Some(keys) = nonce_keys {
        let keys_rlp: Vec<Vec<u8>> = keys.iter().map(rlp_u256_be).collect();
        fields.push(rlp_list(&keys_rlp));
    }
    fields.push(rlp_u64(nonce));
    fields.push(rlp_bytes(sender));
    fields.push(rlp_list(&frames_rlp));
    if let Some(sigs) = sigs_rlp {
        fields.push(rlp_list(&sigs));
    }
    fields.push(rlp_list(&[rlp_u128(max_fee_per_gas), rlp_u128(max_priority_fee_per_gas)]));
    let blobs_rlp: Vec<Vec<u8>> = blob_versioned_hashes.iter().map(|h| rlp_bytes(h)).collect();
    fields.push(rlp_list(&blobs_rlp));
    let body = rlp_list(&fields);
    let mut out = Vec::with_capacity(1 + body.len());
    out.push(FRAME_TX_TYPE);
    out.extend_from_slice(&body);
    out
}

pub(crate) fn rlp_encode_frame_tuple(mode: u8, flags: u8, target: Option<[u8; 20]>, exec_gas: u64, state_gas: u64, value_wei: u128, data_rlp: Vec<u8>) -> Vec<u8> {
    rlp_list(&[
        rlp_u64(u64::from(mode)), rlp_u64(u64::from(flags)),
        target.map_or_else(|| rlp_bytes(&[]), |a| rlp_bytes(&a)),
        rlp_list(&[rlp_u64(exec_gas), rlp_u64(state_gas)]),
        rlp_u128(value_wei), data_rlp,
    ])
}

impl DaisugiFrameSignature {
    pub fn rlp_encode(&self, elide_canonical_sig: bool) -> Vec<u8> {
        let mut items = Vec::with_capacity(4);
        items.push(rlp_u64(u64::from(self.scheme)));
        match self.signer {
            Some(addr) => items.push(rlp_bytes(&addr)),
            None => items.push(rlp_bytes(&[])),
        }
        items.push(rlp_bytes(&self.msg));
        if elide_canonical_sig && self.msg.is_empty() {
            // EIPs#12502: canonical sig_hash commits to signature length, not signature bytes.
            items.push(rlp_u64(self.signature.len() as u64));
        } else {
            items.push(rlp_bytes(&self.signature));
        }
        rlp_list(&items)
    }
}

impl DaisugiFrameTx {
    /// Encodes `0x06 || RLP([chain_id, nonce_keys?, nonce_seq, sender, frames, signatures, fees, blob_versioned_hashes])`.
    pub fn encode_eip2718(&self, for_signing: bool) -> Vec<u8> {
        let frames_rlp = self.frames.iter().map(DaisugiFrame::rlp_encode).collect();
        let sigs_rlp = self.signatures.iter().map(|s| s.rlp_encode(for_signing)).collect();
        encode_eip2718_frame_envelope(
            self.chain_id,
            self.nonce_keys.as_deref(),
            self.nonce,
            &self.sender,
            frames_rlp,
            Some(sigs_rlp),
            self.max_fee_per_gas,
            self.max_priority_fee_per_gas,
            &self.blob_versioned_hashes,
        )
    }

    /// Consensus transaction hash: `keccak256(0x06 || rlp_payload)`.
    pub fn tx_hash(&self) -> [u8; 32] {
        Keccak256::digest(self.encode_eip2718(false)).into()
    }

    /// Canonical EIP-8141 `compute_sig_hash(tx)`: `keccak256(0x06 || rlp_for_signing)`.
    pub fn compute_sig_hash(&self) -> [u8; 32] {
        Keccak256::digest(self.encode_eip2718(true)).into()
    }
}

/// Proof content of a Nethermind `MempoolWrapper` (`ModeDirect = 0` or `ModeRecursive = 1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaisugiWrapperContent {
    /// Mode `0`: one raw witness byte string per dependency in `deps`.
    DirectWitnesses(Vec<Vec<u8>>),
    /// Mode `1`: single recursive STARK proof byte string.
    RecursiveStark(Vec<u8>),
}

/// Canonical EIP-8288 `eth_sendProofWrapper` RLP container matching
/// `Nethermind.Consensus/ProofAggregation/MempoolWrapperDecoder.cs`:
/// `RLP([ [tx_bytes, ...], mode, [ [dep_96B, ...], proof_content ] ])`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaisugiMempoolWrapper {
    pub transactions: Vec<DaisugiFrameTx>,
    pub deps: Vec<DependencyTriple>,
    pub content: DaisugiWrapperContent,
}

impl DaisugiMempoolWrapper {
    /// Builds a `ModeDirect` wrapper for a single `leanSPHINCS` (`0x10`) signed frame tx.
    pub fn single_direct_witness(
        tx: DaisugiFrameTx,
        sig_hash: [u8; 32],
        pk: [u8; 32],
        signature: &[u8],
    ) -> Self {
        let mut witness = Vec::with_capacity(32 + signature.len());
        witness.extend_from_slice(&pk);
        witness.extend_from_slice(signature);
        Self {
            transactions: vec![tx],
            deps: vec![DependencyTriple {
                scheme: 0x10,
                data_hash: sig_hash,
                verification_key_hash: pk,
            }],
            content: DaisugiWrapperContent::DirectWitnesses(vec![witness]),
        }
    }

    pub fn encode_rlp(&self) -> Result<Vec<u8>, InteropError> {
        if self.transactions.is_empty() {
            return Err(InteropError::InvalidEnvelope(
                "MempoolWrapper must carry at least one transaction".to_string(),
            ));
        }
        // MempoolWrapperDecoder enforces strictly ascending tx-hash order!
        let mut encoded_txs: Vec<([u8; 32], Vec<u8>)> = self
            .transactions
            .iter()
            .map(|tx| {
                let bytes = tx.encode_eip2718(false);
                let hash: [u8; 32] = Keccak256::digest(&bytes).into();
                (hash, bytes)
            })
            .collect();
        encoded_txs.sort_by_key(|a| a.0);
        for pair in encoded_txs.windows(2) {
            if pair[0].0 == pair[1].0 {
                return Err(InteropError::InvalidEnvelope(
                    "duplicate transaction in MempoolWrapper".to_string(),
                ));
            }
        }
        let tx_list_items: Vec<Vec<u8>> = encoded_txs
            .into_iter()
            .map(|(_, bytes)| rlp_bytes(&bytes))
            .collect();

        let check_scheme = |d: &DependencyTriple| -> Result<(), InteropError> {
            if d.scheme != 0x10 && d.scheme != 0x11 {
                return Err(InteropError::InvalidEnvelope(format!(
                    "Daisugi MempoolWrapper only allows scheme 0x10 or 0x11, got 0x{:02x}",
                    d.scheme
                )));
            }
            Ok(())
        };

        let (dep_items, mode_byte, proof_content_rlp) = match &self.content {
            DaisugiWrapperContent::DirectWitnesses(witnesses) => {
                if witnesses.len() != self.deps.len() {
                    return Err(InteropError::InvalidEnvelope(format!(
                        "ModeDirect witness count {} != deps count {}",
                        witnesses.len(),
                        self.deps.len()
                    )));
                }
                let mut pairs: Vec<(&DependencyTriple, &Vec<u8>)> =
                    self.deps.iter().zip(witnesses.iter()).collect();
                pairs.sort_by_key(|(a, _)| *a);
                let mut deduped: Vec<(&DependencyTriple, &Vec<u8>)> = Vec::with_capacity(pairs.len());
                for (dep, w) in pairs {
                    check_scheme(dep)?;
                    if let Some((prev_dep, prev_w)) = deduped.last() && *prev_dep == dep {
                        if *prev_w != w {
                            return Err(InteropError::InvalidEnvelope(
                                "duplicate dependency triple has conflicting direct witnesses".to_string(),
                            ));
                        }
                        continue;
                    }
                    deduped.push((dep, w));
                }
                let dep_items: Vec<Vec<u8>> = deduped.iter().map(|(d, _)| rlp_bytes(&encode_dep_triple_96(d))).collect();
                let w_items: Vec<Vec<u8>> = deduped.iter().map(|(_, w)| rlp_bytes(w)).collect();
                (dep_items, WRAPPER_MODE_DIRECT, rlp_list(&w_items))
            }
            DaisugiWrapperContent::RecursiveStark(stark) => {
                let mut sorted_deps = self.deps.clone();
                sorted_deps.sort();
                sorted_deps.dedup();
                for d in &sorted_deps {
                    check_scheme(d)?;
                }
                let dep_items: Vec<Vec<u8>> = sorted_deps.iter().map(|d| rlp_bytes(&encode_dep_triple_96(d))).collect();
                (dep_items, WRAPPER_MODE_RECURSIVE, rlp_bytes(stark))
            }
        };

        let content_seq = rlp_list(&[rlp_list(&dep_items), proof_content_rlp]);
        Ok(rlp_list(&[
            rlp_list(&tx_list_items),
            rlp_u64(u64::from(mode_byte)),
            content_seq,
        ]))
    }
}

// ---------------------------------------------------------------------------
// Minimal, auditable canonical RLP primitives (zero extra dependencies)
// ---------------------------------------------------------------------------

pub fn rlp_bytes(bytes: &[u8]) -> Vec<u8> {
    if bytes.len() == 1 && bytes[0] < 0x80 {
        return vec![bytes[0]];
    }
    let mut out = Vec::with_capacity(9 + bytes.len());
    encode_length(&mut out, bytes.len(), 0x80);
    out.extend_from_slice(bytes);
    out
}

fn rlp_be_uint(be: &[u8]) -> Vec<u8> {
    match be.iter().position(|&b| b != 0) {
        None => vec![0x80],
        Some(first_nz) => rlp_bytes(&be[first_nz..]),
    }
}

pub fn rlp_u64(val: u64) -> Vec<u8> {
    rlp_be_uint(&val.to_be_bytes())
}

pub fn rlp_u128(val: u128) -> Vec<u8> {
    rlp_be_uint(&val.to_be_bytes())
}

/// Canonical RLP encoding of a 256-bit unsigned integer (big-endian minimal bytes).
pub fn rlp_u256_be(be: &[u8; 32]) -> Vec<u8> {
    rlp_be_uint(be)
}

pub fn rlp_list(encoded_items: &[Vec<u8>]) -> Vec<u8> {
    let payload_len: usize = encoded_items.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(9 + payload_len);
    encode_length(&mut out, payload_len, 0xc0);
    for item in encoded_items {
        out.extend_from_slice(item);
    }
    out
}

fn encode_length(out: &mut Vec<u8>, len: usize, offset: u8) {
    if len <= 55 {
        out.push(offset + len as u8);
    } else {
        let be = (len as u64).to_be_bytes();
        let first_nz = be.iter().position(|&b| b != 0).unwrap_or(7);
        let len_bytes = &be[first_nz..];
        out.push(offset + 55 + len_bytes.len() as u8);
        out.extend_from_slice(len_bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_canonical_nethermind_mempool_wrapper_rlp_prefix_and_96b_triple() {
        let dep_zero = DependencyTriple {
            scheme: 0x10,
            data_hash: [0u8; 32], // zero data_hash resolves to compute_sig_hash(tx)
            verification_key_hash: [0xaa; 32],
        };
        let tx = DaisugiFrameTx {
            chain_id: 701_563_864,
            nonce_keys: Some(vec![]),
            nonce: 0,
            sender: [0x11; 20],
            frames: vec![DaisugiFrame::dep_verify(&[dep_zero])],
            signatures: vec![],
            max_fee_per_gas: 2_000_000_000,
            max_priority_fee_per_gas: 1_000_000_000,
            blob_versioned_hashes: vec![],
        };
        let sig_hash = tx.compute_sig_hash();
        let resolved_dep = DependencyTriple {
            scheme: 0x10,
            data_hash: sig_hash,
            verification_key_hash: [0xaa; 32],
        };
        let wrapper = DaisugiMempoolWrapper {
            transactions: vec![tx],
            deps: vec![resolved_dep],
            content: DaisugiWrapperContent::DirectWitnesses(vec![vec![0x42; 64]]),
        };
        let encoded = wrapper.encode_rlp().unwrap();
        // Outer RLP sequence prefix MUST be in 0xc0..=0xff (Nethermind MempoolWrapperDecoder).
        assert!(encoded[0] >= 0xc0);
        // 96-byte triple layout check
        let t96 = encode_dep_triple_96(&DependencyTriple {
            scheme: 0x10,
            data_hash: [0x22; 32],
            verification_key_hash: [0x33; 32],
        });
        assert_eq!(t96.len(), 96);
        assert!(t96[..31].iter().all(|&b| b == 0));
        assert_eq!(t96[31], 0x10);
    }
}
