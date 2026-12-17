//! Read public allowance reports and unsigned fields. There is intentionally
//! no wallet object, request encoder, signer, simulator or network here.
use super::{
    read::{chain, grouped, network, symbol, uint},
    *,
};
use cloak_core::{
    imd::eip712::{
        format_atomic_units, parse_u256_be, u256_checked_add, u256_is_unlimited_approval, u256_is_zero, u256_to_decimal,
    },
    starfish_live::{abi_selector, eip55_checksum, parse_address_strict},
    taskmarket::TASKMARKET_BASE_USDC,
    zama::registry::{MAINNET_USDC_ADDRESS, SEPOLIA_USDC_ADDRESS},
};
use std::collections::HashSet;

type Word = [u8; 32];
const INVALID: &str = "Use a whole number from zero through the unsigned 256-bit maximum.";
const NO_SIGN: &str = "No signature, simulation, approval or network request was made.";

fn raw_word(text: &str) -> Read<Word> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x") {
        if hex.is_empty() || hex.len() > 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(INVALID);
        }
        let mut bytes = [0u8; 32];
        hex::decode_to_slice(format!("{hex:0>64}"), &mut bytes).map_err(|_| INVALID)?;
        return Ok(bytes);
    }
    if text.is_empty() || text.len() > 78 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(INVALID);
    }
    parse_u256_be(text).map_err(|_| INVALID)
}

pub(super) fn word(v: &Value) -> Read<Word> {
    if let Some(n) = v.as_u64() {
        return raw_word(&n.to_string());
    }
    raw_word(v.as_str().ok_or(INVALID)?)
}

fn display(value: &Word, decimals: u8, ticker: &str) -> Read<String> {
    let digits = u256_to_decimal(value);
    if decimals > 36 && !u256_is_zero(value) {
        return Ok(format!("{} × 10^−{decimals} {ticker}", grouped(&digits)));
    }
    format_atomic_units(&digits, decimals, ticker).map_err(|_| INVALID)
}

pub(super) fn times(mut value: Word, multiplier: u64) -> Option<Word> {
    let mut carry = 0u128;
    for byte in value.iter_mut().rev() {
        let n = u128::from(*byte) * u128::from(multiplier) + carry;
        *byte = n as u8;
        carry = n >> 8;
    }
    (carry == 0).then_some(value)
}

fn address(v: &Value, allow_zero: bool) -> Read<String> {
    parse_address_strict(v.as_str().unwrap_or_default(), allow_zero)
        .map(|a| eip55_checksum(&a))
        .map_err(|_| "A public address is missing, invalid or has a checksum mismatch.")
}

fn known_usdc(chain: u64, token: &str) -> bool {
    let contract = match chain {
        1 => MAINNET_USDC_ADDRESS,
        8453 => TASKMARKET_BASE_USDC,
        11155111 => SEPOLIA_USDC_ADDRESS,
        _ => return false,
    };
    contract.eq_ignore_ascii_case(token)
}

fn flag(record: &mut Review, detail: &str) {
    record.outcome = Outcome::Attention;
    record.note(detail);
}

fn allowance_status(value: &Word) -> &'static str {
    if u256_is_zero(value) {
        "Zero allowance"
    } else if u256_is_unlimited_approval(value) {
        "Unlimited range"
    } else {
        "Nonzero allowance"
    }
}

fn describe_allowance(r: &mut Review, value: &Word, places: u8, ticker: &str) -> Read<()> {
    let unlimited = u256_is_unlimited_approval(value);
    r.line("Token amount", display(value, places, ticker)?);
    r.line("Raw amount", u256_to_decimal(value));
    r.line("Decimal places", places);
    r.line("Range", allowance_status(value));
    if unlimited {
        flag(r, "The number reaches Cloak’s unlimited approval threshold. The actual permission was not checked.");
    }
    Ok(())
}

pub(super) struct Calculator {
    raw: Entity<InputState>,
    places: Entity<InputState>,
}

impl Calculator {
    pub fn new(w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self { raw: input("Whole number", w, cx), places: input("0–255", w, cx) }
    }

    fn read(&self, cx: &App) -> Read<Review> {
        let amount = raw_word(&self.raw.read(cx).value())?;
        let precision = self.places.read(cx).value();
        let places = precision
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|_| precision.trim().bytes().all(|b| b.is_ascii_digit()))
            .ok_or("Enter 0 to 255 decimal places.")?;
        let mut r = Review::new("signer", "Allowance amount", "Local conversion");
        r.outcome = Outcome::Snapshot;
        describe_allowance(&mut r, &amount, places, "units")?;
        r.note("The result uses the decimal places you entered. No contract or permission was inspected.");
        Ok(r)
    }
}

