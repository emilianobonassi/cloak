use super::rail_panels::{RailPanel, funds_session_open, rail_stack};
use super::shell::{input_strip, pf_row};
use super::*;
use cloak_core::app_platform::OwnerOnlyJournal;
use cloak_core::starfish::{self, MAX_ARCHIVE_BYTES as LIMIT, QUANTUM_STATUS_NOTICE};
use cloak_core::starfish_live::{StarfishLiveSnapshot as Snapshot, *};
use cloak_desktop_service::domains::wallet_review::custody_bridge::probe_private_funds_tor_socks;
use cloak_ui_kit::{Btn, btn, btn_pair, middle_truncate, selectable_row};
use gpui_kit::component::input::Input;
use serde::{Deserialize, Serialize};
use std::{io::Read, sync::Arc};
use wallet_clear_sign_core::{U256, format_exact_decimal};

const MAX_NOTES: usize = 200;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TacitRecoveredNote {
    #[serde(flatten)]
    entry: starfish::StarfishMove,
    example: bool,
    chain_id: u64,
    discovered_at: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TacitJournalFile {
    schema_version: u32,
    notes: Vec<TacitRecoveredNote>,
    operations: Vec<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_live_snapshot: Option<Snapshot>,
}
impl Default for TacitJournalFile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            notes: vec![],
            operations: vec![],
            last_live_snapshot: None,
        }
    }
}

