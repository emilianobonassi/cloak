use super::*;
use cloak_core::{
    bridge::{self, BridgeAsset, BridgeTransferRecord},
    zama::policy::validate_tx_hash,
};
use std::collections::HashSet;

pub(super) fn network(id: u64) -> String {
    if let Some(a) = BridgeAsset::from_chain_id(id) {
        return a.chain_name().into();
    }
    match id {
        11155111 => "Sepolia".into(),
        42161 => "Arbitrum".into(),
        137 => "Polygon".into(),
        84532 => "Base Sepolia".into(),
        _ => format!("Chain {id}"),
    }
}

pub(super) fn uint(v: &Value) -> Read<u64> {
    if let Some(n) = v.as_u64() {
        return Ok(n);
    }
    let Some(s) = v.as_str() else {
        return Err("A whole number is missing from this file.");
    };
    if let Some(s) = s.strip_prefix("0x") { u64::from_str_radix(s, 16) } else { s.parse() }
        .map_err(|_| "A number in this file is out of range.")
}

pub(super) fn chain(v: &Value) -> Read<u64> {
    uint(v)
        .ok()
        .filter(|n| *n > 0)
        .ok_or("This file needs a network ID (chainId). Export it again with the network included.")
}

pub(super) fn hash(v: &Value) -> Read<String> {
    validate_tx_hash(v.as_str().unwrap_or_default(), "transactionHash")
        .map_err(|_| "The public transaction ID is incomplete or invalid.")
}

pub(super) fn symbol(v: &Value) -> Read<&str> {
    v.as_str()
        .filter(|s| {
            !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        .ok_or("The asset symbol in this file is missing or unrecognized.")
}

pub(super) fn decimal(text: &str, places: usize) -> Read<u128> {
    let text = text.trim();
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if text.is_empty()
        || text == "."
        || text.ends_with('.')
        || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit())
    {
        return Err("Use digits and a decimal point. Leave out currency signs, commas and spaces.");
    }
    if fraction.len() > places {
        return Err("This amount has more decimal places than the asset supports.");
    }
    format!("{whole}{fraction:0<places$}").parse().map_err(|_| "This amount is too large to display accurately.")
}

pub(super) fn grouped(digits: &str) -> String {
    let mut output = String::new();
    for (i, digit) in digits.bytes().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            output.push(',');
        }
        output.push(digit as char);
    }
    output
}

pub(super) fn amount(units: u128, places: usize) -> String {
    let digits = format!("{units:0width$}", width = places + 1);
    let (whole, fraction) = digits.split_at(digits.len() - places);
    let mut result = grouped(whole);
    let fraction = fraction.trim_end_matches('0');
    if !fraction.is_empty() {
        result.push('.');
        result.push_str(fraction);
    }
    result
}

pub(super) fn quantity(v: &Value) -> Read<String> {
    let raw = v.as_str().ok_or("This file needs an amount in decimal notation.")?;
    let places = raw.split_once('.').map_or(0, |(_, s)| s.len());
    if places > 18 {
        return Err("This value has more than 18 decimal places.");
    }
    decimal(raw, places).map(|n| amount(n, places))
}

pub(super) fn time(v: &Value) -> Read<i64> {
    v.as_i64()
        .filter(|n| *n > 0 && DateTime::from_timestamp(*n, 0).is_some())
        .ok_or("This file is missing a readable timestamp.")
}

