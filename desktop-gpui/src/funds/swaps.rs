//! Compare the public amounts in a quote or an offline worksheet. No addresses
//! for deposits, permits, private circuits or execution parameters are needed.
use super::{
    read::{amount, chain, decimal, network, symbol, time, uint},
    view::controls,
    *,
};
use cloak_core::{
    bridge::{BridgeAsset as Asset, is_valid_relay_request_id},
    starfish_live::{eip55_checksum, parse_address_strict},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// Keep the same scale for comparing outputs, even if a network's relay uses a
// different number of base units. Never convert transfer amounts through f64.
const SCALE: usize = 18;
fn units(value: u128) -> String {
    amount(value, SCALE)
}
fn plain(value: u128) -> String {
    units(value).replace(',', "")
}

pub(super) fn value(field: &Value) -> Read<u128> {
    decimal(field.as_str().ok_or("This quote needs decimal amounts as text.")?, SCALE)
}
pub(super) fn positive(field: &Value) -> Read<u128> {
    value(field).and_then(|n| if n == 0 { Err("The quoted amounts must be positive.") } else { Ok(n) })
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Token {
    network: u64,
    symbol: String,
    address: Option<String>,
}

impl Token {
    fn read(id: &Value, name: &Value, address: &Value) -> Read<Self> {
        let address = if address.is_null() {
            None
        } else {
            let raw = parse_address_strict(address.as_str().unwrap_or_default(), false)
                .map_err(|_| "A token address is incomplete or has a checksum mismatch.")?;
            Some(eip55_checksum(&raw))
        };
        Ok(Self { network: chain(id)?, symbol: symbol(name)?.into(), address })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Pair {
    Bridge(Asset, Asset),
    Swap(Token, Token),
}

impl Pair {
    fn direction(&self) -> String {
        match self {
            Self::Bridge(from, to) => format!("{} → {}", from.short_label(), to.short_label()),
            Self::Swap(from, to) => {
                format!("{} {} → {} {}", network(from.network), from.symbol, network(to.network), to.symbol)
            }
        }
    }
    fn symbols(&self) -> (&str, &str) {
        match self {
            Self::Bridge(a, b) => (a.symbol(), b.symbol()),
            Self::Swap(a, b) => (&a.symbol, &b.symbol),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Quote {
    pair: Pair,
    input: u128,
    output: u128,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minimum: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fee: Option<String>,
}

impl Quote {
    fn review(self, title: &str, outcome: Outcome) -> Review {
        let mut r = Review::new("swaps", title, self.pair.direction());
        let (sold, bought) = self.pair.symbols();
        r.outcome = outcome;
        r.line("Input", format!("{} {sold}", units(self.input)));
        r.line("Expected output", format!("{} {bought}", units(self.output)));
        if let Some(min) = self.minimum {
            r.line("Minimum output", format!("{} {bought}", units(min)));
        }
        if let Some(fee) = &self.fee {
            r.line("Reported fee", fee);
        }
        r.quote = Some(self);
        r
    }
}

type Direction = (Asset, Asset);
struct Fields {
    input: Entity<InputState>,
    output: Entity<InputState>,
}
impl Fields {
    fn new(w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self { input: input("Amount in", w, cx), output: input("Amount out", w, cx) }
    }

    fn draft(&self, (a, b): Direction, cx: &App) -> Read<Review> {
        let read = |field: &Entity<InputState>, asset: Asset| -> Read<(u128, String)> {
            let text = field.read(cx).value();
            let units = decimal(&text, SCALE)?;
            if units == 0 {
                return Err("Both amounts must be greater than zero.");
            }
            let atomic = asset
                .parse_atomic_amount(&text)
                .ok_or("USDC and USDC.e accept up to six decimal places. ETH accepts up to 18.")?;
            Ok((units, atomic))
        };
        let (input, raw_in) = read(&self.input, a)?;
        let output_text = self.output.read(cx).value();
        let output = decimal(&output_text, SCALE)?;
        if output == 0 {
            return Err("Both amounts must be greater than zero.");
        }
        let raw_out = decimal(&output_text, b.relay_decimals())
            .map_err(|_| "This quoted output exceeds the network’s decimal precision.")?;
        let mut r = Quote { pair: Pair::Bridge(a, b), input, output, minimum: None, fee: None }
            .review("Transfer worksheet", Outcome::Draft);
        r.line(format!("Input in relay units · {} places", a.relay_decimals()), raw_in);
        r.line(format!("Output in relay units · {} places", b.relay_decimals()), raw_out);
        r.note("These are your figures. No live rate, fee or transfer was requested.");
        Ok(r)
    }
}

pub(super) struct Swaps {
    direction: Direction,
    edits: HashMap<Direction, Fields>,
    pub other: usize,
}

impl Swaps {
    pub fn new(w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let direction = (Asset::ArcUsdc, Asset::BaseUsdc);
        Self { direction, edits: HashMap::from([(direction, Fields::new(w, cx))]), other: 0 }
    }

    fn select(&mut self, pair: Direction, w: &mut Window, cx: &mut Context<Workspace>) -> &Fields {
        self.direction = pair;
        cx.notify();
        self.edits.entry(pair).or_insert_with(|| Fields::new(w, cx))
    }
}

impl Workspace {
    pub(super) fn swaps_page(&self, cx: &Context<Self>) -> Div {
        let state = &self.funds.swaps;
        let pair @ (from, to) = state.direction;
        let fields = &state.edits[&pair];
        let import=self.funds_import("swaps-open","Review a public quote",
            "Open a Relay bridge quote, a Cloak swap quote or a bridge journal. The original file stays on your device.",
            FileKind::Swap,cx);
        let mut panel_body =
            panel(cx).p_4().gap_3().child(controls(cx).justify_between().child(section("Transfer worksheet")).child(
                button("swaps-reverse", "Reverse").on_click(cx.listener(move |s, _, w, cx| {
                    s.funds.swaps.select((to, from), w, cx);
                })),
            ));
        for (first, label, selected) in [(true, "From", from), (false, "To", to)] {
            let mut chips = controls(cx);
            for (i, asset) in Asset::ALL.into_iter().enumerate() {
                let next = match (first, asset) {
                    (true, a) if a == to => (to, from),
                    (false, b) if b == from => (to, from),
                    (true, a) => (a, to),
                    (false, b) => (from, b),
                };
                chips = chips.child(
                    button((if first { "swaps-from" } else { "swaps-to" }, i), asset.short_label())
                        .accessibility_label(format!("{label} {}", asset.short_label()))
                        .when(selected == asset, |b| b.icon(Glyph::Check))
                        .selected(selected == asset)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.funds.swaps.select(next, w, cx);
                        })),
                );
            }
            panel_body = panel_body.child(v_flex().gap_1().child(caption(label, cx)).child(chips));
        }
        let amounts=[
            ("swaps-input",format!("Input · {}",from.symbol()).into(),&fields.input),
            ("swaps-output",format!("Quoted output · {}",to.symbol()).into(),&fields.output),
        ];
        let result=fields.draft(pair,cx);
        let complete=amounts.iter().all(|(_,_,f)|!f.read(cx).value().is_empty());
        let note=if let Err(message)=&result&&complete {
            caption(*message,cx).text_color(cx.theme().danger)
        }else{caption("Use figures from a quote. Different routes keep separate edits. Reviews compare saved quotes with the same input and assets.",cx)};
        let actions=self.draft_actions(("swaps-review","Review draft","swaps-clear"),&amounts,result.is_ok(),
            move|s,cx|s.funds.swaps.edits[&pair].draft(pair,cx),cx);
        stack().child(import).child(panel_body.child(self.fund_inputs(&amounts,cx)).child(note).child(actions))
    }

    pub(super) fn compare_quote(&self, entry: &Entry, preview: bool, cx: &Context<Self>) -> Option<Div> {
        let quote = entry.review.quote.as_ref()?;
        let mut body = stack();
        if !preview && let Pair::Bridge(from, to) = quote.pair {
            let pair = (from, to);
            let input = plain(quote.input);
            let output = plain(quote.output);
            let conflict = self.funds.swaps.edits.get(&pair).is_some_and(|fields| {
                let a = fields.input.read(cx).value();
                let b = fields.output.read(cx).value();
                !(a.is_empty() && b.is_empty() || a == input && b == output)
            });
            let open = |replace: bool| {
                let input = input.clone();
                let output = output.clone();
                cx.listener(move |s, _, w, cx| {
                    let f = s.funds.swaps.select(pair, w, cx);
                    if replace {
                        f.input.update(cx, |f, cx| f.set_value(input.clone(), w, cx));
                        f.output.update(cx, |f, cx| f.set_value(output.clone(), w, cx));
                    }
                    s.go(Area::Private.at("swaps"), w, cx);
                })
            };
            let mut controls = controls(cx);
            if conflict {
                body = body.child(caption("This route already has edits. Which amounts should the worksheet use?", cx));
                controls = controls.child(button("swaps-keep", "Keep current").on_click(open(false)));
            }
            body = body
                .child(controls.child(
                    button("swaps-copy", if conflict { "Use saved" } else { "Open copy" }).on_click(open(true)),
                ));
        }
        let data = &self.desk.read(cx).funds;
        let matches = data
            .rows
            .iter()
            .filter_map(|other| {
                let q = other.review.quote.as_ref()?;
                (other.id != entry.id && quote.input == q.input && quote.pair == q.pair).then_some((other, q))
            })
            .collect::<Vec<_>>();
        if matches.is_empty() {
            return Some(body.child(caption("No other saved quote or worksheet has the same route and input.", cx)));
        }
        let i = self.funds.swaps.other.min(matches.len() - 1);
        let (other, q) = matches[i];
        let target = Area::Private.at("activity").detail(&other.id);
        let (_, symbol) = quote.pair.symbols();
        let saved = !preview || data.get(&entry.id).is_some();
        let mut bar = controls(cx).when(saved, |v| v.child(self.link("swaps-match", "Open other", target, cx)));
        if matches.len() > 1 {
            bar = bar
                .child(tool("swaps-back", Glyph::ChevronLeft, "Previous match").disabled(i == 0).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.funds.swaps.other = i.saturating_sub(1);
                        cx.notify();
                    },
                )))
                .child(caption(format!("{} of {}", number(i + 1), number(matches.len())), cx))
                .child(
                    tool("swaps-more", Glyph::ChevronRight, "Next match").disabled(i + 1 == matches.len()).on_click(
                        cx.listener(move |s, _, _, cx| {
                            s.funds.swaps.other = i + 1;
                            cx.notify();
                        }),
                    ),
                );
        }
        let delta = quote.output.abs_diff(q.output);
        let comparison = if delta == 0 {
            "Both outputs match.".into()
        } else {
            format!(
                "This output is {} {symbol} {}.",
                units(delta),
                if quote.output < q.output { "lower" } else { "higher" }
            )
        };
        let terms = |q: &Quote| {
            let mut detail = format!("{} {symbol}", units(q.output));
            if let Some(min) = q.minimum {
                detail.push_str(&format!(" · {} minimum", units(min)));
            }
            if let Some(fee) = &q.fee {
                detail.push_str(&format!(" · {fee} fee"));
            }
            detail
        };
        let mut panel = panel(cx)
            .p_4()
            .gap_2()
            .child(section("Same route and input"))
            .child(caption(format!("This record · {}", terms(quote)), cx))
            .child(caption(format!("{} · {} · {}", other.review.title, terms(q), other.date()), cx))
            .child(div().text_sm().font_semibold().child(comparison));
        if let Some(t) = other.review.valid_until {
            panel = panel.child(caption(format!("Other quote expiry · {}", timestamp(t)), cx));
        }
        Some(
            body.child(
                panel
                    .child(caption("Figures are historical and unverified. Terms and fees may differ.", cx))
                    .when(saved || matches.len() > 1, |v| v.child(bar)),
            ),
        )
    }
}

pub(super) fn inspect(json: Value) -> Read<Vec<Review>> {
    if json.is_array() || json.get("origin").is_some() {
        return read::bridge_records(json);
    }
    let data = json.get("quote").unwrap_or(&json);
    let mut r = match (data.get("originChainId"), data.get("sellTokenSymbol")) {
        (Some(_), None) => bridge(data)?,
        (None, Some(_)) => swap(data)?,
        _ => {
            return Err("Choose a single public Relay bridge quote, a Cloak swap quote or a bridge journal.");
        }
    };
    r.note("These are the file’s figures. No live rate, destination, authorization or signature was checked.");
    Ok(vec![r])
}

fn bridge(data: &Value) -> Read<Review> {
    let asset = |key: &str| {
        Asset::from_chain_id(chain(&data[key])?).ok_or("This network is outside the four bridge routes in this build.")
    };
    let from = asset("originChainId")?;
    let to = asset("destinationChainId")?;
    if from == to || data["amountInSymbol"] != from.symbol() || data["amountOutSymbol"] != to.symbol() {
        return Err("The network or token labels don’t match a supported bridge route.");
    }
    let id = data["requestId"]
        .as_str()
        .filter(|id| is_valid_relay_request_id(id))
        .ok_or("The Relay request ID is incomplete.")?;
    let input = positive(&data["amountInFormatted"])?;
    let output = positive(&data["amountOutFormatted"])?;
    let raw =
        from.parse_atomic_amount(&plain(input)).ok_or("This input has too many decimal places for its network.")?;
    if data["amountInAtomic"] != raw {
        return Err("The quoted input and its base units disagree.");
    }
    if decimal(&plain(output), to.relay_decimals()).is_err() {
        return Err("This output has too many decimal places for its network.");
    }
    let method = match (data["executionKind"].as_str(), from.is_gasless_origin()) {
        (Some("depositAddress"), false) => "Deposit",
        (Some("baseEip3009Permit"), true) => "Permit",
        _ => return Err("The quoted transfer method doesn’t match the source network."),
    };
    let relayer = value(&data["relayerFeeUsd"])?;
    let gas = value(&data["gasFeeUsd"])?;
    let total = relayer.checked_add(gas).ok_or("The quoted fee total is too large.")?;
    let mut r =
        Quote { pair: Pair::Bridge(from, to), input, output, minimum: None, fee: Some(format!("${}", units(total))) }
            .review("Relay quote", Outcome::Snapshot);
    r.bridge(id, from.chain_id(), to.chain_id(), raw);
    r.line("Fee breakdown", format!("${} relayer + ${} gas", units(relayer), units(gas)));
    for (key, label) in [("amountInUsd", "Input in USD"), ("amountOutUsd", "Output in USD")] {
        if let Some(n) = data.get(key) {
            r.line(label, format!("${}", units(value(n)?)));
        }
    }
    r.line("Method in file", method);
    r.line("Time estimate", format!("{} seconds", read::grouped(&uint(&data["timeEstimateSeconds"])?.to_string())));
    Ok(r)
}

fn swap(data: &Value) -> Read<Review> {
    let sell = Token::read(&data["sourceChainId"], &data["sellTokenSymbol"], &data["sellTokenAddress"])?;
    let buy = Token::read(&data["destinationChainId"], &data["buyTokenSymbol"], &data["buyTokenAddress"])?;
    if sell == buy {
        return Err("This quote lists the same network and token on both sides.");
    }
    let label = match data["rail"].as_str() {
        Some("cow") if sell.network == buy.network => "CoW quote",
        Some("across") if sell.network != buy.network => "Across quote",
        _ => return Err("Choose a same-network CoW quote or a cross-network Across quote."),
    };
    let input = positive(&data["sellAmountDecimal"])?;
    let output = positive(&data["expectedBuyAmountDecimal"])?;
    let minimum = positive(&data["minBuyAmountDecimal"])?;
    let fee = value(&data["feeDecimal"])?;
    let slip = uint(&data["slippageBps"])?;
    let impact = uint(&data["priceImpactBps"])?;
    if slip > 10_000 || minimum > output {
        return Err("The minimum output or the reported slippage is inconsistent.");
    }
    let mut r = Quote {
        pair: Pair::Swap(sell.clone(), buy.clone()),
        input,
        output,
        minimum: Some(minimum),
        fee: Some(format!("{} {}", units(fee), sell.symbol)),
    }
    .review(label, Outcome::Snapshot);
    r.line("Slippage", format!("{}%", amount(slip.into(), 2)));
    r.line("Price impact", format!("{}%", amount(impact.into(), 2)));
    for (label, token) in [("Input token", sell), ("Output token", buy)] {
        if let Some(address) = token.address {
            r.line(label, address);
        }
    }
    let keep = 10_000 - u128::from(slip);
    let floor = (output / 10_000) * keep + (output % 10_000) * keep / 10_000;
    if minimum < floor {
        r.outcome = Outcome::Attention;
        r.note("The reported minimum falls below the output implied by the stated slippage.");
    }
    if fee >= input {
        r.outcome = Outcome::Attention;
        r.note("The reported fee is at least as large as the input.");
    }
    reference_rate(&mut r, data)?;
    Ok(r)
}

pub(super) fn reference_rate(r: &mut Review, data: &Value) -> Read<()> {
    let expiry = time(&data["expiresAtUnix"])?;
    r.valid_until = Some(expiry);
    let Some(rate) = data.get("chainlinkOracle") else {
        r.note("This file has no price reference.");
        return Ok(());
    };
    let at = time(&rate["updatedAtUnix"])?;
    let seconds = uint(&rate["heartbeatSeconds"])?;
    let limit = at
        .checked_add_unsigned(seconds)
        .filter(|n| DateTime::from_timestamp(*n, 0).is_some())
        .ok_or("The price reference’s refresh time is unreadable.")?;
    r.line("Reference rate", units(positive(&rate["referenceRateDecimal"])?));
    r.line("Reference updated", timestamp(at));
    r.line("Reference refresh due", timestamp(limit));
    if at >= expiry || limit < expiry || seconds == 0 {
        r.outcome = Outcome::Attention;
        r.note("The stated price reference doesn’t cover the quote’s expiry.");
    }
    Ok(())
}
