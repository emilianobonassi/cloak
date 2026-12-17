//! Tauri v2 IPC bridge for Bio Protocol, Molecule Labs, and marimo Notebooks
//! on Windows and Linux. Delegates policy, IP X-Ray disclosure, op journal,
//! and notebook persistence to `cloak_core::science` and `cloak_core::notebooks`.

use std::env;
use std::path::PathBuf;
use std::sync::Arc;

use cloak_core::{
    PINNED_MARIMO_VERSION, ScienceActionPolicy, ScienceError, SecurityProfile,
    dispatch_notebooks_action, dispatch_science_action,
};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, State, WebviewWindow};

use crate::{AppError, CloakRuntime, platform_io};

fn map_science_err(err: ScienceError) -> AppError {
    let msg = format!("{}: {err}", err.code());
    match err {
        ScienceError::NetworkGateBlocked(_)
        | ScienceError::TorRequired(_)
        | ScienceError::LegalNonDelegable(_)
        | ScienceError::ApprovalRequired(_)
        | ScienceError::ScientificSafetyBoundaryViolation(_) => {
            AppError::SecurityProfileBlocked(msg)
        }
        ScienceError::JournalPersistence(_) => AppError::Storage(msg),
        _ => AppError::InvalidInput(msg),
    }
}

fn build_policy(
    rt: &CloakRuntime,
    need_corpus: bool,
    human_confirmed: Option<bool>,
) -> ScienceActionPolicy {
    let cfg = rt.door_state.config();
    let profile = cfg.effective_security_profile();
    let offline = cfg.offline_session_enforced;
    let require_tor =
        (profile != SecurityProfile::PrivateCloud) || offline || cfg.firewall_snapshot.token_tor;
    let tor_port = rt.tor_manager.socks_addr().map(|a| a.port());
    let tor_unix = rt.tor_manager.status().unix_socks_path;
    let private_corpus = if need_corpus {
        crate::build_taskmarket_local_corpus(rt, &cfg)
    } else {
        Vec::new()
    };
    ScienceActionPolicy {
        security_profile: profile,
        offline_session_enforced: offline,
        require_tor: Some(require_tor),
        allow_anon_public_reads: Some(!offline && profile != SecurityProfile::LocalOnly),
        tor_socks_port: tor_port,
        tor_socks_unix_path: tor_unix,
        private_terms: cloak_core::PrivacyShieldPolicy::parse_private_terms(
            &cfg.effective_private_words(None),
        ),
        private_corpus,
        allow_param_gate: false,
        allow_param_corpus: false,
        human_confirmed_override: human_confirmed,
    }
}

fn find_on_path(names: &[&str]) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    for dir in env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return true;
            }
        }
    }
    false
}

