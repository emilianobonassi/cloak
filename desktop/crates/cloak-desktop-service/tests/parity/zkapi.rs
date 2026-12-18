//! 107–114 still need installed macOS evidence. The client can classify a stale
//! reply, but these tests cannot establish approval binding or replay prevention.
//! Review edits, cancellation, ledger changes and balance checks happen outside
//! these exchanges. A wallet snapshot or a broken stream cannot prove VM state.

use super::*;
use cloak_door::{
    PAY_FRAME_ANSWER, PayAnswerPayload, PayAsk, PayCallPayload, PayConnection, PayPress,
    ZkApiClient, ZkApiState, press_stop_words, quote_went_stale, read_pay_frame, read_stop_words,
    write_pay_frame,
};
use std::collections::VecDeque;
use std::io::{self, Cursor, Read};
use std::sync::{Arc, mpsc};

const FUNDING: &str = "0x1111111111111111111111111111111111111111";
const RECIPIENT: &str = "0x2222222222222222222222222222222222222222";
const EXPIRY_MS: i64 = 1_900_000_030_000;

// Each opener call gets one disposable stream. Record it before the first write
// so local input failures can be distinguished from a refusal by the peer.
struct Peer {
    request: Arc<Mutex<Vec<u8>>>,
    reply: Cursor<Vec<u8>>,
}

impl Write for Peer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.request.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Read for Peer {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.reply.read(bytes)
    }
}

struct Requests(mpsc::Receiver<Arc<Mutex<Vec<u8>>>>);

fn fixture(replies: impl IntoIterator<Item = Vec<u8>>) -> (ZkApiClient, Requests) {
    let replies = Mutex::new(replies.into_iter().collect::<VecDeque<_>>());
    let (sent, received) = mpsc::channel();
    let client = ZkApiClient::with_opener(Arc::new(move || {
        let request = Arc::new(Mutex::new(Vec::new()));
        sent.send(Arc::clone(&request)).unwrap();
        let reply = replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected connection");
        Ok(PayConnection {
            stream: Box::new(Peer {
                request,
                reply: Cursor::new(reply),
            }),
            hang_up: Box::new(|| {}),
        })
    }));
    (client, Requests(received))
}

fn answer(status: u16, body: Value) -> Vec<u8> {
    let payload = PayAnswerPayload {
        status,
        body: body.to_string(),
    };
    let mut frame = Vec::new();
    let bytes = serde_json::to_vec(&payload).unwrap();
    write_pay_frame(&mut frame, PAY_FRAME_ANSWER, &bytes).unwrap();
    frame
}

impl Requests {
    fn frame(&self, ask: PayAsk) -> Vec<u8> {
        let request = self.0.try_recv().expect("missing client request");
        let request = request.lock().unwrap();
        let mut bytes = request.as_slice();
        let (kind, payload) = read_pay_frame(&mut bytes).unwrap().unwrap();
        assert_eq!(kind, ask as u8);
        assert!(bytes.is_empty(), "unexpected data after request");
        payload
    }

    fn call(&self, method: &str, path: &str, body: Option<Value>) {
        let call: PayCallPayload = serde_json::from_slice(&self.frame(PayAsk::Call)).unwrap();
        assert_eq!(call.method, method);
        assert_eq!(call.path, path);
        match body {
            Some(expected) => {
                assert_eq!(serde_json::from_str::<Value>(&call.body).unwrap(), expected);
            }
            None => assert!(call.body.is_empty()),
        }
    }

    fn snapshot(&self) {
        let view: Value = serde_json::from_slice(&self.frame(PayAsk::View)).unwrap();
        assert_eq!(view, json!({"chain": true}));
        self.call("GET", "/admin/funding/address", None);
        self.call("GET", "/admin/withdrawal", None);
        self.call("GET", "/admin/return", None);
    }

    fn finished(self) {
        assert!(
            self.0.try_recv().is_err(),
            "unexpected additional connection"
        );
    }
}

fn snapshot(note_id: Option<u32>) -> [Vec<u8>; 4] {
    let balance = "800000000000000";
    let note = note_id.map(|id| json!({"note_id": id, "expiry_ts": 1_901_000_000}));
    let view = json!({
        "wallet": {"has_note": note.is_some(), "pending_request": false, "note": note},
        "chain": {"block": 48, "time": 1_900_000_000, "paused": false, "balance_wei": balance}
    });
    let funding = json!({
        "address": FUNDING, "chain_id": 1, "eth_balance": balance,
        "phase": if note_id.is_some() { "active" } else { "ready" }
    });
    let withdrawal = json!({
        "eth_balance": balance, "private_balance": if note_id.is_some() { 4_000_000 } else { 0 },
        "phase": if note_id.is_some() { "ready" } else { "no_note" }
    });
    let returning = json!({"eth_balance": balance, "phase": "idle"});
    [view, funding, withdrawal, returning].map(|body| answer(200, body))
}

