//! Local amount worksheets and public pool_stats / Zcash sync snapshots.
//! Counts belong to the export. Even a zero can mean no source was available.
use super::{read::*, view::controls, *};
use gpui_kit::component::progress::Progress;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Protocol {
    Pools,
    Rail,
    Zcash,
}

impl Protocol {
    pub fn from_page(page: &str) -> Option<Self> {
        match page {
            "privacy-pools" => Some(Self::Pools),
            "railgun" => Some(Self::Rail),
            "zcash" => Some(Self::Zcash),
            _ => None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Pools => "privacy-pools",
            Self::Rail => "railgun",
            Self::Zcash => "zcash",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Pools => "Privacy Pools v2",
            Self::Rail => "RAILGUN",
            Self::Zcash => "Zcash",
        }
    }

    // External denominations from the wallet's frozen manifests. Share balances
    // are deliberately never converted to underlying units without a quote.
    fn choices(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Self::Pools => &[
                ("Sepolia", &["ETH", "USDC", "USDT"]),
                ("Base", &["ETH", "USDC"]),
                ("Ethereum", &["ETH", "USDC", "USDT"]),
            ],
            Self::Rail => &[("Sepolia", &["ETH", "WETH", "USDC"])],
            Self::Zcash => &[("Zcash testnet", &["ZEC"])],
        }
    }
}

#[derive(Default)]
pub(super) struct Worksheets {
    active: HashMap<Protocol, Choice>,
    collapsed: std::collections::HashSet<Protocol>,
    edits: HashMap<Choice, Fields>,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Choice(Protocol, usize, usize);
struct Fields {
    value: Entity<InputState>,
    fee: Entity<InputState>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct SavedAmount {
    network: String,
    ticker: String,
    value: String,
    fee: String,
}

impl SavedAmount {
    fn choice(&self, page: &str) -> Option<Choice> {
        let protocol = Protocol::from_page(page)?;
        let net = protocol.choices().iter().position(|(name, _)| *name == self.network)?;
        let ticker = protocol.choices()[net].1.iter().position(|asset| *asset == self.ticker)?;
        Some(Choice(protocol, net, ticker))
    }
}

impl Choice {
    fn parts(self) -> (&'static str, &'static str, usize) {
        let (name, assets) = self.0.choices()[self.1];
        let ticker = assets[self.2];
        (
            name,
            ticker,
            match ticker {
                "ZEC" => 8,
                "USDC" | "USDT" => 6,
                _ => 18,
            },
        )
    }

    fn review(self, fields: &Fields, cx: &App) -> Read<Review> {
        let (network, symbol, places) = self.parts();
        let units = decimal(&fields.value.read(cx).value(), places)?;
        if units == 0 {
            return Err("Use an amount greater than zero.");
        }
        let fee = fields.fee.read(cx).value();
        let fee = (!fee.trim().is_empty()).then(|| decimal(&fee, places)).transpose()?;
        let total = units.checked_add(fee.unwrap_or_default()).ok_or("The total is too large to represent.")?;
        if self.0 == Protocol::Zcash && total > u64::MAX as u128 {
            return Err("The total exceeds Zcash’s amount field.");
        }
        let mut r = Review::new(self.0.key(), format!("{} amount", self.0.label()), format!("{network} · {symbol}"));
        r.draft = Some(SavedAmount {
            network: network.into(),
            ticker: symbol.into(),
            value: amount(units, places).replace(',', ""),
            fee: fee.map(|f| amount(f, places).replace(',', "")).unwrap_or_default(),
        });
        r.line("Network", network);
        r.line("Amount", format!("{} {symbol}", amount(units, places)));
        r.line(if self.0 == Protocol::Zcash { "Zatoshis" } else { "Base units" }, grouped(&units.to_string()));
        if let Some(fee) = fee {
            r.line("Fee entered", format!("{} {symbol}", amount(fee, places)));
            r.line("Amount plus fee", format!("{} {symbol}", amount(total, places)));
        } else {
            r.line("Fee", "Not supplied");
        }
        r.note(match self.0{
            Protocol::Pools if self.1>0=>"Amounts use the external asset. No share conversion, wallet balance or pool eligibility has been checked.",
            Protocol::Zcash=>"Testnet arithmetic only. This draft has no recipient or payment authorization.",
            _=>"Testnet arithmetic only. No balance or fee was fetched.",
        });
        Ok(r)
    }
}

impl Workspace {
    pub(super) fn edit_amount(&self, r: &Review, cx: &Context<Self>) -> Option<Div> {
        let saved = r.draft.as_ref()?.clone();
        let choice = saved.choice(&r.page)?;
        let differs = self.funds.worksheets.edits.get(&choice).is_some_and(|fields| {
            let value = fields.value.read(cx).value();
            let fee = fields.fee.read(cx).value();
            (!value.is_empty() || !fee.is_empty()) && (value.as_ref() != saved.value || fee.as_ref() != saved.fee)
        });
        let mut line = controls(cx);
        if differs {
            line = line
                .child(caption("You already have a different amount in this window.", cx).w_full().min_w_0())
                .child(button("funds-current", "Open current").on_click(cx.listener(move |s, _, w, cx| {
                    s.open_worksheet(choice, w, cx);
                    s.go(Area::Private.at(choice.0.key()), w, cx);
                })));
        }
        let name = if differs { "Use saved instead" } else { "Edit a copy" };
        Some(line.child(button("funds-edit", name).on_click(cx.listener(move |s, _, w, cx| {
            s.open_worksheet(choice, w, cx);
            let fields = &s.funds.worksheets.edits[&choice];
            fields.value.update(cx, |field, cx| field.set_value(saved.value.clone(), w, cx));
            fields.fee.update(cx, |field, cx| field.set_value(saved.fee.clone(), w, cx));
            s.go(Area::Private.at(choice.0.key()), w, cx);
        }))))
    }