fn probe_local_env(rt: &CloakRuntime) -> Value {
    let py_names: &[&str] = if cfg!(windows) {
        &["python.exe", "python3.exe", "py.exe"]
    } else {
        &["python3", "python"]
    };
    let uv_names: &[&str] = if cfg!(windows) { &["uv.exe"] } else { &["uv"] };
    let marimo_names: &[&str] = if cfg!(windows) {
        &["marimo.exe"]
    } else {
        &["marimo"]
    };
    let pack_bin = if cfg!(windows) {
        rt.data_dir
            .join("runtime-packs/python-notebook/Scripts/marimo.exe")
    } else {
        rt.data_dir.join("runtime-packs/python-notebook/bin/marimo")
    };
    let py_ready = find_on_path(py_names);
    let uv_ready = find_on_path(uv_names);
    let marimo_ready = pack_bin.is_file() || find_on_path(marimo_names);
    let bioemu2_mlx = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let install_cmd = if uv_ready {
        format!("uv tool install marimo=={PINNED_MARIMO_VERSION}")
    } else if cfg!(windows) {
        format!("python -m pip install marimo=={PINNED_MARIMO_VERSION}")
    } else {
        format!("python3 -m pip install marimo=={PINNED_MARIMO_VERSION}")
    };
    json!({
        "platform": platform_io::platform_wire_name(),
        "arch": env::consts::ARCH,
        "bioemu2MlxSupported": bioemu2_mlx,
        "bioemu2EngineNote": if bioemu2_mlx {
            "Apple Silicon Metal acceleration available for BioEmu2-MLX."
        } else {
            concat!(
                "BioEmu2-MLX requires Apple Silicon (macOS). On this computer, local ",
                "Python/marimo notebooks, CUDA/CPU bio models, OpenLabs, Molecule IP X-Ray, ",
                "and Cloak Agent MCP workflows run natively."
            )
        },
        "pinnedMarimoVersion": PINNED_MARIMO_VERSION,
        "installCommand": install_cmd,
        "checks": [
            {
                "name": "Python 3",
                "ready": py_ready,
                "detail": if py_ready { "Executable found on PATH" } else { "Install Python 3.12+ for local marimo execution" }
            },
            {
                "name": "uv",
                "ready": uv_ready,
                "detail": if uv_ready { "PEP 723 fast resolver ready" } else { "Optional fast Python package manager" }
            },
            {
                "name": "marimo",
                "ready": marimo_ready,
                "detail": if marimo_ready { "Local marimo CLI ready" } else { "Copy install command to run notebooks interactively" }
            },
            {
                "name": "BioEmu2-MLX",
                "ready": bioemu2_mlx,
                "detail": if bioemu2_mlx { "Apple Silicon Metal ready" } else { "Apple Silicon Mac only (non-Mac host)" }
            }
        ]
    })
}

fn canonical_science_op(raw: &str) -> String {
    if raw.contains('.') {
        raw.to_string()
    } else {
        format!("science.{raw}")
    }
}

fn canonical_notebooks_op(raw: &str) -> String {
    if raw.contains('.') {
        raw.to_string()
    } else {
        format!("notebooks.{raw}")
    }
}

fn science_owner_prompt(op: &str, params: &Value) -> Option<(&'static str, String)> {
    match op {
        "science.approve_op" => {
            let id = params.get("opId").and_then(Value::as_str).unwrap_or("op");
            Some((
                "Owner verification was canceled, so the science operation was not approved.",
                format!("Confirm it's you to approve Bio/Molecule operation {id}."),
            ))
        }
        "science.reconcile_op" => {
            let id = params.get("opId").and_then(Value::as_str).unwrap_or("op");
            Some((
                "Owner verification was canceled, so the operation was not reconciled.",
                format!("Confirm it's you to reconcile Bio/Molecule operation {id}."),
            ))
        }
        "science.configure_identity" | "science.clear_identity" => {
            let kind = params
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("identity");
            Some((
                "Owner verification was canceled, so the science credential was not changed.",
                format!("Confirm it's you to update isolated Bio/Molecule credential ({kind})."),
            ))
        }
        _ => None,
    }
}

fn notebook_owner_prompt(op: &str, params: &Value) -> Option<(&'static str, String)> {
    match op {
        "notebooks.hub_configure" | "notebooks.hub_clear_token" => Some((
            "Owner verification was canceled, so the marimoHub configuration was not changed.",
            "Confirm it's you to update self-hosted marimoHub settings.".into(),
        )),
        "notebooks.hub_approve_publish" => {
            let id = params
                .get("proposalId")
                .and_then(Value::as_str)
                .unwrap_or("proposal");
            Some((
                "Owner verification was canceled, so the notebook publish proposal was not approved.",
                format!("Confirm it's you to approve marimoHub publish proposal {id}."),
            ))
        }
        _ => None,
    }
}

fn should_emit_science_updated(op: &str) -> bool {
    !matches!(
        op,
        "science.snapshot"
            | "science.update_config"
            | "science.local_env"
            | "bio.preview_research"
            | "molecule.list_files"
            | "molecule.get_provenance"
            | "molecule.get_tokenization"
            | "science.mcp_tools"
            | "science.verify_contract"
    )
}

fn should_emit_notebooks_updated(op: &str) -> bool {
    !matches!(
        op,
        "notebooks.snapshot"
            | "notebooks.templates"
            | "notebooks.safe_source_probe"
            | "notebooks.check_wasm"
            | "notebooks.mcp_tools"
    )
}

