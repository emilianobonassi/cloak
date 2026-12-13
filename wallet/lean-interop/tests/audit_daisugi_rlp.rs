use cloak_lean_interop::{
    daisugi_rlp::{DaisugiFrameTx, DaisugiMempoolWrapper, DaisugiWrapperContent},
    envelope::DependencyTriple,
};

#[test]
fn direct_witnesses_sort_aligned_with_deps_and_reject_conflicting_duplicates() {
    let tx = DaisugiFrameTx {
        chain_id: 701_563_864, nonce_keys: Some(vec![]), nonce: 0, sender: [0x11; 20],
        frames: vec![], signatures: vec![], max_fee_per_gas: 1, max_priority_fee_per_gas: 1,
        blob_versioned_hashes: vec![],
    };
    let d_lo = DependencyTriple { scheme: 0x10, data_hash: [0x01; 32], verification_key_hash: [0xaa; 32] };
    let d_hi = DependencyTriple { scheme: 0x10, data_hash: [0xff; 32], verification_key_hash: [0xbb; 32] };
    let (w_lo, w_hi) = (vec![0x11; 32], vec![0x99; 32]);
    let sorted = DaisugiMempoolWrapper {
        transactions: vec![tx.clone()], deps: vec![d_lo.clone(), d_hi.clone()],
        content: DaisugiWrapperContent::DirectWitnesses(vec![w_lo.clone(), w_hi.clone()]),
    }.encode_rlp().unwrap();
    let unsorted = DaisugiMempoolWrapper {
        transactions: vec![tx.clone()], deps: vec![d_hi, d_lo.clone()],
        content: DaisugiWrapperContent::DirectWitnesses(vec![w_hi.clone(), w_lo.clone()]),
    }.encode_rlp().unwrap();
    assert_eq!(sorted, unsorted, "unsorted DirectWitnesses must stay aligned with their deps");
    let conflict = DaisugiMempoolWrapper {
        transactions: vec![tx], deps: vec![d_lo.clone(), d_lo],
        content: DaisugiWrapperContent::DirectWitnesses(vec![w_lo, w_hi]),
    };
    assert!(conflict.encode_rlp().is_err(), "conflicting duplicate dep witnesses must fail closed");
}