pub(super) fn inspect(path: &std::path::Path, kind: FileKind) -> Read<Items> {
    let is_activity = matches!(kind, FileKind::Activity);
    let extensions: &[&str] = if is_activity { &["json", "csv"] } else { &["json"] };
    let bytes = crate::library::source_file(path, 8 << 20, extensions).map_err(|_| {
        if is_activity {
            "Choose public JSON or a redacted Cloak CSV up to 8 MB."
        } else {
            "Choose a public JSON file up to 8 MB. Check that the file is still available."
        }
    })?;
    let source = digest(&bytes);
    let mut reviews = if path.extension().is_some_and(|s| s.eq_ignore_ascii_case("csv")) {
        csv_activity(&bytes)?
    } else {
        let json: Value =
            serde_json::from_slice(&bytes).map_err(|_| "This file isn’t readable JSON. Choose an original export.")?;
        match kind {
            FileKind::Activity => activity(json)?,
            FileKind::Swap => swaps::inspect(json)?,
            FileKind::Funding => vec![funding::inspect(&json)?],
            FileKind::Signer => signer::inspect(&json)?,
            FileKind::Lab(app) => app.inspect(&json, &bytes)?,
            FileKind::Pool(protocol) => pools::reports(protocol, &json)?,
            FileKind::Receipt(reference) => vec![receipt(&json, Some(&reference))?],
        }
    };
    if reviews.is_empty() {
        return Err("This file has no records to review.");
    }
    reviews.sort_by_key(|r| std::cmp::Reverse(r.observed));
    let mut ids = HashSet::new();
    Ok(reviews
        .into_iter()
        .map(|r| Entry::prepare(r, Some(source.clone())))
        .filter(|e| ids.insert(e.id.clone()))
        .collect())
}

pub(super) fn activity(json: Value) -> Read<Vec<Review>> {
    if json.get("entries").is_some() {
        let id = chain(&json["chainId"])?;
        let entries = json["entries"].as_array().ok_or("The activity entries are missing.")?;
        if entries.len() > 10_000 {
            return Err("Choose an export with at most 10,000 activity records.");
        }
        return entries
            .iter()
            .enumerate()
            .map(|(i, v)| {
                if v.get("chainId").is_some_and(|n| chain(n) != Ok(id)) {
                    return Err("The network ID in an activity row differs from the export.");
                }
                let mut item = event(v, Some(id))?;
                if entries.len() > 1 {
                    item.line("Source row", number(i + 1));
                }
                Ok(item)
            })
            .collect();
    }
    if let Some(rows) = json.as_array()
        && rows.first().is_some_and(|r| r.get("transactionHash").is_some() || r.get("result").is_some())
    {
        if rows.len() > 10_000 {
            return Err("Choose up to 10,000 receipts at once.");
        }
        return rows.iter().map(|r| receipt(r, None)).collect();
    }
    if json.is_array() || json.get("requestId").is_some() {
        return bridge_records(json);
    }
    Ok(vec![receipt(&json, None)?])
}

fn csv_activity(bytes: &[u8]) -> Read<Vec<Review>> {
    // ShieldedActivityExporter.exportCSV omits the chain and shortens identifiers.
    const HEADER: &str = "timestamp_utc,id,kind,status,amount,fee,token,broadcast_mode,counterparty,tx_hash,redaction";
    const FORMAT: &str = "Choose an original redacted Cloak activity CSV with all 11 columns.";
    let mut reader = csv::Reader::from_reader(bytes);
    if reader.headers().map_err(|_| FORMAT)?.iter().ne(HEADER.split(',')) {
        return Err(FORMAT);
    }
    reader
        .records()
        .enumerate()
        .map(|(i, row)| {
            if i >= 10_000 {
                return Err("Choose an export with at most 10,000 activity records.");
            }
            let row = row.map_err(|_| FORMAT)?;
            if &row[10] != "redacted" {
                return Err("Choose the redacted CSV export.");
            }
            let at = DateTime::parse_from_rfc3339(&row[0]).map_err(|_| FORMAT)?;
            let mut r = event(
                &serde_json::json!({
                    "kind":&row[2],"status":&row[3],"amountDecimal":&row[4],"feeDecimal":&row[5],
                    "tokenSymbol":&row[6],"timestampUnix":at.timestamp()
                }),
                None,
            )?;
            r.line("CSV row", number(i + 2));
            r.note("This CSV has no network ID. Receipts can’t be matched.");
            Ok(r)
        })
        .collect()
}