impl Workspace {
    pub(super) fn signer_page(&self, cx: &Context<Self>) -> Div {
        let calculator = &self.funds.calculator;
        let fields=[
            ("grant-raw","Raw amount".into(),&calculator.raw),
            ("grant-decimals","Decimal places".into(),&calculator.places),
        ];
        let result=calculator.read(cx);
        let complete=fields.iter().all(|(_,_,f)|!f.read(cx).value().is_empty());
        let mut form=panel(cx).p_4().gap_2().child(section("Read an allowance amount"))
            .child(caption("Convert a public token amount using its decimal places. Enter digits or 0x hex.",cx))
            .child(self.fund_inputs(&fields,cx));
        if let Err(problem)=&result&&complete{form=form.child(caption(*problem,cx).text_color(cx.theme().danger));}
        form=form.child(self.draft_actions(("grant-review","Review amount","grant-clear"),
            &fields,result.is_ok(),|s,cx|s.funds.calculator.read(cx),cx));
        let data=&self.desk.read(cx).funds;
        let open=data.rows.iter().filter(|e|data.needs_review(e)).count();
        stack().child(self.funds_import("signer-open","Review a public file",
            "Open an allowance report or unsigned EIP-1559 fields. Keep signed requests, keys and wallet files out of this review.",
            FileKind::Signer,cx))
            .child(form)
            .when(open>0,|v|v.child(panel(cx).child(row("Unresolved activity",format!("{} across Private Funds.",count(open,"open question","open questions")),
                button("signer-pending","Review").on_click(cx.listener(|s,_,w,cx|s.show_activity(Filter::Open,w,cx))),self.narrow,cx))))
    }
}

pub(super) fn inspect(json: &Value) -> Read<Vec<Review>> {
    let tx = json.get("tx").unwrap_or(json);
    if [json, tx].iter().any(|v| {
        ["signature", "signedTransaction", "rawTransaction", "r", "s", "v"]
            .iter()
            .any(|key| v.get(key).is_some_and(|value| !value.is_null()))
    }) {
        return Err("Choose an unsigned public field summary. Signed records aren’t supported.");
    }
    if let Some(items) = json.get("allowances") {
        if json.get("tx").is_some() {
            return Err("Open the allowance report and unsigned fields separately.");
        }
        return report(json, items.as_array().ok_or("This allowance report needs a list of entries.")?);
    }
    let id = chain(&tx["chainId"])?;
    if let Some(outer) = json.get("chainId")
        && chain(outer)? != id
    {
        return Err("The file and unsigned fields name different networks.");
    }
    Ok(vec![unsigned(tx, id)?])
}

