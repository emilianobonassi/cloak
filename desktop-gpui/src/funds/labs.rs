//! Public documents for experimental networks. Every reader is offline and
//! deliberately separate from the wallet and any host approval mechanism.
use super::{
    read::{chain, grouped, time, uint},
    view::controls,
    *,
};
use cloak_core::{
    seal, starfish,
    starfish_live::{eip55_checksum, parse_address_strict, parse_bytes32_strict},
    zama::{journal::ZamaVerifiedWrapperCache, policy::ZamaNetwork, registry::*},
};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Lab {
    PQ,
    Aztec,
    Tacit,
    Seal,
    Zama,
}

impl Lab {
    pub fn from_page(key: &str) -> Option<Self> {
        match key {
            "ethereum" => Some(Self::PQ),
            "aztec" => Some(Self::Aztec),
            "tacit" => Some(Self::Tacit),
            "seal" => Some(Self::Seal),
            "zama" => Some(Self::Zama),
            _ => None,
        }
    }

    pub fn inspect(self, data: &Value, bytes: &[u8]) -> Read<Vec<Review>> {
        Ok(match self {
            Self::PQ => vec![frames(data)?],
            Self::Aztec => aztec(data)?,
            Self::Tacit if data.is_array() => vec![status::public_archive(data)?],
            Self::Tacit => {
                starfish_archive(std::str::from_utf8(bytes).map_err(|_| "Choose a STARFISH archive in UTF-8.")?)?
            }
            Self::Seal if data.get("result").is_some() => vec![status::public_code(data, false)?],
            Self::Seal => vec![seal_deployment(
                std::str::from_utf8(bytes).map_err(|_| "Choose a SEAL deployment in UTF-8.")?,
                false,
            )?],
            Self::Zama => vec![zama_lookup(data)?],
        })
    }

    fn import(self) -> (&'static str, &'static str) {
        match self {
            Self::PQ => (
                "Review a devnet file",
                "Compare a Hegota or Daisugi manifest, a frame receipt or the gas and timing fields of an EIP-8182 plan.",
            ),
            Self::Aztec => {
                ("Review testnet activity", "Open a public submission or reconciliation report labeled testnet.")
            }
            Self::Tacit => (
                "Check a STARFISH archive",
                "Check archive continuity and migration lists, or read a public batch of 22 pool and status results.",
            ),
            Self::Seal => (
                "Compare a SEAL deployment",
                "Compare a Sepolia deployment or a public code response with Cloak’s bundled hashes.",
            ),
            Self::Zama => (
                "Check a wrapper record",
                "Review a Sepolia USDC registry result or a saved public wrapper record. A listed address alone can’t establish validity.",
            ),
        }
    }
}

