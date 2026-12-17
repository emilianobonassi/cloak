//! Public contract reads have no account, address input, or user-configurable endpoint.
//! Build the same requests for every user. Anchor them to a single block and keep
//! the read separate from the review file, which is written only by Save.
use super::*;
use cloak_core::{
    SecurityProfile, TorSocksResolver, seal, starfish_live as star,
    zama::{policy::*, registry::*},
};
use serde_json::json;
use std::{collections::BTreeMap, time::Duration};

const ETH: &str = "https://ethereum-rpc.publicnode.com";
const TOR: &str = "This check needs a running Tor connection. Local file review is still available.";
const FAILED: &str = "PublicNode didn’t respond over Tor. Try again later or open a local file.";
const INVALID: &str = "The public response is incomplete or inconsistent. Check the source and try again.";
pub(super) const INTERRUPTED: &str = "The connection changed. The public check stopped and no result was saved.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Pools,
    Tacit,
    Seal,
    Zama,
}

pub(super) struct InFlight {
    check: Check,
    profile: SecurityProfile,
    proxy: String,
    cancel: tokio::task::AbortHandle,
}
impl InFlight {
    pub fn current(&self, desk: &Desk) -> bool {
        desk.prefs.effective() == self.profile && self.check.proxy(desk).is_ok_and(|p| p == self.proxy)
    }
}
impl Drop for InFlight {
    fn drop(&mut self) {
        self.cancel.abort();
    }
}

impl Workspace {
    pub(super) fn public_status(&self, cx: &Context<Self>) -> Option<Div> {
        let (check, title, details) = match self.route.key.as_str() {
            "privacy-pools" => {
                (Check::Pools, "Sepolia pool registry", "Read the approval root and check both verifier contracts")
            }
            "tacit" => (Check::Tacit, "STARFISH on Ethereum", "Read pool limits, queue and verifier status"),
            "seal" => (Check::Seal, "Sepolia contracts", "Check the deployment block and all bundled contract hashes"),
            "zama" => (Check::Zama, "Sepolia USDC registry", "Check the public wrapper listing and revocation status"),
            _ => return None,
        };
        let (note, action) = match check.proxy(self.desk.read(cx)) {
            Ok(_) => (
                format!("{details} through PublicNode over Tor. No account is queried."),
                button("funds-public-check", "Check via Tor")
                    .on_click(cx.listener(move |s, _, _, cx| s.check_public(check, cx))),
            ),
            Err(reason) => {
                (reason.to_owned(), self.link("funds-connections", "Connections", Area::Settings.at("general"), cx))
            }
        };
        Some(panel(cx).child(row(title, note, action, self.narrow, cx)))
    }

    fn check_public(&mut self, check: Check, cx: &mut Context<Self>) {
        let desk = self.desk.read(cx);
        let profile = desk.prefs.effective();
        let Ok(proxy) = check.proxy(desk) else {
            return self.review_funds(Err(INTERRUPTED), cx);
        };
        let job = crate::inference::runtime().spawn(check.fetch(proxy.clone()));
        let live = InFlight { check, profile, proxy, cancel: job.abort_handle() };
        self.funds.message = None;
        self.funds.sheet = Sheet::Busy {
            label: "Checking public contracts over Tor…",
            live: Some(live),
            back: None,
            _read: cx.spawn(async move |weak, cx| {
                let result = job.await.unwrap_or(Err(FAILED));
                let _ = weak.update(cx, |s, cx| {
                    let Sheet::Busy { live: Some(current), .. } = &s.funds.sheet else {
                        return;
                    };
                    let valid = current.current(s.desk.read(cx));
                    s.funds.sheet = Sheet::Closed;
                    s.review_funds(if valid { result } else { Err(INTERRUPTED) }, cx);
                });
            }),
        };
        self.funds_top(cx);
    }
}