type Saved<T = TacitJournalFile> = Result<T, String>;
fn vault(dir: &Path) -> OwnerOnlyJournal<TacitJournalFile> {
    OwnerOnlyJournal::new(dir.join("tacit").join("starfish-journal.json"))
}
fn load_vault_read_only(dir: &Path) -> Saved {
    vault(dir).load_read_only().map_err(|e| e.to_string())
}
fn edit(dir: &Path, f: impl FnOnce(&mut TacitJournalFile) -> Saved<bool>) -> Saved {
    let error = |e: std::io::Error| e.to_string();
    let (file, ()) = vault(dir).mutate_typed(|v| Ok((f(v)?, ())), error, error)?;
    Ok(file)
}
fn ingest_archive_json(dir: &Path, raw: &str, now: &str) -> Saved {
    let report = starfish::verify_archive(raw)?;
    edit(dir, |v| {
        let mut moves = report.moves;
        moves.retain(|m| !v.notes.iter().any(|n| n.entry.bookmark == m.bookmark));
        let count = v.notes.len();
        if count.saturating_add(moves.len()) > MAX_NOTES {
            let full = "Recovery vault is full (200/200 bookmarks); remove old entries first.";
            return Err(full.into());
        }
        for entry in moves {
            let note = TacitRecoveredNote {
                entry,
                example: report.example,
                chain_id: report.chain_id,
                discovered_at: now.into(),
            };
            v.notes.insert(0, note);
        }
        Ok(count != v.notes.len())
    })
}
fn remove_vault_note(dir: &Path, target: &str) -> Saved {
    edit(dir, |v| {
        let count = v.notes.len();
        v.notes.retain(|n| n.entry.bookmark != target);
        Ok(v.notes.len() != count)
    })
}
fn save_live_snapshot(dir: &Path, snap: impl FnOnce() -> Option<Snapshot>) -> Saved {
    edit(dir, |v| {
        v.last_live_snapshot = Some(snap().ok_or("Request cancelled.")?);
        Ok(true)
    })
}
fn read_archive(path: &Path) -> anyhow::Result<String> {
    cloak_core::storage::reject_symlink_path(path)?;
    let m = path.symlink_metadata()?;
    anyhow::ensure!(m.is_file() && !m.is_symlink(), "Choose a file.");
    let file = std::fs::File::open(path)?;
    anyhow::ensure!(file.metadata()?.is_file(), "Choose a file.");
    let raw = std::io::read_to_string(file.take((LIMIT + 1) as u64))?;
    anyhow::ensure!(raw.len() <= LIMIT, "Choose an archive up to 1 MiB.");
    Ok(raw)
}
fn normalize_tor_proxy(raw: &str) -> &str {
    let s = raw.trim();
    let path = s.strip_prefix("unix://").or(s.strip_prefix("unix:"));
    path.unwrap_or(s)
}
fn format_units_8(units: u128) -> String {
    format_exact_decimal(U256::from_u128(units), 8, true)
}
fn estimate_note_valuation(note: &TacitRecoveredNote, snap: Option<&Snapshot>) -> String {
    let pools = snap.map_or(&[][..], |s| &s.pools[..]);
    let mut values = Vec::new();
    for (asset, raw) in &note.entry.totals {
        let pool = pools.iter().find(|p| p.symbol.eq_ignore_ascii_case(asset));
        if let (Some(p), Ok(shares)) = (pool, raw.trim().parse::<u128>()) {
            let units = shares.saturating_mul(u128::from(p.share_price_e6)) / 1_000_000;
            values.push(format!("≈ {} {asset}", format_units_8(units)));
        } else {
            values.push(format!("{raw} {asset} share units"));
        }
    }
    values.join(" · ")
}
fn recovery_advisory(snap: Option<&Snapshot>) -> (NoticeTone, &'static str, String) {
    let title = "STARFISH V2 Exodus & Successor Advisory";
    let info = |body: &str| (NoticeTone::InfoBlue, title, body.to_owned());
    let warn = |title, body: &str| (NoticeTone::SecurityOrange, title, body.to_owned());
    match snap {
        None => info(QUANTUM_STATUS_NOTICE),
        Some(s) if s.stuck => warn("STARFISH V2 Escape Hatch Open", "Review recovery options."),
        Some(s) if s.retired => {
            let next = s.successor.as_deref().unwrap_or("unknown");
            warn("Successor Migration", &format!("Verify {next} first."))
        }
        Some(s) if s.frozen => warn("STARFISH V2 Paused", "Wait for transfers to resume."),
        Some(s) if s.dropping_verifier.is_some() => {
            let left = s.drop_at_unix.saturating_sub(s.fetched_at_unix);
            warn("Verifier Drop", &format!("7-day · {left}s left at check"))
        }
        Some(s) if s.ziren_active && s.sp1_active => info("Ziren WHIR + SP1 active at last check."),
        _ => warn("Reduced Verification", "A verifier is inactive."),
    }
}
type Request = Option<(u64, Arc<str>)>;
#[derive(Default, Clone)]
pub(super) struct TacitUiState {
    pub(super) pool_mining_opt_in: bool,
    prover_binary_verified: bool,
    live_snapshot: Option<Snapshot>,
    pq_report: Option<PqCoverageReport>,
    live_req: Request,
    pq_req: Request,
    vault_req: Request,
    archive_summary: String,
    vault_loaded: bool,
    vault_notes: Arc<[TacitRecoveredNote]>,
    contracts_expanded: bool,
    vanity_best: Option<VanityBatchResult>,
    vanity_iterations: u64,
}
#[derive(Clone)]
enum Job {
    Live,
    Pq,
    Load,
    Import,
    Remove(String),
}
impl TacitUiState {
    pub(super) fn cancel_in_flight(&mut self) {
        let pending = [self.live_req.take(), self.pq_req.take()];
        for (_, id) in pending.into_iter().flatten() {
            cancel_live_request(&id);
        }
        self.vault_req = None;
    }
    pub(super) fn teardown(&mut self, hard: bool) {
        self.cancel_in_flight();
        self.pool_mining_opt_in = false;
        if hard {
            *self = Self::default();
        }
    }
}
fn vanity_is_better(res: &VanityBatchResult, best: Option<&VanityBatchResult>) -> bool {
    let score = |r: &VanityBatchResult| (r.leading_zero_bits, r.total_zero_bytes);
    best.is_none_or(|b| score(res) > score(b))
}
fn mine(s: &mut PrivateFundsUiState) {
    let t = &mut s.tacit;
    let req = VanityMineRequest {
        scheme: VanityScheme::TacitCreate3,
        deployer: None,
        factory: None,
        init_code_hash: None,
        chain_id: 1,
        start_nonce: t.vanity_iterations,
        iterations: 512,
    };
    let res = match mine_vanity_batch(&req) {
        Ok(res) => res,
        Err(e) => return s.set_error(e),
    };
    t.vanity_iterations = res.next_nonce;
    if vanity_is_better(&res, t.vanity_best.as_ref()) {
        t.vanity_best = Some(res);
    }
    s.error_banner = None;
}