impl Workspace {
    pub(super) fn lab_page(&self, app: Lab, cx: &Context<Self>) -> Div {
        let (label, description) = app.import();
        let mut body = stack();
        let upload=||self.funds_import("lab-open",label,description,FileKind::Lab(app),cx);
        if app != Lab::Aztec {
            body = body.child(upload());
        }
        if let Some(field) = self.funds.lookup.get(&app) {
            let (what, hint) = match app {
                Lab::Aztec => (
                    "Check a testnet handle or request",
                    "Enter a handle or a public zk.money request. Keep claim links and keys out of this field.",
                ),
                Lab::Seal => (
                    "Check a public SEAL address",
                    "Check the 1,758-character format and checksum. The review keeps only a short fingerprint.",
                ),
                _ => ("Tacit register", "Filter the bundled contracts by name, category or address."),
            };
            let value = field.read(cx).value();
            let empty = value.trim().is_empty();
            let (label, disabled) = if app == Lab::Tacit {
                let n = contracts(value.trim()).count();
                (format!("Browse {n}"), n == 0)
            } else {
                ("Check".to_owned(), empty)
            };
            let mut actions = controls(cx).child(
                button("lab-check", label)
                    .when(app == Lab::Aztec, |b| b.primary())
                    .disabled(disabled)
                    .on_click(cx.listener(move |s, _, w, cx| s.check_public_value(app, w, cx))),
            );
            if !empty {
                actions = actions.child(button("lab-clear", "Clear").ghost().on_click(
                    cx.listener(move |s, _, w, cx| s.funds.lookup[&app].update(cx, |f, cx| f.set_value("", w, cx))),
                ));
            }
            body = body.child(
                panel(cx)
                    .p_4()
                    .gap_2()
                    .child(section(what))
                    .child(caption(hint, cx))
                    .child(Input::new(field).id("lab-value").aria_label(what).small())
                    .when_some(self.funds.input_error(), |v, error| {
                        v.child(caption(error, cx).text_color(cx.theme().danger))
                    })
                    .when(app == Lab::Tacit && disabled, |v| {
                        v.child(caption("No bundled contract matches. Try a shorter name or address.", cx))
                    })
                    .child(actions),
            );
        }
        let mut reference = panel(cx);
        match app {
            Lab::PQ => {
                for (i, (id, name, _)) in DEVNETS.iter().copied().enumerate() {
                    if i > 0 {
                        reference = reference.child(divider(cx));
                    }
                    reference = reference.child(row(
                        name,
                        format!("Network ID {id} · Bundled reference"),
                        button(("lab-profile", i), "Inspect")
                            .accessibility_label(format!("Inspect {name}"))
                            .on_click(cx.listener(move |s, _, _, cx| s.review_funds(Ok(devnet_profile(i)), cx))),
                        self.narrow,
                        cx,
                    ));
                }
            }
            Lab::Aztec => return body.child(upload()),
            Lab::Tacit => return body,
            Lab::Seal => {
                reference = reference.child(row(
                    "Pinned Sepolia configuration",
                    "Inspect the bundled reference without starting SEAL.",
                    button("lab-seal", "Inspect").on_click(cx.listener(|s, _, _, cx| {
                        let result = seal::canonical_sepolia_config_json()
                            .map_err(|_| "The bundled configuration is unavailable.")
                            .and_then(|raw| seal_deployment(&raw, true));
                        s.review_funds(result, cx);
                    })),
                    self.narrow,
                    cx,
                ));
            }
            Lab::Zama => {
                reference = reference.child(row(
                    "Who can see or spend?",
                    "Compare delegated access, spending permissions and token observers.",
                    button("lab-access", "Review")
                        .on_click(cx.listener(|s, _, _, cx| s.review_funds(Ok(zama_access()), cx))),
                    self.narrow,
                    cx,
                ));
            }
        }
        body.child(reference)
    }

    pub(super) fn check_public_value(&mut self, app: Lab, w: &mut Window, cx: &mut Context<Self>) {
        let field = &self.funds.lookup[&app];
        let value = field.read(cx).value();
        let report = match app {
            Lab::Tacit => {
                let entries =
                    contracts(value.trim()).map(|item| Entry::prepare(contract(item), None)).collect::<Items>();
                if !entries.is_empty() {
                    self.funds.row.update(cx, |r, cx| r.set_value("", w, cx));
                    self.preview_funds(entries, cx);
                }
                return;
            }
            Lab::Seal if !value.trim().is_empty() => seal_address(value.trim()),
            Lab::Aztec if !value.trim().is_empty() => zk_money::inspect(&value),
            _ => return,
        };
        if report.is_ok() || value.contains("://") {
            field.update(cx, |f, cx| f.set_value("", w, cx));
        }
        self.review_field(report, cx);
    }
}

fn contract(item: starfish::TacitContractEntry) -> Review {
    let mut r = Review::new("tacit", item.label, item.category);
    r.outcome = Outcome::Snapshot;
    r.line("Bundled address", item.address);
    r.note("This is a local reference. No live contract or deployment was checked.");
    r
}

fn contracts(query: &str) -> impl Iterator<Item = starfish::TacitContractEntry> + use<> {
    let q = query.to_lowercase();
    starfish::registry_snapshot().contracts.into_iter().filter(move |item| {
        q.is_empty() || [&item.label, &item.category, &item.address].iter().any(|s| s.to_lowercase().contains(&q))
    })
}