#[tokio::test]
async fn funding_quote_preserves_micro_usd_fee_total_and_expiry() {
    let reply = json!({
        "id": "deposit-1", "kind": "deposit", "input_micro_usd": 20_000_003,
        "amount": 5_000_000, "principal_wei": "5000000000000000",
        "required_fee_wei": "100000000000007", "required_total_wei": "5100000000000007",
        "shortfall_wei": "0", "expires_at": EXPIRY_MS
    });
    let (client, requests) = fixture([answer(200, reply)]);
    let quote = client.quote_funding(20_000_003).await.unwrap();
    assert_eq!(quote.id, "deposit-1");
    assert_eq!(quote.kind, "deposit");
    assert_eq!(quote.input_micro_usd, Some(20_000_003));
    assert_eq!(quote.amount, 5_000_000);
    assert_eq!(quote.principal_wei, "5000000000000000");
    assert_eq!(quote.required_fee_wei, "100000000000007");
    assert_eq!(quote.required_total_wei, "5100000000000007");
    assert_eq!(quote.shortfall_wei, "0");
    assert_eq!(quote.expires_at, EXPIRY_MS);
    requests.call(
        "POST",
        "/admin/funding/quote",
        Some(json!({"micro_usd": 20_000_003})),
    );
    requests.finished();
}

#[tokio::test]
async fn withdrawal_estimate_distinguishes_wei_from_gas_and_errors_from_zero() {
    let estimate = json!({
        "balance_wei": "150000000000001", "gas_limit": 600_000,
        "expected_fee_wei": "480000000000000", "required_fee_wei": "540000000000000",
        "fee_reserve_wei": "600000000000000", "shortfall_wei": "449999999999999"
    });
    let mut incomplete = estimate.clone();
    incomplete["required_fee_wei"] = Value::Null;
    let (client, requests) = fixture([
        answer(200, estimate),
        answer(503, json!({"error": "fee unavailable"})),
        answer(200, incomplete),
    ]);
    let fee = client.estimate_withdrawal_fee().await.unwrap();
    assert_eq!(fee.gas_limit, 600_000);
    assert_eq!(fee.balance_wei, "150000000000001");
    assert_eq!(fee.expected_fee_wei, "480000000000000");
    assert_eq!(fee.required_fee_wei, "540000000000000");
    assert_eq!(fee.fee_reserve_wei, "600000000000000");
    assert_eq!(fee.shortfall_wei, "449999999999999");
    requests.call("GET", "/cloak/withdrawal/fee", None);
    for _ in 0..2 {
        let failure = client.estimate_withdrawal_fee().await.unwrap_err();
        assert_eq!(failure.code, "zkapi_failed");
        requests.call("GET", "/cloak/withdrawal/fee", None);
    }
    requests.finished();
}

#[tokio::test]
async fn eth_quote_rejects_malformed_inputs_before_opening_a_stream() {
    let (client, requests) = fixture([]);
    for (destination, wei) in [
        ("0x1234", "100"),
        ("0x222222222222222222222222222222222222222g", "100"),
        (RECIPIENT, "-1"),
        (RECIPIENT, "1.5"),
        (RECIPIENT, "1e18"),
    ] {
        let failure = client.quote_return(destination, wei).await.unwrap_err();
        assert_eq!(failure.code, "invalid_request_error");
    }
    requests.finished();
}

#[tokio::test]
async fn eth_quote_preserves_the_destination_and_a_one_wei_edit() {
    let inputs = [
        ("return-1", "9007199254740992", "9107199254740992"),
        ("return-2", "9007199254740993", "9107199254740993"),
    ];
    let replies = inputs.map(|(id, wei, total)| {
        let quote = json!({
            "id": id, "kind": "return", "destination": RECIPIENT, "amount": 0,
            "principal_wei": wei, "required_fee_wei": "100000000000000",
            "required_total_wei": total, "shortfall_wei": "0", "expires_at": EXPIRY_MS
        });
        answer(200, quote)
    });
    let (client, requests) = fixture(replies);
    for (id, wei, total) in inputs {
        let quote = client.quote_return(RECIPIENT, wei).await.unwrap();
        assert_eq!(quote.id, id);
        assert_eq!(quote.destination.as_deref(), Some(RECIPIENT));
        assert_eq!(quote.principal_wei, wei);
        assert_eq!(quote.required_total_wei, total);
        requests.call(
            "POST",
            "/admin/return/quote",
            Some(json!({"destination": RECIPIENT, "amount_wei": wei})),
        );
    }
    requests.finished();
}

