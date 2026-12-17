//! Connected Apps -> Apps & Rules sub-tab: Cloak Incognito hero, 14 live coding-agent wirers,
//! Hermes Agent migration & persistent Remote MCP bearer leases (one-time token banner wiped on
//! dismiss/lock/sleep/drop), Secret Firewall (field-scoped atomic `door-gateway-policy.json`),
//! 0-network demo, and verified on-device Neural PII (`cloak_core::neural_pii::NeuralPiiManager`).

use super::break_ui::preview_remote_leases;
use super::state::{
    AppsPostureStamp, AppsSphereGlobal, AppsUiState, CancelHandle, DoorGatewayPolicy,
    HermesAuditUiSummary, NeuralPiiDiskSnapshot, OneTimeLeaseBanner, RemoteLeaseMeta,
    RemoteLeaseUiRow, ToolScanSnapshot, check_remote_mcp_store_safe, clear_clipboard_if_matches,
    effective_backup_dir, effective_door_port, inspect_neural_pii_readonly,
    load_remote_leases_readonly, neural_pii_dir, probe_lease_clipboard_if_needed,
    recv_tokio_oneshot, reject_store_and_lock_symlink, reject_tool_write_symlinks,
    scan_installed_tools_blocking, stamp_from_session, tool_target_paths,
    update_firewall_policy_fields, zeroize_string,
};
use crate::workspace::WorkspaceWindow;
use cloak_core::agents::{
    AgentAutoWirer, DetectedCodingTool, LocalToolDetector, PrimeModelProfile, TargetShell,
};
use cloak_core::app_platform::{
    DEFAULT_JOURNAL_MAX_BYTES, find_domain_for_tool, read_bounded_json,
};
use cloak_core::firewall_demo::run_secret_firewall_demo;
use cloak_core::hermes::{
    HERMES_MCP_END, HERMES_MCP_START, HermesWireOptions, audit_hermes_profile_for_cloud,
    hermes_home_for_profile, unwire_hermes, unwire_hermes_context_mcp, wire_hermes,
    wire_hermes_context_mcp, wired_hermes_api_key, wired_hermes_api_key_for_profile,
};
use cloak_core::neural_pii::{NeuralPiiManager, NeuralPiiStatus, TRACKED_LABELS};
use cloak_core::remote_mcp::{
    RemoteMcpLeaseOptions, create_remote_mcp_lease, revoke_remote_mcp_lease,
};
use cloak_core::security_profile::SecurityProfile;
use cloak_core::state::{
    CloakConfig, ConnectedAppPolicy, ConnectedAppRecord, generate_app_api_key,
};
use cloak_core::storage;
use cloak_desktop_service::{DesktopService, LifecycleEvent};
use cloak_ui_kit::{
    BreakUiMode, Btn, NoticeTone, act_btn, action_row, adaptive_row, btn, btn_pair, choice_btn,
    empty_group, end_truncate, grouped_rows, header_bar, human_plural, labeled_checkbox,
    middle_truncate, notice_banner, padded_notice, padded_quiet, pick, quiet_value, row_divider,
    row_sub, row_wrap, section_heading_xs, section_sub, settings_group, status_pill, switch_row,
    v_scroll,
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, switch::Switch, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

fn apply_firewall_to_gateway(
    svc: &DesktopService,
    policy: &DoorGatewayPolicy,
) -> Result<(), String> {
    let gw_snap = svc.door_gateway_set_firewall(
        policy.block_secrets,
        policy.mask_entities,
        policy.neural_pii_enabled,
    );
    if let Some(err) = gw_snap.policy_error {
        return Err(err);
    }
    let applied = gw_snap.active_policy.block_secrets == policy.block_secrets
        && gw_snap.active_policy.mask_entities == policy.mask_entities
        && gw_snap.active_policy.neural_pii_enabled == policy.neural_pii_enabled;
    if !applied {
        return Err(gw_snap
            .last_error
            .unwrap_or_else(|| "CloakDoor rejected the updated firewall policy.".into()));
    }
    Ok(())
}

const LEASE_TTL_CHOICES: &[(u32, &str)] = &[(15, "15m"), (60, "1h"), (240, "4h"), (480, "8h")];

struct HermesCardProps {
    wired: bool,
    active_routed: bool,
    pill_text: &'static str,
    pill_tone: NoticeTone,
    remote_mcp_allowed: bool,
    worst_case: bool,
    can_mutate: bool,
    door_port: u16,
    display_leases: Vec<RemoteLeaseUiRow>,
}

#[derive(Clone, Copy)]
enum PerAppRule {
    LocalOnly,
    Paused,
}

struct WireRequest {
    tool_id: &'static str,
    wire: bool,
    hermes_profile: String,
    hermes_opts: Option<HermesWireOptions>,
    door_port: u16,
}

fn read_connected_apps_checked(data_dir: &Path) -> Result<Vec<ConnectedAppRecord>, String> {
    let path = data_dir.join("connected-apps.json");
    read_bounded_json::<Vec<ConnectedAppRecord>>(&path, DEFAULT_JOURNAL_MAX_BYTES)
        .map(|opt| opt.unwrap_or_default())
        .map_err(|e| format!("connected-apps.json is unreadable or corrupt (left intact): {e}"))
}

fn persist_connected_app_for_tool(
    data_dir: &Path,
    tool_name: &str,
    raw_key: &str,
) -> Result<(), String> {
    let path = data_dir.join("connected-apps.json");
    reject_store_and_lock_symlink(&path, "connected-apps.json")?;
    storage::with_file_lock::<(), io::Error>(&path, || {
        storage::reject_symlink_path(&path)?;
        let mut apps =
            read_bounded_json::<Vec<ConnectedAppRecord>>(&path, DEFAULT_JOURNAL_MAX_BYTES)?
                .unwrap_or_default();
        if apps.iter().any(|r| r.matches_key(raw_key)) {
            return Ok(());
        }
        let prev_policy: Option<ConnectedAppPolicy> = apps
            .iter()
            .find(|r| r.name == tool_name)
            .map(|r| r.policy.clone());
        apps.retain(|r| r.name != tool_name);
        let mut rec = ConnectedAppRecord::new(tool_name, raw_key);
        if let Some(policy) = prev_policy {
            rec.policy = policy;
        }
        apps.push(rec);
        let mut bytes = serde_json::to_vec_pretty(&apps)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        bytes.push(b'\n');
        storage::write_owner_only_atomically(&path, &bytes)
    })
    .map_err(|e| format!("Could not update connected-apps.json: {e}"))
}

fn remove_connected_app_for_tool(data_dir: &Path, tool_name: &str) -> Result<bool, String> {
    let path = data_dir.join("connected-apps.json");
    reject_store_and_lock_symlink(&path, "connected-apps.json")?;
    if std::fs::symlink_metadata(&path).is_err() {
        return Ok(false);
    }
    storage::with_file_lock::<bool, io::Error>(&path, || {
        storage::reject_symlink_path(&path)?;
        let Some(mut apps) =
            read_bounded_json::<Vec<ConnectedAppRecord>>(&path, DEFAULT_JOURNAL_MAX_BYTES)?
        else {
            return Ok(false);
        };
        let before = apps.len();
        apps.retain(|r| r.name != tool_name);
        if apps.len() == before {
            return Ok(false);
        }
        let mut bytes = serde_json::to_vec_pretty(&apps)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        bytes.push(b'\n');
        storage::write_owner_only_atomically(&path, &bytes)?;
        Ok(true)
    })
    .map_err(|e| format!("Could not update connected-apps.json: {e}"))
}

fn extract_bearer_token(header: &str) -> Option<String> {
    let trimmed = header.trim().trim_matches(['"', '\'']);
    let tok = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))?
        .trim();
    (!tok.is_empty()).then(|| tok.to_owned())
}

fn wired_mcp_api_key(tool_id: &str, hermes_profile: &str, home: &Path) -> Option<String> {
    if tool_id == "hermes" {
        let cfg = hermes_home_for_profile(home, Some(hermes_profile)).join("config.yaml");
        let bytes = storage::read_bounded_regular_file_if_present(
            &cfg,
            DEFAULT_JOURNAL_MAX_BYTES,
            "hermes",
        )
        .ok()??;
        let text = String::from_utf8(bytes).ok()?;
        let start = text.find(HERMES_MCP_START)?;
        let end_rel = text[start..].find(HERMES_MCP_END)?;
        return text[start..start + end_rel].lines().find_map(|line| {
            let rest = line.trim().strip_prefix("Authorization:")?;
            extract_bearer_token(rest)
        });
    }
    let (_, mcp_path) = tool_target_paths(tool_id, home, TargetShell::current(), hermes_profile);
    if mcp_path.extension().and_then(|e| e.to_str()) != Some("json") {
        return None;
    }
    let root =
        read_bounded_json::<serde_json::Value>(&mcp_path, DEFAULT_JOURNAL_MAX_BYTES).ok()??;
    let section = if tool_id == "opencode" {
        "mcp"
    } else {
        "mcpServers"
    };
    let auth = root
        .get(section)?
        .get(AgentAutoWirer::CONTEXT_MCP_SERVER_NAME)?
        .get("headers")?
        .get("Authorization")?
        .as_str()?;
    extract_bearer_token(auth)
}