fn starfish_archive(raw: &str) -> Read<Vec<Review>> {
    let source = starfish::verify_archive(raw)
        .map_err(|_| "Use a complete STARFISH V2 archive from the first block, up to 1 MB.")?;
    let mut r = Review::new("tacit", "STARFISH V2 archive", if source.example { "Example chain" } else { "Ethereum" });
    r.outcome = Outcome::Snapshot;
    r.line("Blocks", number(source.block_count));
    r.line("Migration items", number(source.moves.len()));
    let destinations = source.moves.iter().map(|m| &m.destination).collect::<HashSet<_>>().len();
    r.line("Destinations", number(destinations));
    r.note("The archive passed the continuity and migration list checks. The proof systems and live chain state were not checked.");
    let mut items = vec![r];
    for movement in source.moves {
        let mut r = Review::new(
            "tacit",
            "Migration item",
            format!("Block {} · Position {}", number(movement.block), number(movement.position)),
        );
        r.outcome = Outcome::Snapshot;
        r.line("Destination", movement.destination);
        r.line("Item", movement.item);
        for (asset, total) in movement.totals {
            r.line(format!("Destination total · {asset}"), total);
        }
        r.line("Bookmark", movement.bookmark);
        r.note("Totals belong to this destination. Several items can share the same totals.");
        items.push(r);
    }
    Ok(items)
}

fn seal_address(value: &str) -> Read<Review> {
    let summary = seal::validate_seal_address(value)
        .map_err(|_| "Check the format and checksum. Copy the full address including SEAL_.")?;
    let mut r = Review::new("seal", "SEAL address check", "Sepolia · Format only");
    r.outcome = Outcome::Snapshot;
    r.line("Fingerprint", summary.fingerprint);
    r.line("Characters", number(summary.length));
    r.note("The checksum matched. No ownership or payment information was checked.");
    Ok(r)
}

fn seal_deployment(raw: &str, bundled: bool) -> Read<Review> {
    let checked = seal::validate_deployment_config(raw, None)
        .map_err(|_| "Check the Sepolia network, deployment block and contract hashes.")?;
    let title = if bundled { "SEAL reference" } else { "SEAL deployment" };
    let mut r = Review::new("seal", title, "Ethereum Sepolia");
    r.outcome = Outcome::Snapshot;
    r.line("Network ID", checked.chain_id);
    r.line("Pool", checked.pool);
    r.line("Starting block", grouped(&checked.from_block.to_string()));
    r.line(if bundled { "Bundled code hashes" } else { "Matching code hashes" }, number(checked.verified_code_hashes));
    r.line("Configured host", checked.rpc_host);
    r.note(if bundled {
        "These values ship with this build."
    } else {
        "The file matches the bundled values checked here."
    });
    r.note("No live contracts or relayers were checked.");
    Ok(r)
}

fn zama_access() -> Review {
    let deployment = reviewed_zama_deployment(ZamaNetwork::Sepolia);
    let mut r = Review::new("zama", "Token access", "Sepolia · Bundled reference");
    r.outcome = Outcome::Snapshot;
    r.line("Viewers", "A viewing grant lets an app read the amounts covered by the grant.");
    r.line("Operators", "Spending permission is separate. A time limit alone places no cap on the amount.");
    r.line("Observers", "A token owner can appoint an observer. The holder cannot revoke that appointment.");
    if let Some(registry) = deployment.wrapper_registry_address {
        r.line("Wrapper registry", registry);
    }
    for asset in deployment.curated_assets {
        r.line(asset.display_name, asset.underlying_address);
    }
    r.note("No live permissions were inspected or changed.");
    r
}

