//! FFI dispatcher for offline-first Post-Quantum Cryptography (PQC) audits.

use std::path::PathBuf;

use cloak_core::pqc_audit::{self, PqcTlsProbeRequest};
use cloak_core::security_profile::SecurityProfile;
use serde_json::Value;

use crate::{FfiError, FfiResult, val};

pub(crate) fn dispatch(
    op: &str,
    params: Value,
    clamp_policy: fn(SecurityProfile, bool) -> (SecurityProfile, bool),
) -> FfiResult {
    match op {
        "pqc.scan_machine" => val(pqc_audit::scan_machine()),
        "pqc.scan_repo" => {
            let p = ffi_params!(params; root_dir: PathBuf);
            val(pqc_audit::scan_repo(&p.root_dir)
                .map_err(|e| FfiError::new(e.code(), e.to_string()))?)
        }
        "pqc.cookbook" => {
            let p = ffi_params!(default params; #[serde(default)] technology: Option<String>);
            match p
                .technology
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(tech) => {
                    let entry = pqc_audit::lookup_cookbook(tech).ok_or_else(|| {
                        FfiError::new("not_found", format!("unknown PQC cookbook: {tech}"))
                    })?;
                    val(entry)
                }
                None => val(pqc_audit::list_cookbooks()),
            }
        }
        "pqc.probe_tls_endpoint" => {
            let mut req: PqcTlsProbeRequest = serde_json::from_value(params)
                .map_err(|e| FfiError::invalid(format!("invalid probe params: {e}")))?;
            let (profile, offline) =
                clamp_policy(req.security_profile, req.offline_session_enforced);
            req.security_profile = profile;
            req.offline_session_enforced = offline;
            val(pqc_audit::probe_tls_endpoint(&req)
                .map_err(|e| FfiError::new(e.code(), e.to_string()))?)
        }
        _ => Err(FfiError::new(
            "unknown_op",
            format!("unsupported cloak-ffi op: {op}"),
        )),
    }
}