fn find_registered_key_for_tool(
    apps: &[ConnectedAppRecord],
    tool_id: &str,
    hermes_profile: &str,
    home: &Path,
) -> Option<String> {
    let candidates = [
        if tool_id == "hermes" {
            wired_hermes_api_key_for_profile(Some(hermes_profile), home)
                .or_else(|| wired_hermes_api_key(home))
        } else {
            AgentAutoWirer::wired_api_key(tool_id, home)
        },
        wired_mcp_api_key(tool_id, hermes_profile, home),
    ];
    let mut matched: Option<String> = None;
    for mut key in candidates.into_iter().flatten() {
        if matched.is_none() && apps.iter().any(|r| r.matches_key(&key)) {
            matched = Some(key);
        } else {
            zeroize_string(&mut key);
        }
    }
    matched
}

fn load_prime_profile_readonly(data_dir: &Path, tool_id: &str) -> Option<PrimeModelProfile> {
    if tool_id != "prime-agent" {
        return None;
    }
    let cfg_path = data_dir.join("config.json");
    let cfg = read_bounded_json::<CloakConfig>(&cfg_path, DEFAULT_JOURNAL_MAX_BYTES)
        .ok()
        .flatten();
    Some(match cfg {
        Some(c) => PrimeModelProfile::from_config(&c, None, false),
        None => PrimeModelProfile::conservative_fallback(),
    })
}

fn execute_wire_request(
    req: &WireRequest,
    data_dir: &Path,
) -> (Result<String, String>, Option<ToolScanSnapshot>) {
    let Some(home) = storage::user_home_dir() else {
        return (
            Err("Could not determine home directory for config wiring.".into()),
            None,
        );
    };
    let outcome = execute_wire_with_home(req, &home, data_dir);
    let scan =
        scan_installed_tools_blocking(&home, data_dir, req.door_port, Some(&req.hermes_profile));
    (outcome, Some(scan))
}

fn execute_wire_with_home(
    req: &WireRequest,
    home: &Path,
    data_dir: &Path,
) -> Result<String, String> {
    let spec = LocalToolDetector::spec_by_id(req.tool_id)
        .ok_or_else(|| format!("Unknown coding tool '{}'.", req.tool_id))?;
    let shell = TargetShell::current();
    let backup_dir = effective_backup_dir(data_dir, home, spec.id, &req.hermes_profile, false);
    reject_tool_write_symlinks(
        spec.id,
        home,
        data_dir,
        &backup_dir,
        shell,
        &req.hermes_profile,
    )?;

    if !req.wire {
        let restored = if spec.id == "hermes" {
            unwire_hermes(Some(&req.hermes_profile), home, Some(&backup_dir))
                .map_err(|e| format!("Could not unwire Hermes: {e}"))?
        } else {
            let mcp_backup_dir =
                effective_backup_dir(data_dir, home, spec.id, &req.hermes_profile, true);
            let mut mcp_restored = false;
            if mcp_backup_dir != backup_dir {
                reject_tool_write_symlinks(
                    spec.id,
                    home,
                    data_dir,
                    &mcp_backup_dir,
                    shell,
                    &req.hermes_profile,
                )?;
                mcp_restored =
                    AgentAutoWirer::unwire_context_mcp(spec.id, home, Some(&mcp_backup_dir))
                        .map_err(|e| {
                            format!("Could not remove Context MCP for {}: {e}", spec.name)
                        })?;
            }
            AgentAutoWirer::unwire(spec.id, home, Some(&backup_dir))
                .map_err(|e| format!("Could not unwire {}: {e}", spec.name))?
                | mcp_restored
        };
        let keep_hermes_app = spec.id == "hermes" && wired_hermes_api_key(home).is_some();
        let removed_app = if keep_hermes_app {
            false
        } else {
            remove_connected_app_for_tool(data_dir, spec.name)?
        };
        return if restored || removed_app {
            Ok(format!(
                "Unwired {} and restored previous configuration from backup.",
                spec.name
            ))
        } else {
            Ok(format!("No active Cloak wiring found for {}.", spec.name))
        };
    }

    let base_url = format!("http://127.0.0.1:{}", req.door_port);
    let openai_url = format!("{base_url}/v1");
    let mcp_url = format!("{base_url}/v1/context/mcp");
    let apps = read_connected_apps_checked(data_dir)?;
    let existing_key = find_registered_key_for_tool(&apps, spec.id, &req.hermes_profile, home);
    let minted_new = existing_key.is_none();
    let mut api_key = existing_key.unwrap_or_else(generate_app_api_key);

    let write_res: Result<(String, Option<String>), String> = if spec.id == "hermes" {
        let opts = req.hermes_opts.clone().unwrap_or(HermesWireOptions {
            profile_name: Some(req.hermes_profile.clone()),
            ..HermesWireOptions::default()
        });
        wire_hermes(
            &opts,
            &base_url,
            &openai_url,
            &mcp_url,
            &api_key,
            home,
            Some(&backup_dir),
            shell,
            None,
        )
        .map(|o| (o.wire.summary, o.wire.launch_hint))
        .map_err(|e| format!("Could not wire Hermes: {e}"))
    } else {
        let detected =
            LocalToolDetector::detect_installed(home, &base_url, &openai_url, None, true)
                .into_iter()
                .find(|t| t.id == spec.id)
                .unwrap_or_else(|| DetectedCodingTool {
                    id: spec.id.into(),
                    name: spec.name.into(),
                    path: spec.binaries.first().copied().unwrap_or(spec.id).into(),
                    wired: false,
                    wsl: false,
                });
        let prime_profile = load_prime_profile_readonly(data_dir, spec.id);
        AgentAutoWirer::wire_with_all_options(
            &detected,
            &base_url,
            &openai_url,
            &api_key,
            home,
            Some(&backup_dir),
            shell,
            None,
            prime_profile.as_ref(),
        )
        .map(|o| (o.summary, o.launch_hint))
        .map_err(|e| format!("Could not wire {}: {e}", spec.name))
    };

    let (summary, hint) = match write_res {
        Ok(pair) => pair,
        Err(err) => {
            zeroize_string(&mut api_key);
            return Err(err);
        }
    };

    if minted_new && let Err(err) = persist_connected_app_for_tool(data_dir, spec.name, &api_key) {
        zeroize_string(&mut api_key);
        if spec.id == "hermes" {
            let _ = unwire_hermes(Some(&req.hermes_profile), home, Some(&backup_dir));
        } else {
            let _ = AgentAutoWirer::unwire(spec.id, home, Some(&backup_dir));
        }
        return Err(format!("{err} (reverted {} config change).", spec.name));
    }
    zeroize_string(&mut api_key);
    Ok(match hint {
        Some(h) if !h.trim().is_empty() => format!("{summary} {h}"),
        _ => summary,
    })
}

fn execute_mcp_with_home(
    tool_id: &'static str,
    enable: bool,
    hermes_profile: &str,
    door_port: u16,
    home: &Path,
    data_dir: &Path,
) -> Result<String, String> {
    let spec = LocalToolDetector::spec_by_id(tool_id)
        .ok_or_else(|| format!("Unknown coding tool '{tool_id}'."))?;
    let shell = TargetShell::current();
    let backup_dir = effective_backup_dir(data_dir, home, spec.id, hermes_profile, true);
    reject_tool_write_symlinks(spec.id, home, data_dir, &backup_dir, shell, hermes_profile)?;
    if !enable {
        let changed = if spec.id == "hermes" {
            unwire_hermes_context_mcp(Some(hermes_profile), home, Some(&backup_dir))
                .map_err(|e| format!("Could not remove Hermes Context MCP: {e}"))?
        } else {
            AgentAutoWirer::unwire_context_mcp(spec.id, home, Some(&backup_dir))
                .map_err(|e| format!("Could not remove Context MCP for {}: {e}", spec.name))?
        };
        return Ok(if changed {
            format!("Removed Context MCP entry for {}.", spec.name)
        } else {
            format!("No Context MCP entry found for {}.", spec.name)
        });
    }
    let mcp_url = format!("http://127.0.0.1:{door_port}/v1/context/mcp");
    let apps = read_connected_apps_checked(data_dir)?;
    let existing_key = find_registered_key_for_tool(&apps, spec.id, hermes_profile, home);
    let minted_new = existing_key.is_none();
    let mut api_key = existing_key.unwrap_or_else(generate_app_api_key);
    let out = if spec.id == "hermes" {
        wire_hermes_context_mcp(
            Some(hermes_profile),
            &mcp_url,
            &api_key,
            home,
            Some(&backup_dir),
        )
        .map_err(|e| format!("Could not wire Hermes Context MCP: {e}"))
    } else {
        AgentAutoWirer::wire_context_mcp(
            spec.id,
            spec.name,
            &mcp_url,
            &api_key,
            home,
            Some(&backup_dir),
        )
        .map_err(|e| format!("Could not wire Context MCP for {}: {e}", spec.name))
    };
    let out = match out {
        Ok(o) => o,
        Err(err) => {
            zeroize_string(&mut api_key);
            return Err(err);
        }
    };
    if minted_new && let Err(err) = persist_connected_app_for_tool(data_dir, spec.name, &api_key) {
        zeroize_string(&mut api_key);
        if spec.id == "hermes" {
            let _ = unwire_hermes_context_mcp(Some(hermes_profile), home, Some(&backup_dir));
        } else {
            let _ = AgentAutoWirer::unwire_context_mcp(spec.id, home, Some(&backup_dir));
        }
        return Err(format!("{err} (reverted Context MCP change)."));
    }
    zeroize_string(&mut api_key);
    Ok(out.summary)
}