impl Check {
    fn url(self) -> &'static str {
        if self == Self::Tacit { ETH } else { seal::SEPOLIA_DEFAULT_RPC_URL }
    }

    fn proxy(self, desk: &Desk) -> Read<String> {
        let profile = desk.prefs.effective();
        let offline = desk.prefs.offline;
        if offline {
            return Err("Strict offline is on. You can still review a public file.");
        }
        if profile == SecurityProfile::LocalOnly {
            return Err("Local only is on. You can still review a public file.");
        }
        if self == Self::Zama && profile != SecurityProfile::PrivateCloud {
            return Err("Tor only pauses Zama network checks. You can still review a registry file.");
        }
        let proxy = desk.cloud.tor.proxy().ok_or(TOR)?;
        let via = Some(proxy.as_str());
        match self {
            Self::Tacit => {
                star::enforce_tor_policy(profile, offline, via).map_err(|_| TOR)?;
                star::validate_rpc_url(self.url()).map_err(|_| FAILED)?;
            }
            Self::Zama => {
                let decision = evaluate_zama_egress(profile, offline, true, via, ZamaNetwork::Sepolia, false);
                if !decision.allowed || !decision.use_tor {
                    return Err(TOR);
                }
                validate_zama_endpoint_url(self.url(), ZamaEndpointRole::ChainRpc, false).map_err(|_| FAILED)?;
            }
            Self::Seal | Self::Pools => {
                seal::enforce_network_policy(profile, offline, via, self.url()).map_err(|_| TOR)?;
            }
        }
        Ok(proxy)
    }

    async fn fetch(self, proxy: String) -> Read<Review> {
        let tor = TorSocksResolver::new(Some(proxy));
        let client = tor.build_http_client(true, Duration::from_secs(20), None, TOR, |_| TOR, |_| FAILED)?;
        let mut first = vec![rpc("eth_chainId", json!([])), block("latest")];
        let chain = if self == Self::Tacit { 1 } else { seal::SEPOLIA_CHAIN_ID };
        if self == Self::Seal {
            first.push(block(&format!("{:#x}", seal::SEPOLIA_DEPLOYMENT_BLOCK)));
        }
        let head = batch(&client, self.url(), first).await?;
        if read::chain(&head[0])? != chain {
            return Err("The public endpoint returned a different network.");
        }
        let n = read::chain(&head[1]["number"])?;
        let hash = read::hash(&head[1]["hash"])?;
        let date = i64::try_from(read::uint(&head[1]["timestamp"])?).map_err(|_| INVALID)?;
        let tag = format!("{n:#x}");
        let pins = match self {
            Self::Seal => {
                let pins = seal::registry_snapshot(0).pins;
                if n < pins.deployment_block
                    || read::uint(&head[2]["number"])? != pins.deployment_block
                    || read::hash(&head[2]["hash"])? != pins.checkpoint_hash
                {
                    return Err("The public response does not match the bundled SEAL deployment block.");
                }
                pins.code_hashes
            }
            Self::Pools => pool_pins(),
            _ => BTreeMap::new(),
        };
        let mut calls = match self {
            Self::Tacit => {
                let Value::Array(mut calls) = star::build_starfish_live_batch() else {
                    return Err(INVALID);
                };
                for request in &mut calls {
                    request["params"][1] = json!(tag);
                }
                calls
            }
            Self::Zama => {
                let data = format!(
                    "0x{}{:0>64}",
                    hex::encode(star::abi_selector("getConfidentialTokenAddress(address)")),
                    &SEPOLIA_USDC_ADDRESS[2..]
                );
                vec![call(SEPOLIA_WRAPPER_REGISTRY_ADDRESS, &data, &tag)]
            }
            Self::Pools => {
                vec![call(POOL_REGISTRY, &format!("0x{}", hex::encode(star::abi_selector("latestASPRoot()"))), &tag)]
            }
            Self::Seal => vec![],
        };
        calls.extend(pins.keys().map(|addr| rpc("eth_getCode", json!([addr, tag]))));
        calls.push(block(&tag));
        let mut values = batch(&client, self.url(), calls).await?;
        let last = values.pop().ok_or(INVALID)?;
        if read::uint(&last["number"])? != n || read::hash(&last["hash"])? != hash {
            return Err("The network reported two versions of this block. Check again for a consistent snapshot.");
        }
        let mut report = match self {
            Self::Tacit => starfish(values)?,
            Self::Zama => zama(&values[0])?,
            Self::Pools => {
                let mut r = Review::new("privacy-pools", "Privacy Pools v2 registry", "Sepolia");
                r.outcome = Outcome::Snapshot;
                let root = bytes(&values[0])?;
                if root.len() != 32 {
                    return Err(INVALID);
                }
                if root.iter().all(|&b| b == 0) {
                    r.outcome = Outcome::Attention;
                    r.note("An empty approval root was reported.");
                }
                r.line("Approval root", format!("0x{}", hex::encode(root)));
                r.line("Registry", POOL_REGISTRY);
                code_report(&mut r, pins, &values[1..])?;
                r.note("No individual deposit or approval was checked.");
                r
            }
            Self::Seal => {
                let mut r = Review::new("seal", "SEAL deployment check", "Sepolia");
                r.outcome = Outcome::Snapshot;
                r.line(
                    "Deployment block",
                    format!("{} · Matched", read::grouped(&seal::SEPOLIA_DEPLOYMENT_BLOCK.to_string())),
                );
                r.line("Pool", seal::SEPOLIA_POOL);
                code_report(&mut r, pins, &values)?;
                r
            }
        };
        let now = Utc::now().timestamp();
        if now.abs_diff(date) > 300 {
            report.outcome = Outcome::Attention;
            report.note("The reported block time is more than five minutes from this device’s clock.");
        }
        report.observed = Some(now);
        report.reference = Some(format!("public/{chain}/{}", report.page));
        report.line("Read through Tor", self.url().trim_start_matches("https://"));
        report.line("Block", read::grouped(&n.to_string()));
        report.line("Block time", timestamp(date));
        report.line("Block hash", hash);
        report.note("This snapshot comes from one public provider. Saved copies don’t update automatically.");
        Ok(report)
    }
}

fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","method":method,"params":params})
}
fn block(tag: &str) -> Value {
    rpc("eth_getBlockByNumber", json!([tag, false]))
}
fn call(to: &str, data: &str, tag: &str) -> Value {
    rpc("eth_call", json!([{"to":to,"data":data},tag]))
}

async fn batch(client: &reqwest::Client, url: &str, mut calls: Vec<Value>) -> Read<Vec<Value>> {
    let mut out = Vec::with_capacity(calls.len());
    for chunk in calls.chunks_mut(8) {
        for (i, item) in chunk.iter_mut().enumerate() {
            item["id"] = json!(i + 1);
        }
        let transfer = crate::traffic::read(true);
        let mut response = client.post(url).json(&*chunk).send().await.map_err(|_| FAILED)?;
        match response.status().as_u16() {
            200 => (),
            429 | 503 => return Err("PublicNode is busy. Try again later."),
            _ => return Err(FAILED),
        }
        let mut body = Vec::new();
        while let Some(bytes) = response.chunk().await.map_err(|_| FAILED)? {
            transfer.received(bytes.len());
            if body.len() + bytes.len() > star::MAX_RPC_RESPONSE_BYTES {
                return Err("The public response exceeded 1 MB.");
            }
            body.extend_from_slice(&bytes);
        }
        let response = serde_json::from_slice(&body).map_err(|_| INVALID)?;
        out.extend(ordered(response, chunk.len())?);
    }
    Ok(out)
}

fn ordered(json: Value, count: usize) -> Read<Vec<Value>> {
    let Value::Array(mut rows) = json else {
        return Err(INVALID);
    };
    if rows.len() != count {
        return Err(INVALID);
    }
    rows.sort_by_key(|v| v["id"].as_u64());
    rows.into_iter()
        .enumerate()
        .map(|(i, mut v)| {
            if v["jsonrpc"] != "2.0" || v["id"] != i + 1 || v.get("error").is_some() || v["result"].is_null() {
                return Err(INVALID);
            }
            Ok(v["result"].take())
        })
        .collect()
}