enum Reply {
    Status(Snapshot),
    Coverage(PqCoverageReport),
    Vault(TacitJournalFile),
}
impl WorkspaceWindow {
    fn run_tacit(&self, job: Job, cx: &mut Context<Self>) {
        let (network, slot): (bool, fn(&mut TacitUiState) -> &mut Request) = match job {
            Job::Live => (true, |t| &mut t.live_req),
            Job::Pq => (true, |t| &mut t.pq_req),
            _ => (false, |t| &mut t.vault_req),
        };
        cx.notify();
        let registry = cx.default_global::<state::PrivateFundsUiRegistry>();
        let s = registry.0.entry_mut(&self.window_id);
        if network && let Some((_, old)) = slot(&mut s.tacit).take() {
            return cancel_live_request(&old);
        }
        let Ok(snap0) = self.service.snapshot() else {
            return;
        };
        let (sgen, epoch) = (snap0.service_generation, snap0.policy_epoch);
        if snap0.locked || (network && (!funds_session_open(&snap0) || !snap0.tor_available)) {
            let tor = "Unlock Private Funds and connect Tor first.";
            return s.set_error(pick(network, tor, "Unlock Private Funds first."));
        }
        let addr = s.recipient_draft.trim().to_owned();
        if let (Job::Pq, Err(e)) = (&job, parse_address_strict(&addr, false)) {
            return s.set_error(e);
        }
        let (ui_gen, seq) = (s.ui_generation, s.next_async_seq());
        let id = uuid::Uuid::new_v4().to_string();
        let token = Arc::<str>::from(id.as_str());
        let active = Arc::downgrade(&token);
        *slot(&mut s.tacit) = Some((seq, token));
        let svc = self.service.clone();
        let current = move |svc: &DesktopService| {
            svc.snapshot().ok().filter(|s| {
                !s.locked
                    && (s.service_generation, s.policy_epoch) == (sgen, epoch)
                    && (!network || (funds_session_open(s) && s.tor_available))
            })
        };
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import Archive".into()),
        };
        let picker = matches!(job, Job::Import).then(|| cx.prompt_for_paths(options));
        let work = async move {
            let dir = &svc.data_dir();
            let valid = || current(&svc).filter(|_| active.strong_count() > 0);
            let live = valid().ok_or("Session changed.")?;
            let reply = match job {
                Job::Import => {
                    let picked = picker.ok_or("Cannot open file picker.")?.await;
                    let Some(paths) = picked.unwrap_or(Ok(None)).map_err(|e| e.to_string())? else {
                        return Ok(None);
                    };
                    let path = paths.first().ok_or("Select an archive.")?;
                    valid().ok_or("Session changed.")?;
                    let raw = read_archive(path).map_err(|e| e.to_string())?;
                    let now = chrono::Utc::now().to_rfc3339();
                    Reply::Vault(ingest_archive_json(dir, &raw, &now)?)
                }
                Job::Load => Reply::Vault(load_vault_read_only(dir)?),
                Job::Remove(key) => Reply::Vault(remove_vault_note(dir, &key)?),
                Job::Live | Job::Pq => {
                    let endpoint = probe_private_funds_tor_socks(dir);
                    let tor = endpoint.as_deref().map(normalize_tor_proxy);
                    let (rt, rid) = (svc.runtime_bridge(), Some(id.as_str()));
                    let (profile, off) = (live.security_profile, live.offline_session_enforced);
                    if matches!(job, Job::Pq) {
                        let check = fetch_pq_coverage(profile, off, tor, &addr, rid);
                        Reply::Coverage(rt.block_on(check).map_err(|e| e.message)?)
                    } else {
                        let fetch = fetch_starfish_live_status(profile, off, tor, rid);
                        let snap = rt.block_on(fetch).map_err(|e| e.message)?;
                        valid().ok_or("Request cancelled.")?;
                        save_live_snapshot(dir, || valid().map(|_| snap.clone()))?;
                        Reply::Status(snap)
                    }
                }
            };
            Ok::<_, String>(Some(reply))
        };
        cx.spawn(async move |weak, cx| {
            let result = cx.background_executor().spawn(work).await;
            let _ = weak.update(cx, |this, cx| {
                this.pf_update(cx, |s| {
                    let t = &mut s.tacit;
                    let done = slot(t).take_if(|(q, _)| *q == seq);
                    let valid = current(&this.service).is_some();
                    if done.is_none() || s.ui_generation != ui_gen || !valid {
                        return;
                    }
                    match result {
                        Ok(Some(Reply::Status(snap))) => t.live_snapshot = Some(snap),
                        Ok(Some(Reply::Coverage(r))) => t.pq_report = Some(r),
                        Ok(Some(Reply::Vault(v))) => {
                            t.vault_loaded = true;
                            t.vault_notes = v.notes.into();
                            t.live_snapshot = t.live_snapshot.take().or(v.last_live_snapshot);
                            t.archive_summary = format!("{} saved", t.vault_notes.len());
                        }
                        Ok(None) => return,
                        Err(e) => return s.set_error(e),
                    }
                    s.error_banner = None;
                })
            });
        })
        .detach();
    }
    pub(super) fn panel_tacit_view(&self, panel: RailPanel<'_>, cx: &mut Context<Self>) -> Div {
        let (st, sess) = (panel.state, panel.session);
        let (t, locked) = (&st.tacit, sess.locked);
        let blocked = !panel.policy.network_allowed || !sess.tor_available;
        let can_pool =
            panel.policy.network_allowed && sess.security_profile == SecurityProfile::PrivateCloud;
        let snap = t.live_snapshot.as_ref();
        let mut rows = vec![self.rail_runtime_status_row(st, cx)];
        let mut metrics = Vec::new();
        let label = pick(t.contracts_expanded, "Hide Contracts", "Show Contracts");
        let expand = |s: &mut PrivateFundsUiState| s.tacit.contracts_expanded ^= true;
        let toggle = self.state_button("tacit-contracts", label, false, expand, cx);
        let action = |id: &str, label: &'static str, disabled, job: Job| {
            let run = cx.listener(move |this, _, _, cx| this.run_tacit(job.clone(), cx));
            btn(id.to_owned(), label, Btn::Ghost, disabled, run)
        };
        let fetch = pick(t.live_req.is_some(), "Cancel", "Fetch Live via Tor");
        let mut pools = "Check pool balances and limits over Tor.".to_owned();
        if let Some(s) = snap {
            let legs = ["None", "Ziren", "SP1", "Ziren + SP1"];
            let active = legs[s.ziren_active as usize + 2 * s.sp1_active as usize];
            metrics = vec![
                ("Block Height", s.height.to_string(), "STARFISH"),
                ("Pending Queue", s.pending_queue.to_string(), "Moves"),
                ("Verifiers", active.into(), "Active"),
                ("Staked Seats", s.staked_seats.to_string(), "Seats"),
            ];
            let checked = chrono::DateTime::from_timestamp(s.fetched_at_unix as i64, 0);
            pools = format!("Last checked {}", checked.unwrap_or_default());
            for p in &s.pools {
                let (asset, pool, cap) = (&p.symbol, &p.pool_formatted, &p.cap_formatted);
                let (price, gain) = (&p.share_price_formatted, &p.yield_formatted);
                pools += &format!("\n{asset} {pool}/{cap} · share {price} · yield {gain}");
            }
        }
        let live = action("tacit-live", fetch, blocked, Job::Live);
        rows.push(pf_row("STARFISH V2 Pools", pools, live, cx));
        let load = action("tacit-load", "Load Vault", locked, Job::Load);
        let import = action("tacit-import", "Import Archive…", locked, Job::Import);
        let count = pick(t.vault_loaded, &t.archive_summary, "Vault not loaded");
        let id = "tacit-pinned-contracts";
        let title = "Bookmark Vault (0600) & Contracts";
        let mut detail = format!("{count} · Archive checks exclude Ziren and SP1 proofs.");
        if t.contracts_expanded {
            for c in starfish::registry_snapshot().contracts {
                detail += &format!("\n{} · {}", c.label, c.address);
            }
        }
        let actions = btn_pair(btn_pair(load, import), toggle);
        rows.push(selectable_row(id, title, detail, false, actions, cx));
        for (i, note) in t.vault_notes.iter().enumerate() {
            let n = &note.entry;
            let key = Job::Remove(n.bookmark.clone());
            let remove = action(&format!("tacit-remove-{i}"), "Remove", locked, key);
            let dest = middle_truncate(&n.destination, 16);
            let title = format!("Block {} · Move {} · {dest}", n.block, n.position);
            let value = estimate_note_valuation(note, snap);
            rows.push(pf_row(title, value, remove, cx));
        }
        let addr = st.recipient_draft.trim();
        let mut pq = "Check an Ethereum address on four chains via Tor.".to_owned();
        let same = |r: &&PqCoverageReport| r.account.eq_ignore_ascii_case(addr);
        if let Some(r) = t.pq_report.as_ref().filter(same) {
            pq = format!("{} / {} protected", r.protected_count, r.total_chains);
            if r.contested_count > 0 {
                pq += &format!(" · {} contested", r.contested_count);
            }
            for c in &r.chains {
                pq += &format!("\n{}: {}", c.chain_name, c.status);
            }
        }
        let label = pick(t.pq_req.is_some(), "Cancel", "Check via Tor");
        let check = action("tacit-pq", label, blocked, Job::Pq);
        rows.push(pf_row("ERC-8810 PQ Backup", pq, check, cx));
        let field = div().flex_1().min_w(px(260.));
        rows.push(match &st.inputs {
            Some(inp) => input_strip(field.child(Input::new(&inp.recipient).id("tacit-address"))),
            None => input_strip(self.edit_inputs("tacit-edit", "Enter Address…", cx)),
        });
        let mut best = format!("Factory {CREATEX_FACTORY} · {} salts", t.vanity_iterations);
        if let Some(r) = &t.vanity_best {
            let (bits, gas) = (r.leading_zero_bits, r.calldata_gas_saved);
            let (addr, salt) = (&r.predicted_address, &r.salt);
            best += &format!("\n{addr} · {bits} zero bits · ~{gas} gas saved\nSalt {salt}");
        }
        let step = self.state_button("tacit-vanity-step", "Mine 512 Salts", locked, mine, cx);
        let (id, title) = ("tacit-vanity-best-readout", "CreateX Vanity Salt Miner");
        rows.push(selectable_row(id, title, best, true, step, cx));
        let label = pick(t.pool_mining_opt_in, "Pool Opt-In On", "Local Only");
        let flip = |s: &mut PrivateFundsUiState| s.tacit.pool_mining_opt_in ^= true;
        let pool = self.state_button("tacit-pool-optin", label, !can_pool, flip, cx);
        const DIRS: &[&str] = &["tacit", "binaries", ""];
        let labels = ("Binary Verified", "Verify Local Binary");
        let flags = (t.prover_binary_verified, Btn::Primary, locked);
        let check = |w: &Self| w.verify_sidecar("CLOAK_TACIT_PROVER_BIN", "tacit-prover", DIRS);
        let record = |s: &mut PrivateFundsUiState, ok| s.tacit.prover_binary_verified = ok;
        let verify = self.verify_button("tacit-verify-prover", labels, flags, check, record, cx);
        let sub = "Verifies the installed tacit-prover binary against the bundled SHA-256 manifest. \
                   Subprocess launch is not enabled in GPUI yet.";
        let buttons = btn_pair(pool, verify);
        rows.push(pf_row("Local tacit-prover Binary", sub, buttons, cx));
        let advisory = Some(recovery_advisory(snap));
        rail_stack(advisory, metrics, "tacit-core-group", rows, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cloak_core::trust_bundle::sha256_hex;
    use serde_json::json;
    use std::fs;

    fn archive() -> String {
        fn digest(tag: u8, bytes: &[u8]) -> String {
            let mut input = b"tacit-v2-list".to_vec();
            input.push(tag);
            input.extend(1u64.to_be_bytes());
            input.extend_from_slice(bytes);
            sha256_hex(&input)
        }
        fn hex(bytes: &[u8]) -> String {
            bytes.iter().map(|b| format!("{b:02x}")).collect()
        }
        let mut movement = [0xbb; 52];
        movement[..20].fill(0xaa);
        let mut totals = [0; 96];
        totals[12..32].fill(0xaa);
        totals[63] = 1;
        totals[80..].copy_from_slice(&100_000_001u128.to_be_bytes());
        let mut words = vec!["00".repeat(32); 18];
        words[0] = "11".repeat(32);
        words[1] = "22".repeat(32);
        words[9] = "33".repeat(32);
        words[15] = digest(6, &movement);
        words[16] = digest(7, &totals);
        json!({
            "chainId": 31337, "lander": starfish::STARFISH_EXAMPLE_LANDER,
            "genesis": format!("0x{}", words[0]), "relation": format!("0x{}", words[9]),
            "count": 1, "blocks": [{
                "publicValues": format!("0x{}", words.concat()), "state": format!("0x{}", words[1]),
                "migrations": format!("0x{}", hex(&movement)), "migrationTotals": format!("0x{}", hex(&totals))
            }]
        }).to_string()
    }

    fn snapshot() -> Snapshot {
        let mut results = vec![format!("0x{:064x}", 0); 22];
        results[13..17].fill(format!("0x{:0128x}", 0));
        decode_starfish_live_batch(&results, "fixture", 123).unwrap()
    }

    #[core::prelude::v1::test]
    fn normalizes_only_unix_prefixes() {
        for path in ["unix:/a", "unix:///a", "  unix:/a \t", " /a "] {
            assert_eq!(normalize_tor_proxy(path), "/a");
        }
        let tcp = "socks5h://127.0.0.1:9050";
        assert_eq!(normalize_tor_proxy(&format!(" {tcp} ")), tcp);
    }

    #[core::prelude::v1::test]
    fn empty_vault_load_is_read_only() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = load_vault_read_only(tmp.path()).unwrap();
        assert_eq!(vault.schema_version, 1);
        assert!(vault.notes.is_empty());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    #[core::prelude::v1::test]
    fn import_deduplicates_and_preserves_existing_operations_and_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let path = dir.join("tacit").join("starfish-journal.json");
        let operations = vec![json!({"tx": "0xabc", "extra": [null, 9, {"nested": true}]})];
        fs::create_dir(dir.join("tacit")).unwrap();
        fs::write(
            &path,
            json!({"schemaVersion": 1, "operations": operations}).to_string(),
        )
        .unwrap();
        let raw = archive();
        let first = ingest_archive_json(dir, &raw, "first").unwrap();
        assert_eq!(first.notes.len(), 1);
        assert_eq!(first.operations, operations);
        assert_eq!(first.notes[0].chain_id, 31337);
        assert!(first.notes[0].example);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let again = ingest_archive_json(dir, &raw, "second").unwrap();
        assert_eq!(again.notes.len(), 1);
        assert_eq!(again.notes[0].discovered_at, "first");
        let stored: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let note = &stored["notes"][0];
        assert_eq!(note["bookmark"], first.notes[0].entry.bookmark);
        assert_eq!(note["block"], 1);
        assert_eq!(note["position"], 0);
        assert_eq!(note["totals"]["ETH"], "100000001");
        assert_eq!(note["discoveredAt"], "first");
        assert!(stored.get("lastLiveSnapshot").is_none());
        save_live_snapshot(dir, || Some(snapshot())).unwrap();
        let before_cancel = fs::read(&path).unwrap();
        assert!(save_live_snapshot(dir, || None).is_err());
        assert_eq!(fs::read(&path).unwrap(), before_cancel);
        remove_vault_note(dir, &first.notes[0].entry.bookmark).unwrap();
        let saved = load_vault_read_only(dir).unwrap();
        assert!(saved.notes.is_empty());
        assert_eq!(saved.last_live_snapshot, Some(snapshot()));
        assert_eq!(saved.operations, operations);
        let unchanged = fs::read(&path).unwrap();
        remove_vault_note(dir, "absent").unwrap();
        assert_eq!(fs::read(&path).unwrap(), unchanged);
    }

    #[core::prelude::v1::test]
    fn full_vault_rejects_new_moves_without_overwriting_any_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let raw = archive();
        let mut vault = ingest_archive_json(dir, &raw, "first").unwrap();
        let mut note = vault.notes.pop().unwrap();
        for i in 0..MAX_NOTES {
            note.entry.bookmark = format!("prior-{i}");
            vault.notes.push(note.clone());
        }
        let path = dir.join("tacit").join("starfish-journal.json");
        let bytes = serde_json::to_vec(&vault).unwrap();
        fs::write(&path, &bytes).unwrap();
        let err = ingest_archive_json(dir, &raw, "second").unwrap_err();
        assert_eq!(
            err,
            "Recovery vault is full (200/200 bookmarks); remove old entries first."
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
        remove_vault_note(dir, "prior-0").unwrap();
        let full = ingest_archive_json(dir, &raw, "second").unwrap();
        assert_eq!(full.notes.len(), 200);
        assert_eq!(full.notes[0].discovered_at, "second");
        assert_eq!(
            ingest_archive_json(dir, &raw, "third").unwrap().notes.len(),
            200
        );
    }

    #[core::prelude::v1::test]
    fn reads_only_bounded_regular_utf8_archives() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("archive.json");
        assert!(read_archive(tmp.path()).is_err());
        fs::write(&path, [0xff]).unwrap();
        assert!(read_archive(&path).is_err());
        fs::write(&path, vec![b' '; starfish::MAX_ARCHIVE_BYTES + 1]).unwrap();
        assert!(read_archive(&path).is_err());
        fs::write(&path, archive()).unwrap();
        assert_eq!(read_archive(&path).unwrap(), archive());
        #[cfg(unix)]
        {
            let link = tmp.path().join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(read_archive(&link).is_err());
        }
    }

    #[core::prelude::v1::test]
    fn recovery_advisories_prioritize_escape_over_migration_and_pause() {
        assert_eq!(
            recovery_advisory(None),
            (
                NoticeTone::InfoBlue,
                "STARFISH V2 Exodus & Successor Advisory",
                starfish::QUANTUM_STATUS_NOTICE.into()
            )
        );
        let mut snap = snapshot();
        assert!(
            recovery_advisory(Some(&snap))
                .2
                .contains("Ziren WHIR + SP1")
        );
        snap.dropping_verifier = Some(1);
        snap.drop_at_unix = snap.fetched_at_unix + 7200;
        assert!(recovery_advisory(Some(&snap)).2.contains("7-day"));
        snap.frozen = true;
        assert!(recovery_advisory(Some(&snap)).1.contains("Paused"));
        snap.retired = true;
        snap.successor = Some("0x123".into());
        assert!(recovery_advisory(Some(&snap)).2.contains("0x123"));
        snap.stuck = true;
        let (tone, title, _) = recovery_advisory(Some(&snap));
        assert_eq!(tone, NoticeTone::SecurityOrange);
        assert_eq!(title, "STARFISH V2 Escape Hatch Open");
    }

    #[core::prelude::v1::test]
    fn estimates_match_symbols_and_keep_eight_decimal_places() {
        assert_eq!(format_units_8(0), "0");
        assert_eq!(format_units_8(1), "0.00000001");
        assert_eq!(format_units_8(123_400_000), "1.234");
        assert_eq!(format_units_8(200_000_000), "2");
        let tmp = tempfile::tempdir().unwrap();
        let vault = ingest_archive_json(tmp.path(), &archive(), "now").unwrap();
        let note = &vault.notes[0];
        let mut snap = snapshot();
        snap.pools[0].symbol = "eth".into();
        snap.pools[0].share_price_e6 = 1_250_000;
        assert!(estimate_note_valuation(note, Some(&snap)).contains("1.25000001 ETH"));
        assert!(estimate_note_valuation(note, None).contains("100000001"));
    }

    fn vanity(bits: u8, zeros: u8) -> VanityBatchResult {
        VanityBatchResult {
            scheme: VanityScheme::TacitCreate3,
            salt: "fixture".into(),
            predicted_address: "0x123".into(),
            leading_zero_bits: bits,
            leading_zero_bytes: bits / 8,
            total_zero_bytes: zeros,
            calldata_gas_saved: u32::from(zeros) * 12,
            iterations_run: 512,
            next_nonce: 512,
            elapsed_ms: 1,
        }
    }

    #[core::prelude::v1::test]
    fn vanity_breaks_ties_by_total_zero_bytes() {
        let best = vanity(10, 2);
        assert!(vanity_is_better(&best, None));
        assert!(!vanity_is_better(&best, Some(&best)));
        assert!(!vanity_is_better(&vanity(9, 4), Some(&best)));
        assert!(vanity_is_better(&vanity(11, 1), Some(&best)));
        assert!(vanity_is_better(&vanity(10, 3), Some(&best)));
    }

    #[core::prelude::v1::test]
    fn teardown_cancels_both_reads_and_clears_sensitive_state_on_disconnect() {
        let tmp = tempfile::tempdir().unwrap();
        let vault = ingest_archive_json(tmp.path(), &archive(), "now").unwrap();
        let mut state = TacitUiState {
            pool_mining_opt_in: true,
            prover_binary_verified: true,
            live_snapshot: Some(snapshot()),
            pq_report: Some(PqCoverageReport {
                account: "0x123".into(),
                registry: ERC8810_PQ_REGISTRY.into(),
                fetched_at_unix: 123,
                protected_count: 0,
                total_chains: 4,
                contested_count: 0,
                chains: vec![],
            }),
            live_req: Some((1, "test-live".into())),
            pq_req: Some((2, "test-pq".into())),
            archive_summary: "Imported".into(),
            vault_loaded: true,
            vault_notes: vault.notes.into(),
            contracts_expanded: true,
            vanity_best: Some(vanity(10, 2)),
            vanity_iterations: 512,
            ..Default::default()
        };
        state.teardown(false);
        assert!(!state.pool_mining_opt_in);
        assert!(state.live_req.is_none() && state.pq_req.is_none());
        assert!(state.prover_binary_verified && state.vault_loaded);
        assert!(state.live_snapshot.is_some() && state.pq_report.is_some());
        assert_eq!(state.vanity_iterations, 512);
        state.teardown(true);
        assert!(!state.prover_binary_verified && !state.contracts_expanded);
        assert!(state.live_snapshot.is_none() && state.pq_report.is_none());
        assert!(state.archive_summary.is_empty());
        assert!(state.vault_notes.is_empty() && !state.vault_loaded);
        assert!(state.vanity_best.is_none());
        assert_eq!(state.vanity_iterations, 0);
    }
}