fn execute_mcp_toggle(
    tool_id: &'static str,
    enable: bool,
    hermes_profile: &str,
    door_port: u16,
    data_dir: &Path,
) -> (Result<String, String>, Option<ToolScanSnapshot>) {
    let Some(home) = storage::user_home_dir() else {
        return (Err("Could not determine home directory.".into()), None);
    };
    let res = execute_mcp_with_home(tool_id, enable, hermes_profile, door_port, &home, data_dir);
    let scan = scan_installed_tools_blocking(&home, data_dir, door_port, Some(hermes_profile));
    (res, Some(scan))
}

fn execute_rule_with_home(
    tool_id: &'static str,
    rule: PerAppRule,
    hermes_profile: &str,
    home: &Path,
    data_dir: &Path,
) -> Result<String, String> {
    let spec = LocalToolDetector::spec_by_id(tool_id)
        .ok_or_else(|| format!("Unknown coding tool '{tool_id}'."))?;
    let path = data_dir.join("connected-apps.json");
    reject_store_and_lock_symlink(&path, "connected-apps.json")?;
    let mut wired_key = if spec.id == "hermes" {
        wired_hermes_api_key_for_profile(Some(hermes_profile), home)
            .or_else(|| wired_hermes_api_key(home))
    } else {
        AgentAutoWirer::wired_api_key(spec.id, home)
    };
    let msg = storage::with_file_lock::<String, io::Error>(&path, || {
        storage::reject_symlink_path(&path)?;
        let Some(mut apps) =
            read_bounded_json::<Vec<ConnectedAppRecord>>(&path, DEFAULT_JOURNAL_MAX_BYTES)?
        else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Wire {} first before saving a per-app rule.", spec.name),
            ));
        };
        let idx = wired_key
            .as_deref()
            .and_then(|k| apps.iter().position(|r| r.matches_key(k)))
            .or_else(|| apps.iter().position(|r| r.name == spec.name))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Wire {} first before saving a per-app rule.", spec.name),
                )
            })?;
        let label = match rule {
            PerAppRule::LocalOnly => {
                apps[idx].policy.local_only = !apps[idx].policy.local_only;
                if apps[idx].policy.local_only {
                    format!("Saved Local-only rule for {}.", spec.name)
                } else {
                    format!("Restored global routing rule for {}.", spec.name)
                }
            }
            PerAppRule::Paused => {
                apps[idx].policy.is_paused = !apps[idx].policy.is_paused;
                if apps[idx].policy.is_paused {
                    format!("Paused {} in connected-apps.json.", spec.name)
                } else {
                    format!("Resumed {} in connected-apps.json.", spec.name)
                }
            }
        };
        let mut bytes = serde_json::to_vec_pretty(&apps)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        bytes.push(b'\n');
        storage::write_owner_only_atomically(&path, &bytes)?;
        Ok(label)
    })
    .map_err(|e| e.to_string());
    if let Some(ref mut k) = wired_key {
        zeroize_string(k);
    }
    msg
}

fn execute_rule_toggle(
    tool_id: &'static str,
    rule: PerAppRule,
    hermes_profile: &str,
    door_port: u16,
    data_dir: &Path,
) -> (Result<String, String>, Option<ToolScanSnapshot>) {
    let Some(home) = storage::user_home_dir() else {
        return (Err("Could not determine home directory.".into()), None);
    };
    let res = execute_rule_with_home(tool_id, rule, hermes_profile, &home, data_dir);
    let scan = scan_installed_tools_blocking(&home, data_dir, door_port, Some(hermes_profile));
    (res, Some(scan))
}

impl WorkspaceWindow {
    fn guard_can_mutate_apps(
        &self,
        action_label: &str,
        cx: &mut Context<Self>,
    ) -> Option<(AppsPostureStamp, String, u16)> {
        let sess = self.session.read(cx).clone();
        if sess.locked {
            self.update_apps_ui(cx, |st| {
                st.set_notice(
                    NoticeTone::SecurityOrange,
                    format!("Unlock Cloak before {action_label}."),
                );
            });
            return None;
        }
        let stamp = stamp_from_session(&sess);
        let mode = self.break_ui_mode(cx);
        let profile = cx
            .default_global::<AppsSphereGlobal>()
            .0
            .entry_mut(&self.window_id)
            .hermes_profile
            .clone();
        if mode != BreakUiMode::Normal {
            self.update_apps_ui(cx, |st| {
                st.set_notice(
                    NoticeTone::InfoBlue,
                    format!("Switch to Normal mode (exit preview) before {action_label}."),
                );
            });
            return None;
        }
        let door_port = effective_door_port(self.host_readonly.read(cx).host.door_port);
        Some((stamp, profile, door_port))
    }

    pub(super) fn trigger_tool_scan_async(&self, show_notice: bool, cx: &mut Context<Self>) {
        let door_port = effective_door_port(self.host_readonly.read(cx).host.door_port);
        let data_dir = self.service.data_dir();
        let (my_gen, profile, in_flight) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            if st.scan_in_flight || st.wire_in_flight.is_some() {
                (st.scan_gen, st.hermes_profile.clone(), true)
            } else {
                st.scan_in_flight = true;
                (st.next_scan_gen(), st.hermes_profile.clone(), false)
            }
        };
        if in_flight {
            return;
        }
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    storage::user_home_dir().map(|home| {
                        scan_installed_tools_blocking(&home, &data_dir, door_port, Some(&profile))
                    })
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.update_apps_ui(cx, |st| {
                    if st.scan_gen != my_gen {
                        return;
                    }
                    match res {
                        Some(scan) => st.apply_tool_scan(scan, show_notice),
                        None => {
                            st.scan_in_flight = false;
                            st.set_notice(
                                NoticeTone::SecurityOrange,
                                "Could not determine home directory for tool scan.",
                            );
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn dispatch_wire_task<F>(&self, label: &'static str, work: F, cx: &mut Context<Self>)
    where
        F: FnOnce() -> (Result<String, String>, Option<ToolScanSnapshot>) + Send + 'static,
    {
        let sess_gen = self.session.read(cx).service_generation;
        let (my_gen, my_scan_gen, busy) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            if st.wire_in_flight.is_some() {
                (0, 0, true)
            } else {
                st.wire_in_flight = Some(label.to_owned());
                (st.next_wire_gen(), st.next_scan_gen(), false)
            }
        };
        if busy {
            return;
        }
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let (res, scan) = cx.background_executor().spawn(async move { work() }).await;
            let _ = weak.update(cx, |this, cx| {
                let live_sess = this.session.read(cx).clone();
                this.update_apps_ui(cx, |st| {
                    if st.wire_gen != my_gen {
                        return;
                    }
                    st.wire_in_flight = None;
                    if live_sess.service_generation != sess_gen {
                        if st.scan_gen == my_scan_gen {
                            st.scan_in_flight = false;
                        }
                        return;
                    }
                    if st.scan_gen == my_scan_gen {
                        if let Some(s) = scan {
                            st.apply_tool_scan(s, false);
                        } else {
                            st.scan_in_flight = false;
                        }
                    }
                    match res {
                        Ok(msg) => st.set_notice(NoticeTone::LiveGreen, msg),
                        Err(err) => st.set_notice(NoticeTone::SecurityOrange, err),
                    }
                });
            });
        })
        .detach();
    }

    fn trigger_wire_tool(
        &self,
        tool_id: &'static str,
        wire: bool,
        hermes_opts: Option<HermesWireOptions>,
        cx: &mut Context<Self>,
    ) {
        let verb = if wire {
            "wiring a coding tool"
        } else {
            "unwiring a coding tool"
        };
        let Some((_, profile, door_port)) = self.guard_can_mutate_apps(verb, cx) else {
            return;
        };
        let data_dir = self.service.data_dir();
        let req = WireRequest {
            tool_id,
            wire,
            hermes_profile: profile,
            hermes_opts,
            door_port,
        };
        self.dispatch_wire_task(tool_id, move || execute_wire_request(&req, &data_dir), cx);
    }

    fn trigger_mcp_toggle(&self, tool_id: &'static str, enable: bool, cx: &mut Context<Self>) {
        let Some((_, profile, door_port)) =
            self.guard_can_mutate_apps("changing Context MCP config", cx)
        else {
            return;
        };
        let data_dir = self.service.data_dir();
        self.dispatch_wire_task(
            tool_id,
            move || execute_mcp_toggle(tool_id, enable, &profile, door_port, &data_dir),
            cx,
        );
    }

    fn trigger_rule_toggle(&self, tool_id: &'static str, rule: PerAppRule, cx: &mut Context<Self>) {
        let Some((_, profile, door_port)) =
            self.guard_can_mutate_apps("updating per-app rules", cx)
        else {
            return;
        };
        let data_dir = self.service.data_dir();
        self.dispatch_wire_task(
            tool_id,
            move || execute_rule_toggle(tool_id, rule, &profile, door_port, &data_dir),
            cx,
        );
    }

    fn trigger_hermes_audit(&self, cx: &mut Context<Self>) {
        let sess = self.session.read(cx).clone();
        let stamp = stamp_from_session(&sess);
        if stamp.locked || stamp.offline || stamp.effective_profile != SecurityProfile::PrivateCloud
        {
            return;
        }
        let (my_gen, profile) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            (st.next_audit_gen(), st.hermes_profile.clone())
        };
        cx.spawn(async move |weak, cx| {
            let report_opt = cx
                .background_executor()
                .spawn(async move {
                    storage::user_home_dir()
                        .map(|h| audit_hermes_profile_for_cloud(Some(&profile), &h))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let live_stamp = stamp_from_session(this.session.read(cx));
                if live_stamp != stamp
                    || live_stamp.offline
                    || live_stamp.effective_profile != SecurityProfile::PrivateCloud
                {
                    return;
                }
                this.update_apps_ui(cx, |st| {
                    if st.audit_gen != my_gen {
                        return;
                    }
                    match report_opt {
                        Some(rep) => {
                            st.hermes_cloud_audit = Some(HermesAuditUiSummary {
                                stamp: live_stamp,
                                profile_name: rep.profile_name,
                                scanned_files: rep.scanned_files,
                                secret_count: rep.secret_finding_count,
                                pii_count: rep.pii_finding_count,
                                summary: rep.summary,
                            });
                        }
                        None => st.set_notice(
                            NoticeTone::SecurityOrange,
                            "Could not determine home directory for Hermes migration audit.",
                        ),
                    }
                });
            });
        })
        .detach();
    }

    fn trigger_create_remote_lease(&self, cx: &mut Context<Self>) {
        let Some((stamp, _, door_port)) =
            self.guard_can_mutate_apps("creating a Remote MCP lease", cx)
        else {
            return;
        };
        if stamp.offline || stamp.effective_profile != SecurityProfile::PrivateCloud {
            self.update_apps_ui(cx, |st| {
                st.set_notice(
                    NoticeTone::SecurityOrange,
                    "Remote MCP leases require Private cloud with Offline Session off.",
                );
            });
            return;
        }
        let (my_gen, opts, busy) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            if st.lease_busy {
                (0, RemoteMcpLeaseOptions::default(), true)
            } else {
                st.lease_busy = true;
                let opts = RemoteMcpLeaseOptions {
                    label: "Remote Agent".into(),
                    ttl_minutes: st.lease_ttl_minutes,
                    allow_context_read: true,
                    allow_memory: st.lease_allow_memory,
                    allow_write_draft: st.lease_allow_write_draft,
                    ..RemoteMcpLeaseOptions::default()
                };
                (st.next_lease_gen(), opts, false)
            }
        };
        if busy {
            return;
        }
        cx.notify();
        let data_dir = self.service.data_dir();
        cx.spawn(async move |weak, cx| {
            let (res, (rows, meta, store_err)) = cx
                .background_executor()
                .spawn(async move {
                    let res = check_remote_mcp_store_safe(&data_dir).and_then(|()| {
                        create_remote_mcp_lease(
                            &data_dir,
                            door_port,
                            &opts,
                            stamp.effective_profile,
                            stamp.offline,
                        )
                        .map(OneTimeLeaseBanner::from_outcome)
                        .map_err(|e| format!("Could not create Remote MCP lease: {e}"))
                    });
                    let reloaded = load_remote_leases_readonly(
                        &data_dir,
                        stamp.effective_profile,
                        stamp.offline,
                    );
                    (res, reloaded)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let live_stamp = stamp_from_session(this.session.read(cx));
                let allowed_now = !live_stamp.locked
                    && live_stamp.service_generation == stamp.service_generation
                    && !live_stamp.offline
                    && live_stamp.effective_profile == SecurityProfile::PrivateCloud;
                let clip_now = probe_lease_clipboard_if_needed(&this.window_id, cx);
                let in_break = this.is_any_break_ui_active(cx);
                let mut clear_prev_clip = false;
                this.update_apps_ui(cx, |st| {
                    if st.lease_gen != my_gen {
                        if let Ok(ref banner) = res {
                            banner.wipe();
                        }
                        return;
                    }
                    st.lease_busy = false;
                    if in_break {
                        if let Ok(ref banner) = res {
                            banner.wipe();
                        }
                        return;
                    }
                    st.remote_leases = rows;
                    st.lease_meta = meta;
                    st.remote_leases_error = store_err;
                    match res {
                        Ok(banner) if allowed_now => {
                            clear_prev_clip = st.should_probe_lease_clipboard()
                                && clip_now.as_deref().is_some_and(|c| {
                                    st.one_time_lease
                                        .as_ref()
                                        .is_some_and(|b| b.matches_clipboard(c))
                                });
                            if let Some(prev) = st.one_time_lease.replace(banner) {
                                prev.wipe();
                            }
                            st.one_time_lease_copied = false;
                            st.set_notice(
                                NoticeTone::LiveGreen,
                                "Created Remote MCP lease. Copy the one-time token now; \
                                 only its SHA-256 hash is stored on disk.",
                            );
                        }
                        Ok(banner) => {
                            banner.wipe();
                            st.set_notice(
                                NoticeTone::SecurityOrange,
                                "Session changed while creating lease; one-time token was wiped.",
                            );
                        }
                        Err(err) => st.set_notice(NoticeTone::SecurityOrange, err),
                    }
                });
                if clear_prev_clip {
                    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                    let _ = this.service.set_owned_clipboard_secret(None);
                }
            });
        })
        .detach();
    }

