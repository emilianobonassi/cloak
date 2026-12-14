//! Shared cross-platform Zama Confidential Tokens (`Private → Zama`) domain.
//!
//! Strictly compile-time gated (`#[cfg(feature = "dev-private-funds")]`), Sepolia-only unless
//! explicitly built with `CLOAK_ZAMA_MAINNET_AUDITED`, and excluded from production releases.

pub mod journal;
pub mod mcp;
pub mod policy;
pub mod registry;
pub mod signer;

pub use journal::{
    ZAMA_MAX_OPERATIONS, ZAMA_MAX_PROPOSALS, ZamaAccessGrantRequest, ZamaAgentBalanceGrant,
    ZamaAgentProposal, ZamaApprovalIntent, ZamaAuthorizeOutcome, ZamaExecuteRequest, ZamaJournal,
    ZamaOperationKind, ZamaOperationPhase, ZamaOperationRecord, ZamaProposalStatus,
    advance_unwrap_to_ready_to_finish, complete_unwrap_finalization, default_zama_journal_path,
    dismiss_zama_proposal_batch, execute_verified_zama_action, has_verified_valid_wrapper,
    load_zama_journal_read_only, manage_zama_access_grant, mark_interrupted_ops_for_reconcile,
    mint_zama_approval_binding, persist_verified_wrapper, prepare_zama_approval_review,
    reconcile_zama_operation_receipt, record_zama_operation, update_zama_proposal_status,
    verify_zama_approval_for_execution,
};
pub use mcp::{
    ZAMA_MCP_PROPOSE_TOOLS, ZAMA_MCP_READ_TOOLS, dispatch_zama_mcp_tool, zama_mcp_tool_definitions,
};
pub use policy::{
    ZAMA_BLOCKED_TELEMETRY_HEADER_PREFIX, ZAMA_MAINNET_AUDITED, ZamaEgressDecision,
    ZamaEndpointRole, ZamaError, ZamaNetwork, evaluate_zama_egress,
    is_blocked_zama_telemetry_header, validate_evm_address, validate_positive_atomic_u128,
    validate_tx_hash, validate_zama_broker_url_for_role, validate_zama_endpoint_url,
};
pub use registry::{
    MAINNET_ACL_CONTRACT_ADDRESS, MAINNET_USDC_ADDRESS, MAINNET_WRAPPER_REGISTRY_ADDRESS,
    SEPOLIA_ACL_CONTRACT_ADDRESS, SEPOLIA_USDC_ADDRESS, SEPOLIA_WRAPPER_REGISTRY_ADDRESS,
    ZamaCuratedAsset, ZamaDecryptionGrant, ZamaDecryptionScope, ZamaDeploymentSnapshot,
    ZamaDisclosureSummary, ZamaGrantStatus, ZamaOperatorGrant, ZamaTokenObserverPolicy,
    ZamaWrapperVerificationStatus, build_zama_disclosure_summary, reviewed_zama_deployment,
    verify_wrapper_registry_lookup,
};
pub use signer::{
    ZamaSignEip1559Request, ZamaSignedTxOutcome, ZamaSignedTypedDataOutcome,
    ZamaUserDecryptSignRequest, compute_zama_user_decrypt_eip712_digest, sign_zama_eip1559_tx,
    sign_zama_user_decrypt_eip712,
};