fn event(v: &Value, chain: Option<u64>) -> Read<Review> {
    let kind = match v["kind"].as_str() {
        Some("shield" | "deposit") => "Pool deposit",
        Some("unshield" | "withdraw") => "Pool withdrawal",
        Some("privateTransfer" | "send") => "Transfer",
        Some("privateAiFund") => "AI funding",
        Some("approval" | "approve") => "Approval request",
        Some("refund") => "Refund",
        _ => "Wallet activity",
    };
    let asset = symbol(&v["tokenSymbol"])?;
    let name = chain.map_or_else(|| "Redacted CSV".to_owned(), network);
    let mut record = Review::new("activity", kind, format!("{name} · {asset}"));
    record.outcome = Outcome::imported(v["status"].as_str().unwrap_or_default());
    record.observed = v["timestampUnix"].as_i64().filter(|t| *t > 0);
    if let Some(chain) = chain {
        record.line("Network", network(chain));
    }
    if record.outcome == Outcome::Attention {
        record.note("The file reports a pending protocol check. A transaction receipt alone can’t settle it.");
    }
    record.line("Amount", format!("{} {asset}", quantity(&v["amountDecimal"])?));
    if !v["feeDecimal"].is_null() {
        record.line("Fee reported", quantity(&v["feeDecimal"])?);
    }
    if let Some(chain) = chain
        && v.get("txHash").is_some_and(|v| !v.is_null() && v != "")
    {
        let tx = hash(&v["txHash"])?;
        if v.get("transactionHash").is_some_and(|other| hash(other).as_deref() != Ok(&tx)) {
            return Err("An activity row gives two different transaction IDs.");
        }
        record.mark(chain, &tx);
    }
    if chain.is_none() && matches!(record.outcome, Outcome::Pending | Outcome::Unknown) {
        record.line("File status", record.outcome.label());
        record.outcome = Outcome::Attention;
    } else if record.reference.is_none() && record.outcome == Outcome::ReportedSuccess {
        record.note("This file reports a result without a transaction ID.");
    }
    Ok(record)
}

pub(super) fn bridge_records(json: Value) -> Read<Vec<Review>> {
    let records: Vec<BridgeTransferRecord> =
        serde_json::from_value(if json.is_array() { json } else { Value::Array(vec![json]) })
            .map_err(|_| "This isn’t a Cloak bridge record or journal.")?;
    records.into_iter().map(bridge_entry).collect()
}

fn bridge_entry(item: BridgeTransferRecord) -> Read<Review> {
    if item.updated_at < item.created_at {
        return Err("The bridge update precedes the original request.");
    }
    if !bridge::is_valid_relay_request_id(&item.request_id)
        || item.origin == item.destination
        || item.amount_in_symbol != item.origin.symbol()
        || item.amount_out_symbol != item.destination.symbol()
    {
        return Err("The bridge ID, network or asset does not match this transfer.");
    }
    let mut record = Review::new(
        "swaps",
        "Bridge record",
        format!("{} → {}", item.origin.chain_name(), item.destination.chain_name()),
    );
    record.outcome = Outcome::imported(&item.status);
    record.observed = Some(item.updated_at.timestamp());
    let input = quantity(&Value::String(item.amount_in_formatted))?;
    let units = item
        .origin
        .parse_atomic_amount(&input.replace(',', ""))
        .ok_or("The bridge input has an invalid amount or precision for its network.")?;
    record.bridge(&item.request_id, item.origin.chain_id(), item.destination.chain_id(), units);
    record.line("From", format!("{input} {}", item.origin.short_label()));
    record.line(
        "To",
        format!("{} {}", quantity(&Value::String(item.amount_out_formatted))?, item.destination.short_label()),
    );
    record.line("Created", local_date(item.created_at));
    for (name, network, value) in [
        ("Origin transaction", item.origin, item.origin_tx_hash),
        ("Destination transaction", item.destination, item.destination_tx_hash),
    ] {
        if let Some(h) = value {
            let tx = hash(&Value::String(h))?;
            record.legs.push((network.chain_name().to_owned(), format!("{}/{tx}", network.chain_id())));
            record.line(name, tx);
        }
    }
    record.note("One transaction alone cannot confirm both sides of a bridge transfer.");
    Ok(record)
}