fn zama_lookup(data: &Value) -> Read<Review> {
    let mut r = Review::new("zama", "Wrapper record", "Sepolia · USDC");
    if data.get("network").is_some_and(|n| n != "sepolia")
        || data.get("chainId").is_some_and(|id| chain(id) != Ok(seal::SEPOLIA_CHAIN_ID))
    {
        return Err("Only Sepolia wrapper records are supported.");
    }
    let (underlying, wrapper, status) = if data.get("verificationStatus").is_some() && data.get("isValid").is_none() {
        let record: ZamaVerifiedWrapperCache =
            serde_json::from_value(data.clone()).map_err(|_| "Choose a complete Zama wrapper record.")?;
        if record.network != ZamaNetwork::Sepolia {
            return Err("Only Sepolia wrapper records are supported.");
        }
        r.observed = Some(
            DateTime::parse_from_rfc3339(&record.checked_at)
                .map_err(|_| "The check date in this record is unreadable.")?
                .timestamp(),
        );
        match record.observer_policy {
            ZamaTokenObserverPolicy::NoneDetected { checked_at_block, .. } => {
                r.line("Observer", format!("None reported at block {}", grouped(&checked_at_block.to_string())))
            }
            ZamaTokenObserverPolicy::Appointed { observer_address, .. } => {
                let a =
                    parse_address_strict(&observer_address, false).map_err(|_| "This observer address is invalid.")?;
                r.line("Token observer", eip55_checksum(&a));
                r.note("The holder cannot revoke a token owner’s observer appointment.");
            }
            ZamaTokenObserverPolicy::Unknown { .. } => r.line("Observer", "Unknown"),
        }
        (record.underlying_address, Some(record.wrapper_address), record.verification_status)
    } else {
        if data.get("network").is_none() && data.get("chainId").is_none() {
            return Err("Choose a Sepolia registry result.");
        }
        let registries = [data.get("registry"), data.get("wrapperRegistry")];
        if registries.iter().all(Option::is_none)
            || registries
                .into_iter()
                .flatten()
                .any(|v| !v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(SEPOLIA_WRAPPER_REGISTRY_ADDRESS)))
        {
            return Err("Choose a result from the Sepolia wrapper registry in Cloak’s reference.");
        }
        let underlying = data["underlyingToken"].as_str().ok_or("This lookup is missing its underlying token.")?;
        let valid = data["isValid"].as_bool().ok_or("The lookup must include the registry’s isValid result.")?;
        let (state, wrapper) = verify_wrapper_registry_lookup(underlying, valid, data["wrapperAddress"].as_str())
            .map_err(|_| "The token or wrapper address is invalid.")?;
        if valid && wrapper.is_none()
            || data.get("verificationStatus").is_some_and(|label| label != &serde_json::json!(state))
        {
            return Err("The status and registry response disagree. Check the original file.");
        }
        if let Some(n) = data["checkedAtBlock"].as_u64() {
            r.line("Block", grouped(&n.to_string()));
        }
        (underlying.to_owned(), wrapper, state)
    };
    if !underlying.eq_ignore_ascii_case(SEPOLIA_USDC_ADDRESS) {
        return Err("This record isn’t for the Sepolia USDC token in Cloak’s reference.");
    }
    wrapper_status(&mut r, status, wrapper)?;
    r.note("This file cannot establish that the wrapper is currently valid. No token access was granted.");
    Ok(r)
}

pub(super) fn wrapper_status(
    r: &mut Review,
    status: ZamaWrapperVerificationStatus,
    wrapper: Option<String>,
) -> Read<()> {
    r.line("Registry", SEPOLIA_WRAPPER_REGISTRY_ADDRESS);
    r.line("Underlying token", SEPOLIA_USDC_ADDRESS);
    if let Some(address) = wrapper {
        let raw = parse_address_strict(&address, false)
            .map_err(|_| "The wrapper address is invalid or has a checksum mismatch.")?;
        r.line("Reported wrapper", eip55_checksum(&raw));
    }
    use ZamaWrapperVerificationStatus::*;
    r.line(
        "Status reported",
        match status {
            VerifiedValid => "Listed as valid",
            Revoked => "Revoked",
            Unregistered => "Unregistered",
            Unverified => "Unverified",
        },
    );
    r.outcome = if status == VerifiedValid { Outcome::Snapshot } else { Outcome::Attention };
    if status == Revoked {
        r.note("The registry result marks the listed wrapper as revoked.");
    }
    Ok(())
}

