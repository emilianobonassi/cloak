use super::{
    FfiError, FfiResult, SecurityProfile, active_model_policy, ffi_runtime, parse_params,
    persisted_policy_epoch, val,
};
use cloak_core::{storage::default_data_dir, visa};
use serde_json::Value;

pub(super) fn dispatch(op: &str, params: Value) -> FfiResult {
    if op == "visa.epoch" {
        return val(visa::epoch());
    }
    if op == "visa.stop" {
        visa::stop();
        return Ok(Value::Null);
    }
    if op != "visa.work" {
        return Err(FfiError::new("unknown_op", "Unsupported Visa request."));
    }
    let request = parse_params(params)?;
    let dir = default_data_dir();
    let epoch = active_model_policy()
        .lock()
        .map_err(|_| FfiError::invalid("Policy unavailable."))?
        .policy_epoch;
    let persisted = persisted_policy_epoch(&dir);
    let allowed = || {
        let mem_ok = active_model_policy().lock().is_ok_and(|state| {
            state.synced
                && state.policy_epoch == epoch
                && !state.offline_session_enforced
                && state.security_profile == SecurityProfile::PrivateCloud
        });
        let persisted_ok = persisted == 0 || persisted_policy_epoch(&dir) == persisted;
        mem_ok && persisted_ok
    };
    let snapshot = ffi_runtime()
        .block_on(visa::run_in(&dir, request, allowed))
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::Other {
                FfiError::failed("visa", error)
            } else {
                FfiError::new(
                    "visa",
                    "Visa could not complete the request. Check the original status.",
                )
            }
        })?;
    val(snapshot)
}