// Missing fields carry no evidence. Compare every supplied fact, even if two
// receipts agree about success but place the same transaction in different blocks.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Receipt {
    block: Option<u64>,
    block_hash: Option<String>,
    gas: Option<u64>,
    logs: Option<String>,
}

impl Receipt {
    pub fn disagreement(&self, other: &Self) -> Option<&'static str> {
        fn disagree<T: Eq>(a: &Option<T>, b: &Option<T>) -> bool {
            matches!((a,b),(Some(x),Some(y)) if x!=y)
        }
        if disagree(&self.block, &other.block) {
            Some("Receipts put this transaction in different blocks.")
        } else if disagree(&self.block_hash, &other.block_hash) {
            Some("Receipts give different block hashes for this transaction.")
        } else if disagree(&self.gas, &other.gas) {
            Some("Receipts disagree about the gas used.")
        } else if disagree(&self.logs, &other.logs) {
            Some("Receipts give different events for this transaction.")
        } else {
            None
        }
    }
    pub fn fill(&mut self, next: &Self) {
        self.block = self.block.or(next.block);
        self.gas = self.gas.or(next.gas);
        if self.block_hash.is_none() {
            self.block_hash = next.block_hash.clone();
        }
        if self.logs.is_none() {
            self.logs = next.logs.clone();
        }
    }
}

fn receipt(json: &Value, expected: Option<&str>) -> Read<Review> {
    let data = json.get("result").unwrap_or(json);
    if data.is_null() || !json["error"].is_null() {
        return Err("There’s no usable receipt in this response. The outcome is still unknown.");
    }
    let tx = hash(&data["transactionHash"])?;
    let id = chain(data.get("chainId").unwrap_or(&json["chainId"]))?;
    if json.get("chainId").is_some_and(|n| chain(n) != Ok(id)) {
        return Err("The network IDs in this receipt disagree.");
    }
    for v in [json.get("transactionHash"), json.get("txHash"), data.get("txHash")].into_iter().flatten() {
        if hash(v)? != tx {
            return Err("The transaction IDs in this receipt disagree.");
        }
    }
    let mut r = Review::new("activity", "Transaction receipt", network(id));
    r.mark(id, &tx);
    if expected.is_some_and(|key| r.reference.as_deref() != Some(key)) {
        return Err("This receipt belongs to a different network or transaction. Choose the matching file.");
    }
    let field = |key: &str| data.get(key).filter(|v| !v.is_null());
    let block = field("blockNumber").map(uint).transpose()?.filter(|&n| n > 0);
    let block_hash = field("blockHash").map(hash).transpose()?;
    let status = field("status").map(uint).transpose()?;
    r.line("Network", network(id));
    r.outcome = match (block, status) {
        (Some(_), Some(1)) => Outcome::ReportedSuccess,
        (Some(_), Some(0)) => Outcome::ReportedFailure,
        (_, Some(2..)) => return Err("The receipt status must be 0 or 1."),
        _ => Outcome::Unknown,
    };
    if let Some(n) = block {
        r.line("Block", grouped(&n.to_string()));
    }
    if let Some(h) = &block_hash {
        r.line("Block hash", h);
    }
    let gas = field("gasUsed").map(uint).transpose()?;
    if let Some(used) = gas {
        if let Some(total) = field("cumulativeGasUsed")
            && uint(total)? < used
        {
            return Err("The gas used exceeds the cumulative amount in this receipt.");
        }
        r.line("Gas used", grouped(&used.to_string()));
        if let Some(price) = field("effectiveGasPrice") {
            let fee = signer::times(signer::word(price)?, used).ok_or("The gas charge exceeds 256 bits.")?;
            r.line("Gas × price", format!("{} base units", grouped(&cloak_core::imd::eip712::u256_to_decimal(&fee))));
        }
    }
    let mut facts = Receipt { block, block_hash, gas, logs: None };
    if let Some(list) = field("logs") {
        let logs = list.as_array().ok_or("This receipt needs a list of events.")?;
        if status == Some(0) && !logs.is_empty() {
            return Err("This reader can’t reconcile a failure with retained events. Check the original result.");
        }
        let (fingerprint, bloom) = check_logs(data, logs, &tx, &facts)?;
        r.line("Events", number(logs.len()));
        if let Some(raw) = field("logsBloom") {
            if !raw.as_str().is_some_and(|s| s.eq_ignore_ascii_case(&bloom)) {
                return Err(
                    "The event addresses and topics don’t match the receipt’s log filter. The outcome is unresolved.",
                );
            }
            r.line("Log filter", "Matched the addresses and topics");
        }
        r.line("Events · SHA-256", &fingerprint);
        facts.logs = Some(fingerprint);
    }
    r.receipt = Some(facts);
    r.note("These checks compare fields in the file. They don’t establish inclusion in the chain.");
    Ok(r)
}