fn report(json: &Value, items: &[Value]) -> Read<Vec<Review>> {
    if items.len() > 10_000 {
        return Err("Choose a report with at most 10,000 allowances.");
    }
    let id = chain(&json["chainId"])?;
    let owner = address(&json["owner"], false)?;
    let mut summary = Review::new("signer", "Allowance report", network(id));
    summary.outcome = Outcome::Snapshot;
    summary.line("Reported owner", &owner);
    summary.line("Allowances", number(items.len()));
    let mut seen = HashSet::new();
    let mut active = 0;
    let mut unlimited = 0;
    let mut entries = Vec::with_capacity(items.len() + 1);
    for item in items {
        if chain(&item["chainId"])? != id {
            return Err("This allowance report combines different networks.");
        }
        let token = address(&item["token"], false)?;
        let spender = address(&item["spender"], false)?;
        if !seen.insert((token.clone(), spender.clone())) {
            return Err("This report lists the same token and spender more than once. Choose a single snapshot.");
        }
        let ticker = symbol(&item["tokenSymbol"])?;
        let places = u8::try_from(uint(&item["tokenDecimals"])?)
            .map_err(|_| "The token precision must be between 0 and 255.")?;
        let raw = word(&item["allowanceRaw"])?;
        let wide = u256_is_unlimited_approval(&raw);
        active += usize::from(!u256_is_zero(&raw));
        unlimited += usize::from(wide);
        let mut r = Review::new("signer", allowance_status(&raw), format!("{} · {ticker}", network(id)));
        r.outcome = Outcome::Snapshot;
        r.reference = Some(format!("allowance/{id}/{owner}/{token}/{spender}"));
        r.line("Reported spender", spender);
        r.line("Token contract", &token);
        r.line("Reported owner", &owner);
        describe_allowance(&mut r, &raw, places, ticker)?;
        if item["isUnlimited"].as_bool().is_some_and(|flag| flag != wide) {
            flag(&mut r, "The file’s unlimited label disagrees with the raw amount.");
        }
        if known_usdc(id, &token) && (ticker != "USDC" || places != 6) {
            flag(&mut r, "The file’s token label or precision differs from the bundled USDC reference.");
        }
        if !item["ownerBalanceRaw"].is_null() {
            let balance = word(&item["ownerBalanceRaw"])?;
            r.line("Reported balance", display(&balance, places, ticker)?);
            if times(balance, 10).is_some_and(|threshold| raw > threshold) {
                flag(
                    &mut r,
                    if u256_is_zero(&balance) {
                        "The reported balance is zero with a nonzero allowance."
                    } else {
                        "The allowance exceeds ten times the reported balance."
                    },
                );
            }
        }
        r.note("Computed from the file’s raw amount and decimal places. Live access was not checked or changed.");
        entries.push(r);
    }
    entries.sort_by_key(|r| r.outcome != Outcome::Attention);
    summary.line("Nonzero", number(active));
    summary.line("Unlimited range", number(unlimited));
    let alerts = entries.iter().filter(|r| r.outcome == Outcome::Attention).count();
    summary.line("With a review note", number(alerts));
    if alerts != 0 {
        summary.note("Entries that need attention appear first.");
    }
    summary.note("Only the rows in this file are counted. Other allowances may exist.");
    entries.insert(0, summary);
    Ok(entries)
}

fn field<'a>(tx: &'a Value, keys: &[&str]) -> Read<Option<&'a Value>> {
    let mut candidates = keys.iter().filter_map(|key| tx.get(key));
    let first = candidates.next();
    if candidates.any(|v| Some(v) != first) {
        return Err("Two fields in this file describe the same value differently.");
    }
    Ok(first)
}

fn unsigned(tx: &Value, id: u64) -> Read<Review> {
    const INCOMPLETE: &str =
        "Choose unsigned EIP-1559 fields with a target, network, nonce, gas limit and both fee caps.";
    let get = |names: &[&str]| field(tx, names)?.ok_or(INCOMPLETE);
    let target = address(get(&["to"])?, true)?;
    let gas = uint(get(&["gasLimit", "gas"])?)?;
    let max = word(get(&["maxFeePerGasWei", "maxFeePerGas"])?)?;
    let tip = word(get(&["maxPriorityFeePerGasWei", "maxPriorityFeePerGas"])?)?;
    let value = field(tx, &["valueWei", "value"])?.map(word).transpose()?.unwrap_or_default();
    let nonce = uint(get(&["nonce"])?)?;
    let data = field(tx, &["dataHex", "data", "input"])?
        .map(|raw| raw.as_str().ok_or(INCOMPLETE))
        .transpose()?
        .unwrap_or("0x");
    let mut r = Review::new("signer", "Unsigned fields", network(id));
    r.outcome = Outcome::Snapshot;
    r.line("Network ID", id);
    r.line("Target", &target);
    if let Some(sender) = tx.get("from").filter(|v| !v.is_null()) {
        r.line("Reported sender", address(sender, false)?);
    }
    if target == "0x0000000000000000000000000000000000000000" {
        flag(&mut r, "The target is the zero address.");
    }
    method(&mut r, data, known_usdc(id, &target), !u256_is_zero(&value))?;
    r.line("Native value · wei", u256_to_decimal(&value));
    r.line("Nonce", nonce);
    r.line("Gas limit", grouped(&gas.to_string()));
    r.line("Fee cap per gas · wei", u256_to_decimal(&max));
    r.line("Priority cap per gas · wei", u256_to_decimal(&tip));
    if tip > max || gas == 0 {
        flag(&mut r, "The priority cap exceeds the fee cap or the gas limit is zero.");
    }
    let fee = times(max, gas).ok_or("The gas limit multiplied by the fee cap exceeds 256 bits.")?;
    r.line("Gas limit × fee cap · wei", u256_to_decimal(&fee));
    let total = u256_checked_add(value, fee).ok_or("The native value and fee cap exceed 256 bits together.")?;
    r.line("Native value plus capped gas · wei", u256_to_decimal(&total));
    r.note("The gas calculation uses only these fields. Other charges and contract behavior are unknown.");
    r.note(NO_SIGN);
    Ok(r)
}