#[tokio::test]
async fn interrupted_snapshot_fails_then_a_fresh_read_observes_no_note() {
    let mut interrupted = snapshot(Some(7));
    interrupted[3].clear();
    let replies = snapshot(Some(7))
        .into_iter()
        .chain(interrupted)
        .chain(snapshot(None));
    let (client, requests) = fixture(replies);
    assert_eq!(
        client.read_wallet().await.unwrap().state(),
        ZkApiState::Ready
    );
    requests.snapshot();
    let failure = client.read_wallet().await.unwrap_err();
    assert_eq!(failure.code, "pay_stream_closed");
    assert!(read_stop_words(&failure).contains("Try again"));
    requests.snapshot();
    let empty = client.read_wallet().await.unwrap();
    requests.snapshot();
    assert_eq!(empty.state(), ZkApiState::None);
    let refusal = client.quote_withdrawal(&empty).await.unwrap_err();
    assert_eq!(refusal.code, "zkapi_unread");
    requests.finished();
}

#[tokio::test]
async fn withdrawal_quote_uses_the_loaded_note_and_distinguishes_peer_refusals() {
    let quote = json!({
        "id": "withdrawal-1", "kind": "withdrawal", "note_id": 7, "destination": FUNDING,
        "amount": 4_000_000, "principal_wei": "4000000000000000",
        "required_fee_wei": "300000000000000", "required_total_wei": "300000000000000",
        "shortfall_wei": "0", "expires_at": EXPIRY_MS
    });
    let replies = snapshot(Some(7)).into_iter().chain([
        answer(200, quote),
        answer(409, json!({"error": "quote expired"})),
        answer(409, json!({"error": {"message": "quote changed"}})),
        answer(422, json!({"error": "insufficient balance"})),
    ]);
    let (client, requests) = fixture(replies);
    let wallet = client.read_wallet().await.unwrap();
    requests.snapshot();
    let expected = json!({"destination": FUNDING, "note_id": 7});
    let quote = client.quote_withdrawal(&wallet).await.unwrap();
    requests.call("POST", "/admin/withdrawal/quote", Some(expected.clone()));
    assert_eq!(quote.id, "withdrawal-1");
    assert_eq!(quote.note_id, Some(7));
    assert_eq!(quote.destination.as_deref(), Some(FUNDING));
    assert_eq!(quote.amount, wallet.withdrawal.private_balance);
    assert_eq!(quote.principal_wei, "4000000000000000");
    assert_eq!(quote.required_fee_wei, "300000000000000");
    assert_eq!(quote.expires_at, EXPIRY_MS);
    for stale in [true, true, false] {
        let refusal = client.quote_withdrawal(&wallet).await.unwrap_err();
        requests.call("POST", "/admin/withdrawal/quote", Some(expected.clone()));
        assert_eq!(refusal.code, "zkapi_failed");
        assert_eq!(quote_went_stale(&refusal), stale);
        if !stale {
            let message = press_stop_words(PayPress::Quote, &refusal);
            assert!(message.contains("Not enough ETH"));
        }
    }
    requests.finished();
}

#[tokio::test]
async fn closed_transport_refuses_reads_and_quotes_with_recovery_guidance() {
    // A fixed zero-length buffer cannot accept even the frame header.
    let client = ZkApiClient::with_opener(Arc::new(|| {
        Ok(PayConnection {
            stream: Box::new(Cursor::new([0_u8; 0])),
            hang_up: Box::new(|| {}),
        })
    }));
    let read = client.read_wallet().await.unwrap_err();
    let estimate = client.estimate_withdrawal_fee().await.unwrap_err();
    let quote = client.quote_funding(5_000_000).await.unwrap_err();
    for failure in [read, estimate, quote] {
        assert_eq!(failure.code, "pay_stream_closed");
        assert!(failure.message.contains("Stop and start the Sealed VM"));
    }
}