    fn open_worksheet(&mut self, choice: Choice, w: &mut Window, cx: &mut Context<Self>) {
        self.funds.message = None;
        self.funds.worksheets.collapsed.remove(&choice.0);
        self.funds.worksheets.active.insert(choice.0, choice);
        self.funds
            .worksheets
            .edits
            .entry(choice)
            .or_insert_with(|| Fields { value: input("Amount", w, cx), fee: input("Optional fee", w, cx) });
        cx.notify();
    }

    pub(super) fn pool_page(&self, protocol: Protocol, cx: &Context<Self>) -> Div {
        let zcash = protocol == Protocol::Zcash;
        let title=if zcash{"Read a testnet report"}else{"Read a public pool snapshot"};
        let note=if zcash{"Compare scan height and chain tip, or review a testnet transaction status file."}
            else if protocol==Protocol::Pools{"Open Cloak pool statistics or compare a public Sepolia verifier code response."}
            else{"Inspect the balance and event counts in a Cloak pool statistics file."};
        let mut body=stack().child(self.funds_import("funds-snapshot",title,note,FileKind::Pool(protocol),cx));
        let sheets = &self.funds.worksheets;
        let last = sheets.active.get(&protocol).copied();
        if let Some(choice) = last
            && !sheets.collapsed.contains(&protocol)
        {
            let fields = &sheets.edits[&choice];
            let (network, symbol, places) = choice.parts();
            let currencies = protocol.choices();
            let mut form =
                panel(cx).p_4().gap_3().child(controls(cx).justify_between().child(section("Amount draft")).child(
                    tool("funds-draft-close", Glyph::X, "Collapse draft").on_click(cx.listener(move |s, _, _, cx| {
                        s.funds.worksheets.collapsed.insert(protocol);
                        cx.notify();
                    })),
                ));
            if currencies.len() > 1 {
                let mut networks = controls(cx);
                for (n, (name, _)) in currencies.iter().enumerate() {
                    networks = networks.child(
                        button(("amount-network", n), *name)
                            .when(n == choice.1, |b| b.icon(Glyph::Check))
                            .selected(n == choice.1)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if n != choice.1 {
                                    s.open_worksheet(Choice(protocol, n, 0), w, cx);
                                }
                            })),
                    );
                }
                form = form.child(networks);
            } else {
                form = form.child(caption(network, cx));
            }
            let tickers = currencies[choice.1].1;
            if tickers.len() > 1 {
                let mut assets = controls(cx);
                for (i, ticker) in tickers.iter().enumerate() {
                    assets = assets.child(
                        button(("amount-asset", i), *ticker)
                            .when(i == choice.2, |b| b.icon(Glyph::Check))
                            .selected(i == choice.2)
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.open_worksheet(Choice(protocol, choice.1, i), w, cx)),
                            ),
                    );
                }
                form = form.child(assets);
            }
            let inputs=[
                ("amount-value",format!("Amount · {symbol}").into(),&fields.value),
                ("amount-fee",format!("Fee, if known · {symbol}").into(),&fields.fee),
            ];
            let result=choice.review(fields,cx);
            let explanation=if let Err(problem)=&result&&!fields.value.read(cx).value().trim().is_empty(){
                caption(*problem,cx).text_color(cx.theme().danger)
            }else{caption(format!("{symbol} accepts up to {places} decimal places. Leave the fee blank if you don’t know it."),cx)};
            let buttons=self.draft_actions(("amount-review","Review draft","amount-reset"),&inputs,result.is_ok(),
                move|s,cx|choice.review(&s.funds.worksheets.edits[&choice],cx),cx);
            body=body.child(form.child(self.fund_inputs(&inputs,cx)).child(explanation).child(buttons));
        } else {
            body = body.child(panel(cx).child(row(
                "Amount draft",
                "Check units and add a fee you already know. Nothing is signed or sent.",
                button("funds-draft", if last.is_some() { "Resume" } else { "Open draft" }).on_click(
                    cx.listener(move |s, _, w, cx| s.open_worksheet(last.unwrap_or(Choice(protocol, 0, 0)), w, cx)),
                ),
                self.narrow,
                cx,
            )));
        }
        body
    }
}