// Ethereum’s logsBloom includes each contract address and event topic. The
// separate local fingerprint includes the ordered data bytes as well.
fn check_logs(data: &Value, logs: &[Value], tx: &str, receipt: &Receipt) -> Read<(String, String)> {
    use cloak_core::starfish_live::{keccak256, parse_address_strict, parse_bytes32_strict};
    use sha2::{Digest, Sha256};
    const ERROR: &str = "A receipt event is incomplete, removed or inconsistent with its transaction.";
    let mut bloom = [0u8; 256];
    let mut fingerprint = Sha256::new();
    let index = data.get("transactionIndex").map(uint).transpose()?;
    let mut previous = None;
    for event in logs {
        if event.get("removed").is_some_and(|v| v != false)
            || event.get("transactionHash").is_some_and(|h| hash(h).as_deref() != Ok(tx))
            || event.get("blockNumber").is_some_and(|n| uint(n).map(Some) != Ok(receipt.block))
            || event
                .get("blockHash")
                .is_some_and(|h| hash(h).ok().as_ref() != receipt.block_hash.as_ref() || receipt.block_hash.is_none())
            || event.get("transactionIndex").is_some_and(|n| uint(n).map(Some) != Ok(index))
        {
            return Err(ERROR);
        }
        if let Some(n) = event.get("logIndex") {
            let n = uint(n)?;
            if previous.is_some_and(|last| last >= n) {
                return Err(ERROR);
            }
            previous = Some(n);
        }
        let addr = parse_address_strict(event["address"].as_str().ok_or(ERROR)?, true).map_err(|_| ERROR)?;
        let topics = event["topics"].as_array().filter(|v| v.len() <= 4).ok_or(ERROR)?;
        fingerprint.update([topics.len() as u8]);
        let mut add = |value: &[u8]| {
            for pair in keccak256(value)[..6].chunks_exact(2) {
                let bit = usize::from(u16::from_be_bytes([pair[0], pair[1]]) & 2047);
                bloom[255 - bit / 8] |= 1 << (bit % 8);
            }
            fingerprint.update(value);
        };
        add(&addr);
        for item in topics {
            add(&parse_bytes32_strict(item.as_str().ok_or(ERROR)?, true).map_err(|_| ERROR)?);
        }
        let raw = event["data"].as_str().and_then(|s| s.strip_prefix("0x")).ok_or(ERROR)?;
        let bytes = hex::decode(raw).map_err(|_| ERROR)?;
        fingerprint.update((bytes.len() as u64).to_be_bytes());
        fingerprint.update(bytes);
    }
    Ok((hex::encode(fingerprint.finalize()), format!("0x{}", hex::encode(bloom))))
}