    fn trigger_revoke_remote_lease(&self, lease_id: String, cx: &mut Context<Self>) {
        if self.is_any_break_ui_active(cx) {
            self.update_apps_ui(cx, |st| {
                st.dismissed_preview_ids.insert(lease_id);
            });
            return;
        }
        let Some((stamp, _, _)) = self.guard_can_mutate_apps("revoking a Remote MCP lease", cx)
        else {
            return;
        };
        let (my_gen, busy) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            if st.lease_busy {
                (0, true)
            } else {
                st.lease_busy = true;
                (st.next_lease_gen(), false)
            }
        };
        if busy {
            return;
        }
        cx.notify();
        let data_dir = self.service.data_dir();
        let id_for_worker = lease_id.clone();
        cx.spawn(async move |weak, cx| {
            let (res, (rows, meta, store_err)) = cx
                .background_executor()
                .spawn(async move {
                    let res = check_remote_mcp_store_safe(&data_dir).and_then(|()| {
                        revoke_remote_mcp_lease(&data_dir, Some(&id_for_worker))
                            .map_err(|e| format!("Could not revoke Remote MCP lease: {e}"))
                    });
                    let reloaded = load_remote_leases_readonly(
                        &data_dir,
                        stamp.effective_profile,
                        stamp.offline,
                    );
                    (res, reloaded)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let live_stamp = stamp_from_session(this.session.read(cx));
                let clip_now = probe_lease_clipboard_if_needed(&this.window_id, cx);
                let mut clear_clip = false;
                this.update_apps_ui(cx, |st| {
                    if st.lease_gen != my_gen {
                        return;
                    }
                    st.lease_busy = false;
                    if live_stamp.service_generation != stamp.service_generation {
                        return;
                    }
                    st.remote_leases = rows;
                    st.lease_meta = meta;
                    st.remote_leases_error = store_err;
                    match res {
                        Ok(count) => {
                            if st
                                .one_time_lease
                                .as_ref()
                                .is_some_and(|b| b.lease_id == lease_id)
                            {
                                if st.one_time_lease_copied
                                    && let Some(ref clip) = clip_now
                                    && st
                                        .one_time_lease
                                        .as_ref()
                                        .is_some_and(|b| b.matches_clipboard(clip))
                                {
                                    clear_clip = true;
                                }
                                if let Some(b) = st.one_time_lease.take() {
                                    b.wipe();
                                }
                                st.one_time_lease_copied = false;
                            }
                            let msg = if count > 0 {
                                "Revoked Remote MCP lease on disk."
                            } else {
                                "Lease was already revoked or expired."
                            };
                            st.set_notice(NoticeTone::InfoBlue, msg);
                        }
                        Err(err) => st.set_notice(NoticeTone::SecurityOrange, err),
                    }
                });
                if clear_clip {
                    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                    let _ = this.service.set_owned_clipboard_secret(None);
                }
            });
        })
        .detach();
    }

    fn dismiss_one_time_lease(&self, cx: &mut Context<Self>) {
        let (banner, was_copied) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            let b = st.one_time_lease.take();
            let copied = st.one_time_lease_copied;
            st.one_time_lease_copied = false;
            (b, copied)
        };
        clear_clipboard_if_matches(banner.as_ref(), was_copied, self, cx);
        if let Some(b) = banner {
            b.wipe();
        }
        cx.notify();
    }

    fn trigger_firewall_policy_patch(
        &self,
        block_secrets: Option<bool>,
        mask_entities: Option<bool>,
        neural_pii_enabled: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some((stamp, _, _)) = self.guard_can_mutate_apps("changing firewall settings", cx)
        else {
            return;
        };
        let (my_gen, busy) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            if st.firewall_busy {
                (0, true)
            } else {
                st.firewall_busy = true;
                (st.next_firewall_gen(), false)
            }
        };
        if busy {
            return;
        }
        cx.notify();
        let data_dir = self.service.data_dir();
        let svc = self.service.clone();
        cx.spawn(async move |weak, cx| {
            let res: Result<(DoorGatewayPolicy, Option<NeuralPiiDiskSnapshot>), String> = cx
                .background_executor()
                .spawn(async move {
                    let updated = if neural_pii_enabled == Some(true) {
                        inspect_neural_pii_readonly(&data_dir).and_then(|snap| {
                            if !snap.is_installed_on_disk {
                                Err("Download the Neural PII model before enabling it.".into())
                            } else {
                                update_firewall_policy_fields(
                                    &data_dir,
                                    block_secrets,
                                    mask_entities,
                                    neural_pii_enabled,
                                )
                                .map(|p| (p, Some(snap)))
                            }
                        })
                    } else {
                        update_firewall_policy_fields(
                            &data_dir,
                            block_secrets,
                            mask_entities,
                            neural_pii_enabled,
                        )
                        .map(|p| (p, None))
                    }?;
                    apply_firewall_to_gateway(&svc, &updated.0)?;
                    Ok(updated)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let live_stamp = stamp_from_session(this.session.read(cx));
                this.update_apps_ui(cx, |st| {
                    if st.firewall_gen != my_gen {
                        return;
                    }
                    st.firewall_busy = false;
                    if live_stamp.service_generation != stamp.service_generation {
                        return;
                    }
                    match res {
                        Ok((policy, neural)) => {
                            st.firewall_policy_error = None;
                            st.apply_firewall_policy(Some(policy), neural);
                        }
                        Err(err) => {
                            st.firewall_policy_error = Some(err.clone());
                            st.set_notice(NoticeTone::SecurityOrange, err);
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn trigger_neural_pii_download(&self, cx: &mut Context<Self>) {
        let Some((stamp, _, _)) =
            self.guard_can_mutate_apps("downloading the Neural PII model", cx)
        else {
            return;
        };
        if stamp.offline || stamp.effective_profile != SecurityProfile::PrivateCloud {
            self.update_apps_ui(cx, |st| {
                st.set_notice(
                    NoticeTone::SecurityOrange,
                    "Neural PII download fetches directly over HTTPS and requires Private cloud \
                     with Offline Session off.",
                );
            });
            return;
        }
        let Some(my_gen) = ({
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            if st.neural_pii_busy {
                None
            } else {
                st.neural_pii_busy = true;
                st.set_notice(
                    NoticeTone::InfoBlue,
                    "Downloading and SHA-256 verifying NewmeanPII model…",
                );
                Some(st.next_neural_pii_gen())
            }
        }) else {
            return;
        };
        let data_dir = self.service.data_dir();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let dir_for_task = neural_pii_dir(&data_dir);
        let data_dir_for_task = data_dir.clone();
        let join = self.service.runtime_bridge().spawn(async move {
            let res: Result<NeuralPiiDiskSnapshot, String> = {
                let mgr = NeuralPiiManager::new(&dir_for_task);
                let model_dir = mgr.model_directory();
                let mut paths_ok = storage::reject_symlink_path(&dir_for_task)
                    .and_then(|()| storage::reject_symlink_path(&model_dir))
                    .map_err(|e| format!("Refused symlink Neural PII directory: {e}"));
                if paths_ok.is_ok() {
                    for f in mgr.pinned_files() {
                        if let Err(e) = storage::reject_symlink_path(&model_dir.join(f.path)) {
                            paths_ok = Err(format!("Refused symlink Neural PII file: {e}"));
                            break;
                        }
                    }
                }
                match paths_ok {
                    Err(e) => Err(e),
                    Ok(()) => match mgr.download_and_load().await {
                        Ok(snap)
                            if snap.is_installed_on_disk
                                && matches!(snap.status, NeuralPiiStatus::Ready) =>
                        {
                            Ok(NeuralPiiDiskSnapshot {
                                is_installed_on_disk: true,
                                formatted_size: snap.formatted_size,
                                model_version: snap.model_version,
                            })
                        }
                        Ok(snap) => Err(format!(
                            "Neural PII model did not pass verification ({}).",
                            snap.status.summary()
                        )),
                        Err(err) => Err(err),
                    },
                }
            };
            let refreshed = inspect_neural_pii_readonly(&data_dir_for_task).ok();
            let _ = tx.send((res, refreshed));
        });
        let abort = join.abort_handle();
        let cancel = CancelHandle::new(move || abort.abort());
        cx.default_global::<AppsSphereGlobal>()
            .0
            .entry_mut(&self.window_id)
            .neural_pii_abort = Some(cancel);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let outcome = recv_tokio_oneshot(rx, cx.background_executor()).await;
            let _ = weak.update(cx, |this, cx| {
                let Some((res, refreshed)) = outcome else {
                    this.update_apps_ui(cx, |st| {
                        if st.neural_pii_gen == my_gen {
                            st.neural_pii_busy = false;
                            st.neural_pii_abort = None;
                            st.set_notice(
                                NoticeTone::SecurityOrange,
                                "Neural PII download stopped unexpectedly before completing.",
                            );
                        }
                    });
                    cx.notify();
                    return;
                };
                let live_stamp = stamp_from_session(this.session.read(cx));
                let in_break = this.is_any_break_ui_active(cx);
                let mut should_enable = false;
                this.update_apps_ui(cx, |st| {
                    if st.neural_pii_gen != my_gen {
                        return;
                    }
                    st.neural_pii_busy = false;
                    st.neural_pii_abort = None;
                    if live_stamp.service_generation != stamp.service_generation {
                        return;
                    }
                    match res {
                        Ok(snap) => {
                            let size = snap.formatted_size.clone();
                            st.apply_firewall_policy(None, Some(snap));
                            let eligible = !live_stamp.locked
                                && !live_stamp.offline
                                && live_stamp.effective_profile == SecurityProfile::PrivateCloud
                                && !in_break;
                            if eligible && !st.firewall_busy {
                                should_enable = true;
                                st.set_notice(
                                    NoticeTone::LiveGreen,
                                    format!("Downloaded and verified NewmeanPII ({size})."),
                                );
                            } else if eligible {
                                st.set_notice(
                                    NoticeTone::InfoBlue,
                                    format!(
                                        "Downloaded and verified NewmeanPII ({size}). Another \
                                         firewall update is running — toggle the switch to enable \
                                         it once finished."
                                    ),
                                );
                            } else {
                                st.set_notice(
                                    NoticeTone::LiveGreen,
                                    format!("Downloaded and verified NewmeanPII ({size})."),
                                );
                            }
                        }
                        Err(err) => {
                            if let Some(r) = refreshed {
                                st.apply_firewall_policy(None, Some(r));
                            } else {
                                st.neural_pii_installed = false;
                                st.neural_pii_enabled = false;
                            }
                            st.set_notice(
                                NoticeTone::SecurityOrange,
                                format!("Neural PII download failed: {err}"),
                            );
                        }
                    }
                });
                if should_enable {
                    this.trigger_firewall_policy_patch(None, None, Some(true), cx);
                }
            });
        })
        .detach();
    }

    fn trigger_neural_pii_remove(&self, cx: &mut Context<Self>) {
        let Some((stamp, _, _)) = self.guard_can_mutate_apps("removing the Neural PII model", cx)
        else {
            return;
        };
        let (my_gen, busy) = {
            let st = cx
                .default_global::<AppsSphereGlobal>()
                .0
                .entry_mut(&self.window_id);
            if st.neural_pii_busy {
                (0, true)
            } else {
                st.neural_pii_busy = true;
                (st.next_neural_pii_gen(), false)
            }
        };
        if busy {
            return;
        }
        cx.notify();
        let data_dir = self.service.data_dir();
        let svc = self.service.clone();
        cx.spawn(async move |weak, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let dir = neural_pii_dir(&data_dir);
                    storage::reject_symlink_path(&dir)
                        .map_err(|e| format!("Refused symlink Neural PII directory: {e}"))?;
                    let mgr = NeuralPiiManager::new(&dir);
                    storage::reject_symlink_path(&mgr.model_directory())
                        .map_err(|e| format!("Refused symlink Neural PII model directory: {e}"))?;
                    if let NeuralPiiStatus::Failed { message } = mgr.remove_model() {
                        return Err(message);
                    }
                    let disk = inspect_neural_pii_readonly(&data_dir)?;
                    if disk.is_installed_on_disk {
                        return Err("Model files could not be removed from disk.".into());
                    }
                    let policy_res =
                        update_firewall_policy_fields(&data_dir, None, None, Some(false)).and_then(
                            |policy| apply_firewall_to_gateway(&svc, &policy).map(|()| policy),
                        );
                    Ok::<_, String>((disk, policy_res))
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let live_stamp = stamp_from_session(this.session.read(cx));
                this.update_apps_ui(cx, |st| {
                    if st.neural_pii_gen != my_gen {
                        return;
                    }
                    st.neural_pii_busy = false;
                    if live_stamp.service_generation != stamp.service_generation {
                        return;
                    }
                    match res {
                        Ok((disk, Ok(policy))) => {
                            st.firewall_policy_error = None;
                            st.apply_firewall_policy(Some(policy), Some(disk));
                            st.set_notice(
                                NoticeTone::InfoBlue,
                                "Removed NewmeanPII model from disk and disabled smart masking.",
                            );
                        }
                        Ok((disk, Err(err))) => {
                            st.apply_firewall_policy(None, Some(disk));
                            st.firewall_policy_error = Some(err.clone());
                            st.set_notice(
                                NoticeTone::SecurityOrange,
                                format!(
                                    "Removed NewmeanPII files from disk, but could not update \
                                     firewall policy: {err}"
                                ),
                            );
                        }
                        Err(err) => st.set_notice(
                            NoticeTone::SecurityOrange,
                            format!("Could not remove Neural PII model: {err}"),
                        ),
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn render_apps_rules_tab(
        &self,
        ui: &AppsUiState,
        stamp: AppsPostureStamp,
        apps_paused: bool,
        door_port: u16,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let break_mode = self.break_ui_mode(cx);
        let (offline, incognito_on) = (stamp.offline, !apps_paused);
        let door_snap = self.service.door_gateway_snapshot();
        let conduit_status = if stamp.locked || door_snap.suspended {
            "Locked — suspended until unlock"
        } else if offline {
            "Offline — all network requests blocked"
        } else if door_snap.running {
            "Listening on loopback"
        } else if apps_paused {
            "Paused — all app requests blocked"
        } else {
            "Stopped"
        };
        let worst_case = break_mode == BreakUiMode::WorstCase;
        let can_mutate = !stamp.locked && break_mode == BreakUiMode::Normal;
        let effective_hermes_wired = worst_case || ui.hermes_provider_wired;
        let effective_active_model_routed = !worst_case && ui.hermes_active_model_routed;
        let (pill_text, pill_tone) = ui.hermes_status_pill(
            effective_hermes_wired,
            effective_active_model_routed,
            apps_paused,
            offline,
        );

        let display_leases = if break_mode == BreakUiMode::Normal {
            ui.remote_leases.clone()
        } else {
            preview_remote_leases(break_mode, &ui.dismissed_preview_ids)
        };
        let wired_count = if break_mode == BreakUiMode::Empty {
            0
        } else {
            ui.tools.iter().filter(|t| t.wired).count()
        };
        let remote_mcp_allowed =
            !offline && stamp.effective_profile == SecurityProfile::PrivateCloud;

        v_scroll("apps-rules-scroll")
            .child(
                settings_group("apps-incognito-hero", cx)
                    .child(adaptive_row(
                        "Cloak Incognito Conduit",
                        Some(
                            format!(
                                "http://127.0.0.1:{door_port} · {conduit_status} · {} wired",
                                human_plural(wired_count, "app", "apps")
                            )
                            .into(),
                        ),
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(quiet_value(pick(incognito_on, "On", "Paused"), cx))
                            .child(
                                Switch::new("apps-incognito-hero-switch")
                                    .accessibility_label("Toggle Cloak Incognito Conduit")
                                    .checked(incognito_on)
                                    .disabled(!can_mutate)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        if this
                                            .guard_can_mutate_apps(
                                                "toggling Cloak Incognito Conduit",
                                                cx,
                                            )
                                            .is_none()
                                        {
                                            return;
                                        }
                                        let _ = this.service.handle_lifecycle_event(
                                            LifecycleEvent::DoorPaused(!*checked),
                                        );
                                        this.refresh_all_stores(cx);
                                        cx.notify();
                                    })),
                            ),
                        cx,
                    ))
                    .when(!incognito_on, |el| {
                        el.child(row_divider(cx)).child(padded_notice(
                            NoticeTone::SecurityOrange,
                            "Connected Apps paused",
                            Some(
                                format!(
                                    "All localhost:{door_port} requests from coding tools are \
                                     paused until resumed."
                                )
                                .into(),
                            ),
                            cx,
                        ))
                    }),
            )
            .child(section_sub(
                "Hermes Agent · Migration & Remote MCP",
                "Comment-preserving config.yaml wiring, $0 local auxiliary split, and bounded \
                 persistent remote leases.",
                cx,
            ))
            .child(self.render_hermes_card(
                ui,
                HermesCardProps {
                    wired: effective_hermes_wired,
                    active_routed: effective_active_model_routed,
                    pill_text,
                    pill_tone,
                    remote_mcp_allowed,
                    worst_case,
                    can_mutate,
                    door_port,
                    display_leases,
                },
                cx,
            ))
            .child(header_bar(
                format!(
                    "Coding-Agent Wirers ({} supported · + WSL2)",
                    ui.tools.len()
                ),
                Some(
                    "Reversible config & env-profile wiring with owner-only backups and Context \
                     MCP."
                        .into(),
                ),
                Some(
                    btn(
                        "apps-scan-tools-btn",
                        if ui.scan_in_flight {
                            "Scanning…"
                        } else {
                            pick(ui.tools_scanned, "Re-scan PATH", "Scan PATH (Read-Only)")
                        },
                        Btn::Ghost,
                        ui.scan_in_flight,
                        cx.listener(|this, _, _, cx| {
                            this.trigger_tool_scan_async(true, cx);
                        }),
                    )
                    .into_any_element(),
                ),
                cx,
            ))
            .when_some(
                (break_mode == BreakUiMode::Normal)
                    .then(|| ui.apps_store_error.clone())
                    .flatten(),
                |el, msg| el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx)),
            )
            .child(self.render_coding_agent_wirers_group(ui, can_mutate, cx))
            .child(section_sub(
                "Secret Firewall & Neural PII",
                "Automatic secret blocking and reversible local PII masking before requests leave \
                 this device.",
                cx,
            ))
            .when_some(
                (break_mode == BreakUiMode::Normal)
                    .then(|| ui.firewall_policy_error.clone())
                    .flatten(),
                |el, msg| el.child(notice_banner(NoticeTone::SecurityOrange, msg, None, cx)),
            )
            .child(self.render_firewall_and_neural_pii_group(ui, stamp, can_mutate, cx))
            .child(self.render_connected_apps_share_card(cx))
    }

    fn render_hermes_card(
        &self,
        ui: &AppsUiState,
        p: HermesCardProps,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let wire_busy = ui.wire_in_flight.is_some();
        let profile = ui.hermes_profile.clone();
        let local_aux = ui.hermes_local_aux;
        let ctx_mcp = ui.hermes_context_mcp;
        let mut rows: Vec<AnyElement> = vec![row_sub(
            format!("Hermes ({} profile)", ui.hermes_profile),
            if p.wired && !p.active_routed {
                "Provider is wired, but Hermes active model bypasses Cloak — switch active model \
                 to route traffic."
            } else if p.wired {
                "Prompt cache affinity preserved · Context MCP & reversible backup active."
            } else {
                "Not wired yet. Turn on to write Hermes config.yaml with reversible backup."
            },
            btn_pair(
                status_pill(p.pill_text, p.pill_tone, cx).id("hermes-active-model-pill"),
                Switch::new("hermes-wire-switch")
                    .accessibility_label("Toggle Hermes privacy wiring")
                    .checked(p.wired)
                    .disabled(p.worst_case || !p.can_mutate || wire_busy)
                    .on_click({
                        let prof = profile.clone();
                        cx.listener(move |this, checked: &bool, _, cx| {
                            let opts = HermesWireOptions {
                                profile_name: Some(prof.clone()),
                                switch_active_model: true,
                                wire_context_mcp: ctx_mcp,
                                local_aux_enabled: local_aux,
                                install_plugin: true,
                            };
                            this.trigger_wire_tool("hermes", *checked, Some(opts), cx);
                        })
                    }),
            )
            .gap_2(),
            cx,
        )];

        if p.wired && !p.active_routed {
            rows.push(padded_notice(
                NoticeTone::SecurityOrange,
                "Model not routed — Hermes active model bypasses Cloak",
                Some(
                    "Your wired Hermes profile registers providers.cloak, but its active \
                     model points elsewhere. Switch active model to Cloak to enforce Privacy \
                     Shield."
                        .into(),
                ),
                cx,
            ));
        }

        rows.push(switch_row(
            "Route active Hermes model through Cloak",
            "Updates config.yaml model.provider to cloak (reversible from backup).",
            (
                "hermes-active-model-routed-switch",
                p.active_routed,
                !p.wired || p.worst_case || !p.can_mutate || wire_busy,
            ),
            {
                let prof = profile.clone();
                cx.listener(move |this, checked: &bool, _, cx| {
                    let opts = HermesWireOptions {
                        profile_name: Some(prof.clone()),
                        switch_active_model: *checked,
                        wire_context_mcp: ctx_mcp,
                        local_aux_enabled: local_aux,
                        install_plugin: true,
                    };
                    this.trigger_wire_tool("hermes", true, Some(opts), cx);
                })
            },
            cx,
        ));

        let wired_now = ui.hermes_provider_wired;
        let active_now = ui.hermes_active_model_routed;
        let mcp_on_disk = ui.hermes_context_mcp_on_disk;
        rows.push(row_sub(
            "Keep background tasks on Local AI ($0) & Context MCP",
            "Routes compression/session search to cloak-local-only; exposes scoped localhost \
             Context MCP.",
            row_wrap()
                .gap_2()
                .child(labeled_checkbox(
                    "hermes-local-aux-check",
                    "Local aux $0",
                    ui.hermes_local_aux,
                    !p.can_mutate || wire_busy,
                    {
                        let prof = profile.clone();
                        cx.listener(move |this, checked: &bool, _, cx| {
                            let v = *checked;
                            if wired_now {
                                let opts = HermesWireOptions {
                                    profile_name: Some(prof.clone()),
                                    switch_active_model: active_now,
                                    wire_context_mcp: ctx_mcp,
                                    local_aux_enabled: v,
                                    install_plugin: true,
                                };
                                this.trigger_wire_tool("hermes", true, Some(opts), cx);
                            } else {
                                this.update_apps_ui(cx, |st| st.hermes_local_aux = v);
                            }
                        })
                    },
                ))
                .child(labeled_checkbox(
                    "hermes-ctx-mcp-check",
                    "Context MCP",
                    ui.hermes_context_mcp,
                    !p.can_mutate || wire_busy,
                    cx.listener(move |this, checked: &bool, _, cx| {
                        let v = *checked;
                        if wired_now || mcp_on_disk {
                            this.trigger_mcp_toggle("hermes", v, cx);
                        } else {
                            this.update_apps_ui(cx, |st| st.hermes_context_mcp = v);
                        }
                    }),
                ))
                .child(btn(
                    "hermes-migration-audit-btn",
                    "Run Cloud Migration Audit",
                    Btn::Ghost,
                    !p.remote_mcp_allowed || !p.can_mutate,
                    cx.listener(|this, _, _, cx| this.trigger_hermes_audit(cx)),
                )),
            cx,
        ));

        if let Some(audit) = ui.hermes_cloud_audit.as_ref() {
            rows.push(padded_quiet(
                format!(
                    "Audit ({} · {}): {}, {} — {}",
                    audit.profile_name,
                    human_plural(audit.scanned_files, "file", "files"),
                    human_plural(audit.secret_count, "secret", "secrets"),
                    human_plural(audit.pii_count, "PII item", "PII items"),
                    audit.summary
                ),
                cx,
            ));
        }

        let lease_controls = row_wrap()
            .gap_1()
            .items_center()
            .children(LEASE_TTL_CHOICES.iter().map(|&(mins, lbl)| {
                choice_btn(
                    format!("rmcp-ttl-{mins}"),
                    lbl,
                    ui.lease_ttl_minutes == mins,
                    cx.listener(move |this, _, _, cx| {
                        this.update_apps_ui(cx, |st| st.lease_ttl_minutes = mins);
                    }),
                )
            }))
            .child(labeled_checkbox(
                "rmcp-scope-memory",
                "Memory",
                ui.lease_allow_memory,
                !p.can_mutate || !p.remote_mcp_allowed || ui.lease_busy,
                cx.listener(|this, v: &bool, _, cx| {
                    let val = *v;
                    this.update_apps_ui(cx, |st| st.lease_allow_memory = val);
                }),
            ))
            .child(labeled_checkbox(
                "rmcp-scope-drafts",
                "Drafts",
                ui.lease_allow_write_draft,
                !p.can_mutate || !p.remote_mcp_allowed || ui.lease_busy,
                cx.listener(|this, v: &bool, _, cx| {
                    let val = *v;
                    this.update_apps_ui(cx, |st| st.lease_allow_write_draft = val);
                }),
            ))
            .child(btn(
                "hermes-mint-remote-lease-btn",
                if ui.lease_busy {
                    "Creating…"
                } else {
                    "Create Lease"
                },
                Btn::Ghost,
                !p.remote_mcp_allowed || !p.can_mutate || ui.lease_busy,
                cx.listener(|this, _, _, cx| this.trigger_create_remote_lease(cx)),
            ));

        rows.push(row_sub(
            format!(
                "Remote MCP Bridge Leases ({})",
                human_plural(p.display_leases.len(), "lease", "leases")
            ),
            if p.remote_mcp_allowed {
                format!(
                    "Time-limited bearer leases targeting 127.0.0.1:{} (context read on; \
                     domain allowlists default false; SHA-256 hash stored).",
                    p.door_port
                )
            } else {
                "Disabled outside Private cloud / while Strict Offline Session is active.".into()
            },
            lease_controls,
            cx,
        ));

        if !self.is_any_break_ui_active(cx)
            && let Some(err) = ui.remote_leases_error.as_ref()
        {
            rows.push(padded_notice(
                NoticeTone::SecurityOrange,
                err.clone(),
                None,
                cx,
            ));
        }

        if let Some(banner) = ui.one_time_lease.as_ref().filter(|b| !b.is_wiped())
            && let Some(token) = banner.token_snapshot()
        {
            let banner_tok = banner.clone();
            let banner_json = banner.clone();
            rows.push(
                v_flex()
                    .id("rmcp-one-time-token-banner")
                    .mx_3()
                    .my_2()
                    .p_2p5()
                    .gap_1p5()
                    .rounded(px(8.))
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(cx.theme().warning)
                    .child(section_heading_xs(format!(
                        "One-time bearer token for {} — shown once, never saved in plaintext",
                        banner.label
                    )))
                    .child(
                        div()
                            .id("rmcp-one-time-token-value")
                            .text_xs()
                            .font_medium()
                            .child(token),
                    )
                    .child(quiet_value(
                        format!(
                            "Expires: {} · Tunnel: {}",
                            banner.expires_at,
                            end_truncate(&banner.ssh_tunnel_command, 84)
                        ),
                        cx,
                    ))
                    .child(
                        row_wrap()
                            .gap_1()
                            .child(act_btn(
                                "rmcp-copy-token-btn",
                                "Copy Token",
                                Btn::Primary,
                                cx.listener(move |this, _, _, cx| {
                                    if this.session.read(cx).locked {
                                        return;
                                    }
                                    if let Some(tok) = banner_tok.token_snapshot() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(tok));
                                        let marker = format!("rmcp-lease:{}", banner_tok.lease_id);
                                        let _ =
                                            this.service.set_owned_clipboard_secret(Some(marker));
                                        this.update_apps_ui(cx, |st| {
                                            st.one_time_lease_copied = true;
                                            st.set_notice(
                                                NoticeTone::InfoBlue,
                                                "Copied one-time token to clipboard \
                                                 (auto-cleared on dismiss or lock).",
                                            );
                                        });
                                    }
                                }),
                            ))
                            .child(act_btn(
                                "rmcp-copy-json-btn",
                                "Copy MCP JSON",
                                Btn::Ghost,
                                cx.listener(move |this, _, _, cx| {
                                    if this.session.read(cx).locked {
                                        return;
                                    }
                                    if let Some(snip) = banner_json.json_snippet_snapshot() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(snip));
                                        let marker = format!("rmcp-lease:{}", banner_json.lease_id);
                                        let _ =
                                            this.service.set_owned_clipboard_secret(Some(marker));
                                        this.update_apps_ui(cx, |st| {
                                            st.one_time_lease_copied = true;
                                            st.set_notice(
                                                NoticeTone::InfoBlue,
                                                "Copied MCP JSON snippet to clipboard \
                                                 (auto-cleared on dismiss or lock).",
                                            );
                                        });
                                    }
                                }),
                            ))
                            .child(act_btn(
                                "rmcp-dismiss-token-btn",
                                "Dismiss & Wipe",
                                Btn::Danger,
                                cx.listener(|this, _, _, cx| this.dismiss_one_time_lease(cx)),
                            )),
                    )
                    .into_any_element(),
            );
        }

        if p.display_leases.is_empty() {
            rows.push(padded_quiet("No active Remote MCP leases.", cx));
        } else {
            for lease in p.display_leases {
                let lid = lease.id.clone();
                let suffix = if p.remote_mcp_allowed {
                    format!("{} min left", lease.remaining_minutes)
                } else {
                    "Paused (requires Private cloud)".into()
                };
                let scope_note = format_lease_scope_note(ui.lease_meta.get(&lease.id));
                let disable_revoke =
                    !self.is_any_break_ui_active(cx) && (!p.can_mutate || ui.lease_busy);
                rows.push(action_row(
                    format!(
                        "{} · {}…",
                        end_truncate(&lease.label, 34),
                        lease.token_prefix.trim_end_matches('…')
                    ),
                    format!(
                        "{suffix} · {}{scope_note} · {} · {} scrubbed",
                        human_plural(lease.allowed_tool_count, "allowed tool", "allowed tools"),
                        human_plural(lease.call_count as usize, "call", "calls"),
                        human_plural(lease.secrets_redacted as usize, "secret", "secrets"),
                    ),
                    (
                        format!("revoke-lease-{lid}"),
                        "Revoke",
                        Btn::Danger,
                        disable_revoke,
                    ),
                    cx.listener(move |this, _, _, cx| {
                        this.trigger_revoke_remote_lease(lid.clone(), cx);
                    }),
                    cx,
                ));
            }
        }

        grouped_rows("apps-hermes-10x-card", rows, cx)
    }

    fn render_coding_agent_wirers_group(
        &self,
        ui: &AppsUiState,
        can_mutate: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let break_mode = self.break_ui_mode(cx);
        let visible_tools: Vec<_> = match break_mode {
            BreakUiMode::Empty => Vec::new(),
            BreakUiMode::One => ui.tools.iter().take(1).collect(),
            _ => ui.tools.iter().collect(),
        };
        if visible_tools.is_empty() {
            return empty_group(
                "apps-14-wirers-group",
                "No coding tools detected on PATH yet.",
                cx,
            );
        }
        let worst_case = break_mode == BreakUiMode::WorstCase;
        let wire_busy = ui.wire_in_flight.is_some();
        let rows: Vec<AnyElement> = visible_tools
            .into_iter()
            .enumerate()
            .map(|(idx, tool)| {
                let tid = tool.id;
                let effective_path = if worst_case && idx == 0 {
                    "/Users/alex.mercer/Engineering/monorepo-workspace-with-very-long-\
                     unbreakable-path/.local/share/claude-code-canary/bin/claude"
                } else {
                    tool.path.as_str()
                };
                let status_sub = format!(
                    "{}{}{}{}{}{} · {}",
                    if tool.detected || (worst_case && idx == 0) {
                        middle_truncate(effective_path, 36)
                    } else {
                        tool.path.clone()
                    },
                    pick(tool.wsl, " · WSL2 (wire inside Linux)", ""),
                    pick(tool.primary_symlink_blocked, " · Symlink refused", ""),
                    pick(tool.per_app_paused, " · Paused", ""),
                    pick(tool.per_app_local_only, " · Local-only rule", ""),
                    if !tool.primary_config_path.is_empty() {
                        format!(" · {}", middle_truncate(&tool.primary_config_path, 30))
                    } else {
                        String::new()
                    },
                    human_plural(tool.request_count as usize, "request", "requests"),
                );
                let is_this_busy = ui.wire_in_flight.as_deref() == Some(tid);
                let disable_write = !can_mutate || wire_busy || tool.wsl;
                let disable_rule = disable_write || !tool.connected_app_registered;
                let next_wire = !tool.wired;
                let next_mcp = !tool.context_mcp_wired;
                let expanded = ui.expanded_tool_preflight == Some(tid);
                let controls = row_wrap()
                    .gap_1()
                    .child(btn(
                        format!("wire-btn-{tid}"),
                        if is_this_busy {
                            "Working…"
                        } else {
                            pick(tool.wired, "Unwire", "Wire")
                        },
                        Btn::Ghost,
                        disable_write,
                        cx.listener(move |this, _, _, cx| {
                            this.trigger_wire_tool(tid, next_wire, None, cx);
                        }),
                    ))
                    .child(btn(
                        format!("mcp-wire-btn-{tid}"),
                        pick(tool.context_mcp_wired, "MCP On", "MCP Off"),
                        Btn::Ghost,
                        disable_write,
                        cx.listener(move |this, _, _, cx| {
                            this.trigger_mcp_toggle(tid, next_mcp, cx);
                        }),
                    ))
                    .child(btn(
                        format!("rule-local-btn-{tid}"),
                        pick(tool.per_app_local_only, "Local Only", "Global Rule"),
                        Btn::Ghost,
                        disable_rule,
                        cx.listener(move |this, _, _, cx| {
                            this.trigger_rule_toggle(tid, PerAppRule::LocalOnly, cx);
                        }),
                    ))
                    .child(btn(
                        format!("rule-pause-btn-{tid}"),
                        pick(tool.per_app_paused, "Resume", "Pause"),
                        Btn::Ghost,
                        disable_rule,
                        cx.listener(move |this, _, _, cx| {
                            this.trigger_rule_toggle(tid, PerAppRule::Paused, cx);
                        }),
                    ))
                    .child(act_btn(
                        format!("tool-preflight-btn-{tid}"),
                        pick(expanded, "Hide Diff", "Diff"),
                        Btn::Ghost,
                        cx.listener(move |this, _, _, cx| {
                            this.update_apps_ui(cx, |st| {
                                st.expanded_tool_preflight =
                                    (st.expanded_tool_preflight != Some(tid)).then_some(tid);
                            });
                        }),
                    ));
                v_flex()
                    .child(row_sub(
                        format!("{}{}", tool.name, pick(tool.wired, " · Wired", "")),
                        status_sub,
                        controls,
                        cx,
                    ))
                    .when(expanded, |el| {
                        let summary = if tool.preflight_summary.is_empty() {
                            "Click Scan PATH (Read-Only) to inspect target config paths.".to_owned()
                        } else {
                            tool.preflight_summary.clone()
                        };
                        el.child(div().px_3().pb_2().child(quiet_value(summary, cx)))
                    })
                    .into_any_element()
            })
            .collect();
        grouped_rows("apps-14-wirers-group", rows, cx)
    }

    fn render_firewall_and_neural_pii_group(
        &self,
        ui: &AppsUiState,
        stamp: AppsPostureStamp,
        can_mutate: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let download_allowed =
            !stamp.offline && stamp.effective_profile == SecurityProfile::PrivateCloud;
        let size = &ui.neural_pii_size_label;
        let version_tag = if ui.neural_pii_version.is_empty() {
            String::new()
        } else {
            format!(" · v{}", ui.neural_pii_version)
        };
        let neural_sub = if ui.neural_pii_busy {
            format!("Working on {size} NewmeanPII model (SHA-256 + size verified)…")
        } else if ui.neural_pii_installed {
            format!(
                "Installed on disk ({size} Apache-2.0 transformer; strictly separate from \
                 credential rules)."
            )
        } else if stamp.offline {
            format!(
                "Unavailable while Offline Session is active — download the {size} local model \
                 in Private cloud when online first."
            )
        } else if !download_allowed {
            format!(
                "Download requires Private cloud (All modes) — fetches the {size} model directly \
                 over HTTPS with SHA-256 verification."
            )
        } else {
            format!(
                "Optional {size} on-device NER transformer for names, organizations, phone \
                 numbers, and street addresses."
            )
        };
        let neural_action_btn = if ui.neural_pii_busy && ui.neural_pii_abort.is_some() {
            act_btn(
                "neural-pii-cancel-btn",
                "Cancel",
                Btn::Danger,
                cx.listener(|this, _, _, cx| {
                    this.update_apps_ui(cx, |st| {
                        if st.cancel_neural_pii_download() {
                            st.set_notice(NoticeTone::InfoBlue, "Cancelled Neural PII download.");
                        }
                    });
                }),
            )
        } else if ui.neural_pii_installed {
            btn(
                "neural-pii-install-btn",
                if ui.neural_pii_busy {
                    "Removing…"
                } else {
                    "Remove Model"
                },
                Btn::Ghost,
                !can_mutate || ui.neural_pii_busy,
                cx.listener(|this, _, _, cx| this.trigger_neural_pii_remove(cx)),
            )
        } else {
            btn(
                "neural-pii-install-btn",
                format!("Download {size}"),
                Btn::Ghost,
                !can_mutate || !download_allowed || ui.neural_pii_busy,
                cx.listener(|this, _, _, cx| this.trigger_neural_pii_download(cx)),
            )
        };

        let mut rows: Vec<AnyElement> = vec![
            switch_row(
                "Automatic secret blocking",
                "Blocks API keys, private keys, and credentials before requests leave this \
                 computer (saved to door-gateway-policy.json).",
                (
                    "fw-block-secrets-switch",
                    ui.block_secrets,
                    !can_mutate || ui.firewall_busy,
                ),
                cx.listener(|this, val: &bool, _, cx| {
                    this.trigger_firewall_policy_patch(Some(*val), None, None, cx);
                }),
                cx,
            ),
            switch_row(
                "Rewrite & rehydrate personal details",
                "Replaces emails, paths, wallet addresses, and Private words outbound; \
                 rehydrates locally in replies (never in tool arguments).",
                (
                    "fw-mask-entities-switch",
                    ui.mask_entities,
                    !can_mutate || ui.firewall_busy,
                ),
                cx.listener(|this, val: &bool, _, cx| {
                    this.trigger_firewall_policy_patch(None, Some(*val), None, cx);
                }),
                cx,
            ),
            row_sub(
                format!(
                    "On-device Neural PII detector (NewmeanPII{version_tag} · {} categories)",
                    TRACKED_LABELS.len()
                ),
                neural_sub,
                btn_pair(
                    neural_action_btn,
                    Switch::new("neural-pii-enable-switch")
                        .checked(ui.neural_pii_enabled)
                        .disabled(
                            !can_mutate
                                || !ui.neural_pii_installed
                                || ui.neural_pii_busy
                                || ui.firewall_busy,
                        )
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.trigger_firewall_policy_patch(None, None, Some(*checked), cx);
                        })),
                ),
                cx,
            ),
            action_row(
                "Interactive Secret Firewall Self-Test",
                "Runs live in memory with 0 bytes sent to verify secret blocking + PII round-trip.",
                (
                    "apps-firewall-demo-run",
                    "Run 0-Network Demo",
                    Btn::Primary,
                    false,
                ),
                cx.listener(|this, _, _, cx| {
                    this.update_apps_ui(cx, |st| {
                        st.firewall_demo = Some(run_secret_firewall_demo());
                    });
                }),
                cx,
            ),
        ];

        if let Some(demo) = ui.firewall_demo.clone() {
            rows.push(
                v_flex()
                    .id("apps-firewall-demo-result")
                    .px_3()
                    .py_2()
                    .gap_1()
                    .child(section_heading_xs(demo.summary))
                    .child(quiet_value(
                        format!(
                            "Blocked kinds: {} · Bytes sent: {}",
                            demo.detected_secret_kinds.join(", "),
                            demo.bytes_sent
                        ),
                        cx,
                    ))
                    .child(quiet_value(
                        format!(
                            "Masked outbound: {}",
                            end_truncate(&demo.masked_pii_output, 110)
                        ),
                        cx,
                    ))
                    .child(quiet_value(
                        format!(
                            "Restored locally (exact={}): {}",
                            demo.pii_roundtrip_exact,
                            end_truncate(&demo.restored_pii_output, 110)
                        ),
                        cx,
                    ))
                    .into_any_element(),
            );
        }

        grouped_rows("apps-firewall-neural-group", rows, cx)
    }
}