// Source: wallet/engine/src/privacy_pools.rs, frozen Sepolia manifest and verifier hashes.
const POOL_REGISTRY: &str = "0x35D29EFDCf067599ab4A53cf40229477f0b1cA9c";
fn pool_pins() -> BTreeMap<String, String> {
    [
        (
            "0x6b780f56aa1007AbD19980Cef5b8a68a74F34d06",
            "0xe658d2e96dcf785acf351f888dab179628e9afb6c33a949de580753e30e8ed77",
        ),
        (
            "0x03b81C5620A5A736cC7084337BD0eBE272ff6f0a",
            "0xabf1d6b0b71704ded1ae8e2fd9784c744e7a0f561a70a76a99e075b84afd4a4a",
        ),
    ]
    .into_iter()
    .map(|(a, h)| (a.into(), h.into()))
    .collect()
}

fn bytes(result: &Value) -> Read<Vec<u8>> {
    let hex = result.as_str().and_then(|s| s.strip_prefix("0x")).ok_or(INVALID)?;
    hex::decode(hex).map_err(|_| INVALID)
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Difference {
    pub address: String,
    pub expected: String,
    pub returned: String,
}

fn code_report(r: &mut Review, pins: BTreeMap<String, String>, values: &[Value]) -> Read<()> {
    if values.len() != pins.len() || pins.is_empty() {
        return Err(INVALID);
    }
    let mut matched = 0;
    for ((addr, expected), value) in pins.into_iter().zip(values) {
        let code = bytes(value)?;
        let actual = format!("0x{}", hex::encode(star::keccak256(&code)));
        if values.len() == 1 {
            r.line("Contract", addr.clone());
            r.line("Bundled code hash", expected.clone());
        }
        if actual.eq_ignore_ascii_case(&expected) {
            matched += 1;
        } else {
            r.outcome = Outcome::Attention;
            let returned = if code.is_empty() { "No code".to_owned() } else { actual };
            if values.len() > 1 {
                r.changed_code.push(Difference { address: addr, expected, returned });
            } else {
                r.line("Returned code hash", returned);
            }
        }
    }
    r.line("Matching code hashes", format!("{matched} of {}", values.len()));
    if matched != values.len() {
        let n = values.len() - matched;
        if n == 1 {
            r.note("One contract hash differs from the bundled Sepolia reference.");
        } else {
            r.note(format!("{} of {} contract hashes differ from the bundled Sepolia reference.", n, values.len()));
        }
    }
    Ok(())
}

pub(super) fn public_code(json: &Value, pools: bool) -> Read<Review> {
    if read::chain(&json["chainId"])? != seal::SEPOLIA_CHAIN_ID || json.get("error").is_some() {
        return Err("Choose a Sepolia code response with chainId, address and hex result.");
    }
    let pins = if pools { pool_pins() } else { seal::registry_snapshot(0).pins.code_hashes };
    let addr = json["address"].as_str().unwrap_or_default();
    let reference = pins
        .into_iter()
        .find(|(a, _)| a.eq_ignore_ascii_case(addr))
        .ok_or("The public address does not match a bundled Sepolia contract for this network.")?;
    let mut r = Review::new(if pools { "privacy-pools" } else { "seal" }, "Contract code comparison", "Sepolia");
    r.outcome = Outcome::Snapshot;
    code_report(&mut r, BTreeMap::from([reference]), std::slice::from_ref(&json["result"]))?;
    r.note("Cloak calculated the Keccak-256 hash of the code in the file. The source and network were not checked.");
    Ok(r)
}

fn zama(value: &Value) -> Read<Review> {
    let raw = bytes(value)?;
    if raw.len() != 64 || raw[..31].iter().chain(&raw[32..44]).any(|&b| b != 0) || raw[31] > 1 {
        return Err(INVALID);
    }
    let address = format!("0x{}", hex::encode(&raw[44..]));
    let (state, wrapper) =
        verify_wrapper_registry_lookup(SEPOLIA_USDC_ADDRESS, raw[31] == 1, Some(&address)).map_err(|_| INVALID)?;
    if raw[31] == 1 && wrapper.is_none() {
        return Err(INVALID);
    }
    let mut r = Review::new("zama", "USDC wrapper registry", "Sepolia");
    labs::wrapper_status(&mut r, state, wrapper)?;
    r.note("This checks the registry response only. No holder, grant or token balance was queried.");
    Ok(r)
}

pub(super) fn public_archive(json: &Value) -> Read<Review> {
    let mut r = starfish(ordered(json.clone(), 22)?)?;
    r.note("Decoded 22 responses in the order of Cloak’s STARFISH request. Their source and network are unverified.");
    Ok(r)
}

fn starfish(values: Vec<Value>) -> Read<Review> {
    let words = values
        .into_iter()
        .map(|v| match v {
            Value::String(s) => Ok(s),
            _ => Err(INVALID),
        })
        .collect::<Read<Vec<_>>>()?;
    let result = star::decode_starfish_live_batch(&words, "", 0).map_err(|_| INVALID)?;
    for (index, max) in [(5, 3), (6, 2), (9, 1), (10, 1), (11, 1)] {
        if read::uint(&Value::String(words[index].clone()))? > max {
            return Err(INVALID);
        }
    }
    let mut r = Review::new("tacit", "STARFISH pool status", "Ethereum");
    r.outcome = Outcome::Snapshot;
    for (flag, note) in [
        (result.stuck, "The protocol reports a stalled block."),
        (result.frozen, "The protocol reports a frozen state."),
        (result.backlogged, "The queue is backlogged."),
        (result.retired, "The protocol lists a successor."),
        (result.queue_done > result.queued, "The completed count exceeds the reported queue."),
        (!result.ziren_active || !result.sp1_active, "At least one verifier is disabled."),
        (result.dropping_verifier.is_some(), "The protocol reports an upcoming verifier change."),
    ] {
        if flag {
            r.outcome = Outcome::Attention;
            r.note(note);
        }
    }
    r.line("Protocol height", read::grouped(&result.height.to_string()));
    r.line("Last landing", timestamp(result.last_landed_unix as i64));
    if let Some(i) = result.dropping_verifier {
        r.line("Verifier scheduled for removal", if i == 0 { "Ziren" } else { "SP1" });
        r.line("Scheduled time", timestamp(result.drop_at_unix as i64));
    }
    r.line(
        "Queue completed",
        format!("{} of {}", read::grouped(&result.queue_done.to_string()), read::grouped(&result.queued.to_string())),
    );
    for pool in result.pools {
        let amount = |n: u64| read::amount(u128::from(n), 8);
        if pool.cap_units.is_some_and(|n| pool.pool_units > n) {
            r.outcome = Outcome::Attention;
            r.note(format!("The reported {} pool amount is above its stated limit.", pool.symbol));
        }
        let cap = pool.cap_units.map_or("No cap".into(), |n| format!("Limit {}", amount(n)));
        r.line(pool.symbol, format!("{} · {cap}", amount(pool.pool_units)));
    }
    for (name, active) in [("Ziren", result.ziren_active), ("SP1", result.sp1_active)] {
        r.line(name, if active { "Enabled" } else { "Disabled" });
    }
    if let Some(successor) = result.successor {
        r.line("Successor", successor);
    }
    r.line("Seat epoch", read::grouped(&result.seats_epoch.to_string()));
    r.line("Staked seats", read::grouped(&result.staked_seats.to_string()));
    r.note("This shows reported status and public limits. No proof was verified.");
    Ok(r)
}