#[tauri::command]
pub async fn science_action(
    action: String,
    params: Option<Value>,
    window: WebviewWindow,
    app: AppHandle,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    if window.label() != "main" {
        return Err(AppError::SecurityProfileBlocked(
            "Open Bio & Molecule in the main Cloak window.".into(),
        ));
    }
    let rt = Arc::clone(&runtime);
    let op = canonical_science_op(&action);
    let p = params.unwrap_or_else(|| json!({}));
    if op == "science.local_env" {
        return Ok(probe_local_env(&rt));
    }
    let mut human_confirmed = Some(false);
    if let Some((cancel_msg, prompt)) = science_owner_prompt(&op, &p) {
        crate::funds::require_owner(&app, &prompt, cancel_msg).await?;
        human_confirmed = Some(true);
    }
    let need_corpus = matches!(
        op.as_str(),
        "bio.stage_openlabs_post" | "molecule.stage_upload"
    );
    let policy = build_policy(&rt, need_corpus, human_confirmed);
    let data_dir: PathBuf = rt.data_dir.clone();
    let op_owned = op.clone();
    let out = tokio::task::spawn_blocking(move || {
        dispatch_science_action(&data_dir, &op_owned, &p, &policy)
    })
    .await
    .map_err(|e| AppError::Runtime(format!("science worker join error: {e}")))?
    .map_err(map_science_err)?;
    if should_emit_science_updated(&op) {
        let _ = app.emit("cloak://science-updated", ());
    }
    Ok(out)
}

#[tauri::command]
pub async fn notebooks_action(
    action: String,
    params: Option<Value>,
    window: WebviewWindow,
    app: AppHandle,
    runtime: State<'_, Arc<CloakRuntime>>,
) -> Result<Value, AppError> {
    if window.label() != "main" {
        return Err(AppError::SecurityProfileBlocked(
            "Open Notebooks in the main Cloak window.".into(),
        ));
    }
    let rt = Arc::clone(&runtime);
    let op = canonical_notebooks_op(&action);
    let p = params.unwrap_or_else(|| json!({}));
    let mut human_confirmed = Some(false);
    if let Some((cancel_msg, prompt)) = notebook_owner_prompt(&op, &p) {
        crate::funds::require_owner(&app, &prompt, cancel_msg).await?;
        human_confirmed = Some(true);
    }
    let need_corpus = matches!(
        op.as_str(),
        "notebooks.hub_preview_publish"
            | "notebooks.hub_propose_publish"
            | "notebooks.hub_approve_publish"
    );
    let policy = build_policy(&rt, need_corpus, human_confirmed);
    let data_dir: PathBuf = rt.data_dir.clone();
    let op_owned = op.clone();
    let out = tokio::task::spawn_blocking(move || {
        dispatch_notebooks_action(&data_dir, &op_owned, &p, &policy)
    })
    .await
    .map_err(|e| AppError::Runtime(format!("notebooks worker join error: {e}")))?
    .map_err(map_science_err)?;
    if should_emit_notebooks_updated(&op) {
        let _ = app.emit("cloak://science-updated", ());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{should_emit_notebooks_updated, should_emit_science_updated};

    #[test]
    fn update_config_and_reads_never_emit_science_updated() {
        for op in [
            "science.snapshot",
            "science.update_config",
            "science.local_env",
            "bio.preview_research",
            "molecule.list_files",
            "molecule.get_provenance",
            "molecule.get_tokenization",
            "science.mcp_tools",
            "science.verify_contract",
        ] {
            assert!(!should_emit_science_updated(op), "unexpected emit for {op}");
        }
        for op in [
            "science.approve_op",
            "science.cancel_op",
            "science.reconcile_op",
            "molecule.create_local_lab",
            "molecule.propose_upload",
            "bio.save_research_note",
            "bio.stage_openlabs_post",
        ] {
            assert!(should_emit_science_updated(op), "expected emit for {op}");
        }
        assert!(!should_emit_notebooks_updated("notebooks.snapshot"));
        assert!(should_emit_notebooks_updated("notebooks.commit_all_edits"));
    }
}