pub(super) fn reports(protocol: Protocol, json: &Value) -> Read<Vec<Review>> {
    if protocol == Protocol::Zcash {
        return zcash(json);
    }
    if protocol == Protocol::Pools && json.get("result").is_some() {
        return Ok(vec![status::public_code(json, true)?]);
    }
    if json["protocol"] != if protocol == Protocol::Pools { "privacy_pools_v2" } else { "railgun" } {
        return Err("Choose a pool statistics file for this protocol. Check the protocol name in the export.");
    }
    let id = chain(&json["chainId"])?;
    let supported = match protocol {
        Protocol::Pools => matches!(id, 1 | 8453 | 11155111),
        _ => matches!(id, 1 | 42161 | 137 | 11155111),
    };
    if !supported {
        return Err("This network isn’t listed for this pool.");
    }
    let date = time(&json["asOfUnix"])?;
    let block = json["asOfBlock"].as_u64();
    let age = json["staleAfterSeconds"].as_i64().filter(|n| *n > 0);
    let tokens = json["tokens"].as_array().ok_or("This pool file has no token breakdown.")?;
    let mut results = vec![];
    for token in tokens {
        let ticker = symbol(&token["tokenSymbol"])?;
        let mut r = Review::new(
            protocol.key(),
            format!("{} activity", protocol.label()),
            format!("{} · {ticker}", network(id)),
        );
        r.observed = Some(date);
        r.valid_until = age.and_then(|n| date.checked_add(n)).filter(|n| DateTime::from_timestamp(*n, 0).is_some());
        r.outcome = Outcome::Snapshot;
        r.line("Network", network(id));
        r.line("Reported pool balance", format!("{} {ticker}", quantity(&token["poolBalanceDecimal"])?));
        if let Some(n) = block.filter(|n| *n > 0) {
            r.line("Block", grouped(&n.to_string()));
        } else {
            r.note("No source block was reported. Counts may only reflect local records.");
        }
        if let Some(n) = json["aspApprovedLeafCount"].as_u64() {
            r.line("Approved entries", grouped(&n.to_string()));
        }
        for (period, ins, outs) in [
            ("24 hours", "deposits24h", "exits24h"),
            ("30 days", "deposits30d", "exits30d"),
            ("Full sample", "totalDeposits", "totalExits"),
        ] {
            if token[ins].is_null() && token[outs].is_null() {
                continue;
            }
            let deposits = uint(&token[ins])?;
            let exits = uint(&token[outs])?;
            r.counts.push((period.into(), deposits, exits));
        }
        if r.counts.is_empty() {
            r.note("No deposit or exit counts are listed.");
        } else if r.counts.iter().all(|(_, a, b)| (*a, *b) == (0, 0)) {
            r.note("Zero entries can also mean the data source was unavailable.");
        }
        if r.counts.windows(2).any(|pair| pair[0].1 > pair[1].1 || pair[0].2 > pair[1].2) {
            r.outcome = Outcome::Attention;
            r.note("A shorter period reports more activity than a longer period. Check the original export.");
        }
        if date > Utc::now().timestamp() {
            r.outcome = Outcome::Attention;
            r.note("The snapshot is dated in the future. Check the source time.");
        }
        r.note("Counts describe events in the file. They do not identify people or show your balance.");
        results.push(r);
    }
    Ok(results)
}