// Recognize only exact, fixed-length public argument layouts. Method tags are
// ambiguous across contracts. Unknown data stays opaque and is never retained.
fn method(r: &mut Review, data: &str, usdc: bool, has_value: bool) -> Read<()> {
    const MALFORMED: &str = "The public call data is incomplete. Choose the complete unsigned field export.";
    let bytes = data
        .strip_prefix("0x")
        .filter(|s| s.len().is_multiple_of(2) && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(MALFORMED)?;
    if bytes.is_empty() {
        r.line("Call data", "None provided");
        return Ok(());
    }
    let Some((head, arguments)) = bytes.split_at_checked(8) else {
        return Err(MALFORMED);
    };
    r.line("Method tag", format!("0x{head}"));
    r.line("Call data bytes", number(bytes.len() / 2));
    let known = [
        ("approve(address,uint256)", "Token approval", 2),
        ("transfer(address,uint256)", "Token transfer", 2),
        ("transferFrom(address,address,uint256)", "Delegated transfer", 3),
        ("increaseAllowance(address,uint256)", "Allowance increase", 2),
        ("decreaseAllowance(address,uint256)", "Allowance decrease", 2),
        ("setApprovalForAll(address,bool)", "Operator permission", 2),
        ("transferOwnership(address)", "Ownership transfer", 1),
        ("upgradeTo(address)", "Contract upgrade", 1),
        ("acceptOwnership()", "Ownership acceptance", 0),
        ("renounceOwnership()", "Ownership renunciation", 0),
    ];
    let Some((call, label, count)) =
        known.into_iter().find(|(signature, _, _)| head.eq_ignore_ascii_case(&hex::encode(abi_selector(signature))))
    else {
        flag(r, "The method tag isn’t recognized. The arguments were not interpreted.");
        return Ok(());
    };
    if arguments.len() != count * 64 {
        return Err(MALFORMED);
    }
    let argument = |i: usize| -> Read<Word> {
        let mut word = [0; 32];
        hex::decode_to_slice(arguments.get(i * 64..i * 64 + 64).ok_or(MALFORMED)?, &mut word).map_err(|_| MALFORMED)?;
        Ok(word)
    };
    let public = |i: usize| -> Read<[u8; 20]> {
        let word = argument(i)?;
        if word[..12] != [0; 12] {
            return Err(MALFORMED);
        }
        word[12..].try_into().map_err(|_| MALFORMED)
    };
    r.line("Method pattern", label);
    r.note("A matching method tag doesn’t establish what a contract will do.");
    if has_value {
        flag(r, "The file includes native value alongside a contract method.");
    }
    if count == 0 {
        flag(r, "This pattern can change ownership.");
        return Ok(());
    }
    let first = public(0)?;
    if first == [0; 20] {
        flag(r, "An address argument is zero.");
    }
    if count == 1 {
        r.line("New address", eip55_checksum(&first));
        flag(r, "This pattern can change ownership or contract behavior.");
        return Ok(());
    }
    if call == "setApprovalForAll(address,bool)" {
        r.line("Operator", eip55_checksum(&first));
        let state = argument(1)?;
        if state[..31] != [0; 31] || state[31] > 1 {
            return Err(MALFORMED);
        }
        if state[31] == 1 {
            r.line("Proposed access", "Enabled for all");
            flag(r, "The permission refers to the whole collection.");
        } else {
            r.line("Proposed access", "Disabled");
        }
        return Ok(());
    }
    let grant = !call.starts_with("transfer");
    if count == 3 {
        r.line("Source", eip55_checksum(&first));
        let recipient = public(1)?;
        if recipient == [0; 20] {
            flag(r, "The recipient is the zero address.");
        }
        r.line("Recipient", eip55_checksum(&recipient));
    } else {
        r.line(if grant { "Spender" } else { "Recipient" }, eip55_checksum(&first));
    }
    let amount = argument(count - 1)?;
    r.line(if usdc { "Base units" } else { "Amount or token ID" }, u256_to_decimal(&amount));
    if usdc {
        r.line("Using bundled USDC precision", display(&amount, 6, "USDC")?);
    }
    if grant && u256_is_unlimited_approval(&amount) {
        flag(r, "If this is a token allowance, the amount reaches Cloak’s unlimited threshold.");
    }
    Ok(())
}