fn format_lease_scope_note(meta: Option<&RemoteLeaseMeta>) -> String {
    let Some(m) = meta else {
        return String::new();
    };
    let mut tags: Vec<String> = Vec::new();
    let has_context = m.allowed_tools.iter().any(|t| {
        matches!(
            t.as_str(),
            "cloak_get_profile"
                | "cloak_search_library"
                | "cloak_get_projects"
                | "cloak_pack_get"
                | "cloak_pack_list_handoffs"
        )
    });
    if has_context {
        tags.push("context".into());
    }
    if m.allowed_tools.iter().any(|t| t == "cloak_get_memory") {
        tags.push("memory".into());
    }
    if m.allowed_tools.iter().any(|t| t == "cloak_write_draft") {
        tags.push("drafts".into());
    }
    let mut domains: BTreeSet<&'static str> = BTreeSet::new();
    for tool in &m.allowed_tools {
        if let Some(desc) = find_domain_for_tool(tool) {
            domains.insert(desc.domain_id);
        }
    }
    for dom in domains {
        tags.push(dom.into());
    }
    let scope = if tags.is_empty() {
        String::new()
    } else {
        format!(" ({})", tags.join(", "))
    };
    let exp = chrono::DateTime::parse_from_rfc3339(&m.expires_at)
        .map(|dt| format!(" · expires {}", dt.format("%H:%M UTC")))
        .unwrap_or_default();
    format!("{scope}{exp}")
}