fn zcash(json: &Value) -> Read<Vec<Review>> {
    let data = json.get("result").unwrap_or(json);
    let network = data.get("network").or_else(|| json.get("network")).and_then(Value::as_str);
    if [data.get("network"), json.get("network")]
        .into_iter()
        .flatten()
        .any(|v| v.as_str().is_none_or(|s| !s.eq_ignore_ascii_case("testnet")))
    {
        return Err("This build only reviews Zcash testnet records.");
    }
    if data.get("syncedHeight").is_some() {
        let mut r =
            Review::new("zcash", "Zcash scan", if network.is_some() { "Testnet" } else { "Network not listed" });
        let height = uint(&data["syncedHeight"])?;
        let tip = uint(&data["chainTipHeight"])?;
        r.outcome = Outcome::Snapshot;
        r.observed =
            data["updatedAt"].as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp());
        let status = match data["status"].as_str() {
            Some("syncing" | "scanning") => "Scanning",
            Some("paused") => "Paused",
            Some("synced" | "complete" | "ready") => "Complete",
            Some("idle") => "Idle",
            _ => "Unknown",
        };
        r.line("Reported state", status);
        if network.is_none() {
            r.note("This report doesn’t identify its network. Do not assume it is from the testnet.");
        }
        r.line("Scanned to block", grouped(&height.to_string()));
        r.line("Network tip", grouped(&tip.to_string()));
        if !data["networkDisagreement"].is_null() && data["networkDisagreement"] != "" || tip == 0 || height > tip {
            r.outcome = Outcome::Attention;
            r.note("The report is missing a usable network tip or the heights disagree. Check the original source.");
        } else {
            r.line("Remaining blocks", grouped(&(tip - height).to_string()));
            if height != tip && status == "Complete" {
                r.outcome = Outcome::Attention;
                r.note("The report says complete while the scan is behind the network tip.");
            }
        }
        r.note("This is a saved reading. No sync is running here.");
        return Ok(vec![r]);
    }
    if network.is_none() {
        return Err("Choose a Zcash scan or a transaction status export labeled testnet.");
    }
    let mut rows = vec![];
    for (field, state) in [
        ("confirmed", Outcome::ReportedSuccess),
        ("pending", Outcome::Pending),
        ("submitted", Outcome::Pending),
        ("expired", Outcome::Expired),
        ("outcomeUnknown", Outcome::Unknown),
    ] {
        if let Some(list) = data.get(field) {
            let values = list.as_array().ok_or("The status file is missing transaction IDs.")?;
            for item in values {
                let id = item
                    .as_str()
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or("A Zcash transaction ID is incomplete.")?
                    .to_ascii_lowercase();
                let mut r = Review::new("zcash", "Zcash transaction", "Testnet");
                r.outcome = state;
                r.reference = Some(format!("zcash/{id}"));
                r.line("Transaction ID", id);
                rows.push(r);
            }
        }
    }
    Ok(rows)
}

impl Workspace {
    pub(super) fn event_counts(&self, e: &Entry, preview: bool, cx: &Context<Self>) -> Div {
        let counts = &e.review.counts;
        let mut pane = panel(cx).p_4().gap_3().child(section("Reported pool events"));
        let scale = counts.iter().map(|&(_, a, b)| a.max(b)).max().unwrap_or(1).max(1) as f64;
        for (i, (label, incoming, outgoing)) in counts.iter().enumerate() {
            let mut pair = if self.narrow { v_flex() } else { h_flex() };
            for (name, value) in [("Deposits", *incoming), ("Exits", *outgoing)] {
                pair = pair.child(
                    v_flex()
                        .gap_1()
                        .min_w_0()
                        .when_else(self.narrow, |v| v.w_full(), |v| v.flex_1())
                        .child(caption(format!("{name} · {}", grouped(&value.to_string())), cx))
                        .child(
                            Progress::new(format!("events-{i}-{name}")).value((100.0 * value as f64 / scale) as f32),
                        ),
                );
            }
            pane = pane.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(div().text_sm().child(label.clone()))
                    .child(pair.gap_3().w_full()),
            );
        }
        pane = pane.child(caption("Each bar is relative to the largest count in this snapshot.", cx));
        let prior = self
            .desk
            .read(cx)
            .funds
            .rows
            .iter()
            .filter(|x| {
                x.review.observed < e.review.observed
                    && !x.review.counts.is_empty()
                    && x.review.page == e.review.page
                    && x.review.context == e.review.context
            })
            .max_by_key(|x| x.review.observed);
        if let Some(previous) = prior {
            pane = pane.child(divider(cx)).child(
                controls(cx)
                    .child(
                        caption(format!("Change since {}", previous.date()), cx)
                            .when(self.narrow, |v| v.w_full().min_w_0()),
                    )
                    .when(!preview, |v| {
                        v.child(self.link(
                            "funds-prior",
                            "Previous",
                            Area::Private.at("activity").detail(&previous.id),
                            cx,
                        ))
                    }),
            );
            for (label, d, x) in counts {
                if let Some((_, a, b)) = previous.review.counts.iter().find(|(name, ..)| name == label) {
                    let delta = |n: u64, p: u64| {
                        if n == p {
                            "0".into()
                        } else {
                            format!("{}{}", if n > p { "+" } else { "−" }, grouped(&n.abs_diff(p).to_string()))
                        }
                    };
                    pane = pane
                        .child(caption(format!("{label} · Deposits {} · Exits {}", delta(*d, *a), delta(*x, *b)), cx));
                }
            }
        }
        pane
    }
}