// Pinned public profiles in ShieldedWalletPqFrames.swift and PqaiEthereumSession.swift.
const DEVNETS: [(u64, &str, &str); 2] = [
    (705_632_405, "Hegota Devnet-0", "0x5007c225d6a8656c8d3e01ec3cfa9823490b8df1f5e3835999162d7bfc48a758"),
    (701_563_864, "Daisugi Devnet-0", "0x3c3a46744395b7beae03e0f994ec80c46d1b8d7646aced7e7b0501dcded7765d"),
];

fn devnet_profile(i: usize) -> Review {
    let (id, name, genesis) = DEVNETS[i];
    let mut r = Review::new("ethereum", name, "Bundled reference");
    r.outcome = Outcome::Snapshot;
    r.line("Network ID", id);
    r.line("Genesis block", genesis);
    r.line("Execution gas limit", "100,000");
    r.line("State gas limit", "500,000");
    r.note(if i == 0 {
        "Experimental frame review only. The bundled profile does not establish that a feature is deployed."
    } else {
        "Archived network. These values are for comparing older files."
    });
    r
}

fn frames(json: &Value) -> Read<Review> {
    let id = chain(&json["chainId"])?;
    let Some(index) = DEVNETS.iter().position(|p| p.0 == id) else {
        return Err(
            "Only Hegota and Daisugi devnet files can be reviewed. Mainnet and public testnets are unsupported.",
        );
    };
    let (_, name, genesis) = DEVNETS[index];
    let genesis_info = json.get("elGenesisBlockHash").or_else(|| json.get("genesisHash"));
    let statuses = json.get("frameStatuses").or_else(|| json.get("frameReceipts"));
    let plan = json.get("poolVerifyExecGas").or_else(|| json.get("frameExpiry"));
    if [genesis_info, statuses, plan].into_iter().flatten().count() > 1 {
        return Err("Choose one manifest, frame receipt or plan at a time.");
    }
    if let Some(field) = genesis_info {
        let provided = read::hash(field)?;
        if let Some(other) = json.get("genesisHash")
            && read::hash(other)? != provided
        {
            return Err("The two genesis values disagree. Check the original devnet manifest.");
        }
        let mut r = devnet_profile(index);
        r.title = "Devnet manifest".into();
        r.context = name.into();
        let matches = provided == genesis;
        if !matches {
            r.outcome = Outcome::Attention;
        }
        r.line("From the file", provided);
        r.line("Genesis comparison", if matches { "Matches this build" } else { "Different genesis block" });
        return Ok(r);
    }
    if let Some(list) = statuses {
        if json.get("frameStatuses").is_some() && json.get("frameReceipts").is_some() {
            return Err("This file contains two frame lists. Review one receipt at a time.");
        }
        let rows = list
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 256)
            .ok_or("Choose a receipt with 1 to 256 frame results.")?;
        let mut r = Review::new("ethereum", "Frame receipt", name);
        let mut groups = [Vec::new(), Vec::new(), Vec::new()];
        for (i, raw) in rows.iter().enumerate() {
            let status = raw.get("status").unwrap_or(raw);
            let code = match status.as_str() {
                Some("reverted") => 0,
                Some("succeeded") => 1,
                Some("skipped_atomic_batch") => 2,
                _ => uint(status)?,
            };
            if code > 2 {
                return Err("One of the frame results is unknown. Check the original receipt.");
            }
            groups[code as usize].push(i + 1);
        }
        let [failed, passed, skipped] = &groups;
        r.outcome = if passed.len() == rows.len() {
            Outcome::ReportedSuccess
        } else if passed.is_empty() && !failed.is_empty() {
            Outcome::ReportedFailure
        } else {
            Outcome::Attention
        };
        for (label, indices) in [("Reverted", failed), ("Skipped", skipped), ("Succeeded", passed)] {
            let info = if indices.is_empty() {
                "None".into()
            } else {
                indices
                    .chunk_by(|a, b| *b == *a + 1)
                    .map(|group| match group {
                        [one] => one.to_string(),
                        _ => format!("{}–{}", group[0], group[group.len() - 1]),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            r.line(format!("{label} · {}", number(indices.len())), info);
        }
        if let Some(h) = json.get("transactionHash") {
            let tx = read::hash(h)?;
            r.reference = Some(format!("frames/{id}/{tx}"));
            r.line("Transaction ID", tx);
        }
        r.note("Frames are numbered from 1 in file order. A partial result does not confirm the whole request.");
        return Ok(r);
    }
    let mut r = Review::new("ethereum", "EIP-8182 plan", name);
    let gas = ["expiryVerifyGas", "recentRootVerifyGas", "poolVerifyExecGas"]
        .into_iter()
        .try_fold(0u64, |sum, k| sum.checked_add(uint(&json[k])?).ok_or("The execution gas total is too large."))?;
    let state = uint(&json["poolVerifyStateGas"])?;
    let keys = json["nullifiers"].as_array().ok_or("This plan is missing its public nullifiers.")?;
    let distinct = keys
        .iter()
        .map(|k| {
            parse_bytes32_strict(k.as_str().unwrap_or_default(), true).map_err(|_| "A public nullifier isn’t 32 bytes.")
        })
        .collect::<Read<HashSet<_>>>()?;
    let published = time(&json["publishedTimestamp"])?;
    let expiry = time(&json["frameExpiry"])?;
    let until = time(&json["validUntil"])?;
    let age = uint(&json["maxRootAgeSecs"])?;
    let within = expiry > published
        && expiry <= until
        && (published as u64).checked_add(age).is_some_and(|max| expiry as u64 <= max);
    let gas_covered = uint(&json["publicGasFeeWei"])? >= uint(&json["maxTxFeeWei"])?;
    r.outcome = Outcome::Snapshot;
    r.observed = Some(published);
    r.valid_until = Some(expiry);
    r.line("Unique public nullifiers", number(distinct.len()));
    r.line("Execution gas", format!("{} of 100,000", grouped(&gas.to_string())));
    r.line("State gas", format!("{} of 500,000", grouped(&state.to_string())));
    for (issue, description) in [
        (keys.len() != 3 || distinct.len() != 3, "Three distinct public nullifiers are expected."),
        (gas > 100_000, "Execution gas exceeds the reference limit."),
        (state > 500_000, "State gas exceeds the reference limit."),
        (!within, "The frame expiry falls outside the declared window."),
        (!gas_covered, "The declared public fee is less than the maximum transaction fee."),
    ] {
        if issue {
            r.outcome = Outcome::Attention;
            r.note(description);
        }
    }
    r.note("Only public counts, gas and timing were reviewed. No proof, signature or authorization was checked.");
    Ok(r)
}

fn aztec(json: &Value) -> Read<Vec<Review>> {
    let data = json.get("result").unwrap_or(json);
    let networks = [data.get("network"), json.get("network")];
    if networks.iter().all(|s| s.is_none()) || networks.into_iter().flatten().any(|v| v != "testnet") {
        return Err("Choose an Aztec testnet report with an explicit network.");
    }
    let mut items = vec![];
    for (key, status) in [
        ("confirmed", Outcome::ReportedSuccess),
        ("submitted", Outcome::Pending),
        ("pending", Outcome::Pending),
        ("outcomeUnknown", Outcome::Unknown),
        ("failed", Outcome::ReportedFailure),
    ] {
        if let Some(value) = data.get(key) {
            for raw in value.as_array().ok_or("This Aztec file needs a list of public transaction IDs.")? {
                let id = read::hash(raw)?;
                let mut r = Review::new("aztec", "Aztec transaction", "Testnet");
                r.outcome = status;
                r.reference = Some(format!("aztec/{id}"));
                r.line("Transaction ID", id);
                items.push(r);
            }
        }
    }
    Ok(items)
}
