//! Offline E2EE v4, certificate pinning, PQ TLS, and signature gate checks,
//! plus shared test stand-in helpers reused by `chaos.rs`, `signature.rs`, `chat.rs`, and `helper.rs`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use curve25519_dalek::montgomery::MontgomeryPoint;
use hkdf::Hkdf;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use serde_json::{json, Value};
use sha2::{Digest, Sha256, Sha512};

use crate::chat::{send, send_stream_with_options, send_with_options, send_with_policy};
use crate::e2ee::{ReplyKey, SealKey};
use crate::signature::{expected_signature_text, SignatureKind, SignatureOutcome};
use crate::{GpuProof, IntelProof, Passed, Proof, Proxy, Route, SocksAddr, Stop, TcbStatus, TlsSession};

pub(crate) const MODEL: &str = "z-ai/glm-5.3-flash";
const API_KEY: &str = "sk-stand-in";
const MODEL_SEED: [u8; 32] = [0x42; 32];
const GATEWAY_SEED: [u8; 32] = [0x11; 32];

pub(crate) fn fixed_hex<const N: usize>(text: &str) -> [u8; N] {
    hex::decode(text.trim()).unwrap().try_into().unwrap()
}

pub(crate) fn model_signing_key() -> Ed25519KeyPair { Ed25519KeyPair::from_seed_unchecked(&MODEL_SEED).unwrap() }
pub(crate) fn gateway_signing_key() -> Ed25519KeyPair { Ed25519KeyPair::from_seed_unchecked(&GATEWAY_SEED).unwrap() }
pub(crate) fn keypair_pub(kp: &Ed25519KeyPair) -> [u8; 32] { kp.public_key().as_ref().try_into().unwrap() }
pub(crate) fn model_public() -> [u8; 32] { keypair_pub(&model_signing_key()) }
pub(crate) fn gateway_public() -> [u8; 32] { keypair_pub(&gateway_signing_key()) }
pub(crate) fn pinned() -> [u8; 32] { fixed_hex(include_str!("../../tests/fixtures/stand-in/spki.hex")) }

pub(crate) fn proof_with_keys(gateway_key: [u8; 32], model_key: [u8; 32], pin: [u8; 32]) -> Proof {
    Proof {
        intel: IntelProof {
            gateway_key, gateway_tls_key: pin, gateway_mrconfigid: Vec::new(), model_key,
            instances: 1, gateway_tcb: TcbStatus::UpToDate, model_tcb: vec![TcbStatus::UpToDate],
        },
        gpu: GpuProof { gpus: 8 },
    }
}

pub(crate) fn proof(pin: [u8; 32]) -> Proof { proof_with_keys(gateway_public(), model_public(), pin) }

pub(crate) fn test_passed(at: u64, instances: usize, tls: Option<TlsSession>) -> Passed {
    Passed {
        proof: Proof {
            intel: IntelProof {
                gateway_key: [0; 32], gateway_tls_key: [7; 32], gateway_mrconfigid: Vec::new(),
                model_key: ReplyKey([0x42; 32]).public(), instances,
                gateway_tcb: TcbStatus::UpToDate, model_tcb: vec![TcbStatus::UpToDate; instances],
            },
            gpu: GpuProof { gpus: 8 },
        },
        at, tls,
    }
}

pub(crate) fn sig_json(kind: &str, text: &str, kp: &Ed25519KeyPair) -> Vec<u8> {
    let sig = kp.sign(text.as_bytes());
    serde_json::to_vec(&json!({
        "signature_kind": kind, "text": text,
        "signature": hex::encode(sig.as_ref()),
        "signing_address": hex::encode(kp.public_key().as_ref()),
        "signing_algo": "ed25519"
    })).unwrap()
}

pub(crate) fn build_server_config(
    provider: rustls::crypto::CryptoProvider,
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> Arc<ServerConfig> {
    let cert = CertificateDer::from(include_bytes!("../../tests/fixtures/stand-in/server.der").to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(include_bytes!("../../tests/fixtures/stand-in/server-key.der").to_vec()));
    let mut cfg = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(versions).unwrap()
        .with_no_client_auth().with_single_cert(vec![cert], key).unwrap();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(cfg)
}

pub(crate) fn server_config() -> Arc<ServerConfig> {
    build_server_config(rustls::crypto::aws_lc_rs::default_provider(), &[&rustls::version::TLS13])
}

pub(crate) fn classical_only_server_config() -> Arc<ServerConfig> {
    let mut p = rustls::crypto::aws_lc_rs::default_provider();
    p.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519];
    build_server_config(p, &[&rustls::version::TLS13])
}

pub(crate) fn tls12_downgrade_config() -> Arc<ServerConfig> {
    let mut p = rustls::crypto::aws_lc_rs::default_provider();
    p.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519];
    build_server_config(p, &[&rustls::version::TLS12])
}

pub(crate) fn roots() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(include_bytes!("../../tests/fixtures/stand-in/ca.der").to_vec())).unwrap();
    roots
}

pub(crate) fn socks_accept(tcp: &mut TcpStream, expected: Option<(&[u8], &[u8])>) {
    let rd = |tcp: &mut TcpStream, n: usize| { let mut b = vec![0u8; n]; tcp.read_exact(&mut b).unwrap(); b };
    assert_eq!(rd(tcp, 3), [5, 1, 2]);
    tcp.write_all(&[5, 2]).unwrap();
    assert_eq!(rd(tcp, 1), [1]);
    let ulen = rd(tcp, 1)[0] as usize;
    let user = rd(tcp, ulen);
    let plen = rd(tcp, 1)[0] as usize;
    let pass = rd(tcp, plen);
    if let Some((eu, ep)) = expected {
        assert_eq!(user, eu);
        assert_eq!(pass, ep);
    }
    tcp.write_all(&[1, 0]).unwrap();
    let ask = rd(tcp, 5);
    assert_eq!(ask[..4], [5, 1, 0, 3]);
    let host = rd(tcp, ask[4] as usize);
    let port = rd(tcp, 2);
    if expected.is_some() {
        assert_eq!(host, b"cloud-api.near.ai");
        assert_eq!(port, 443u16.to_be_bytes());
    }
    tcp.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
}

pub(crate) fn accept_tls(
    listener: &TcpListener, config: Arc<ServerConfig>, timeout_s: u64, expected: Option<(&[u8], &[u8])>,
) -> StreamOwned<ServerConnection, TcpStream> {
    let (mut tcp, _) = listener.accept().unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(timeout_s))).unwrap();
    socks_accept(&mut tcp, expected);
    let mut tls = StreamOwned::new(ServerConnection::new(config).unwrap(), tcp);
    while tls.conn.is_handshaking() && tls.conn.complete_io(&mut tls.sock).is_ok() {}
    tls
}

pub(crate) fn write_http_json(tls: &mut StreamOwned<ServerConnection, TcpStream>, status: &str, body: &[u8]) {
    write!(tls, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
    tls.write_all(body).unwrap();
    tls.conn.send_close_notify();
    tls.flush().unwrap();
}

pub(crate) fn read_request(tls: &mut impl Read) -> (String, Vec<u8>) {
    let mut data = Vec::new();
    let mut more = |d: &mut Vec<u8>| {
        let mut chunk = [0u8; 16 << 10];
        let n = tls.read(&mut chunk).unwrap();
        assert!(n > 0, "the request was cut short");
        d.extend_from_slice(&chunk[..n]);
    };
    let end = loop {
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") { break at; }
        more(&mut data);
    };
    let head = String::from_utf8(data[..end].to_vec()).unwrap();
    let len: usize = header(&head, "content-length").map(|v| v.parse().unwrap()).unwrap_or(0);
    while data.len() < end + 4 + len { more(&mut data); }
    (head, data[end + 4..end + 4 + len].to_vec())
}

pub(crate) fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

pub(crate) struct Session {
    shared: [u8; 32],
    pub(crate) reply_public: [u8; 32],
    pub(crate) request_nonce: [u8; 16],
}

pub(crate) fn open_request(head: &str, body: &[u8]) -> (Value, Session) {
    let outer: Value = serde_json::from_slice(body).unwrap();
    let model = outer["model"].as_str().unwrap();
    let reply_public = fixed_hex(header(head, "x-client-pub-key").unwrap());
    let wire = hex::decode(outer["encrypted_request"].as_str().unwrap()).unwrap();
    let model_secret: [u8; 32] = Sha512::digest(MODEL_SEED)[..32].try_into().unwrap();
    let shared = MontgomeryPoint(wire[..32].try_into().unwrap()).mul_clamped(model_secret).to_bytes();
    assert_ne!(shared, [0; 32]);
    let aad = [
        b"nearai-e2ee-request-v4\x02".as_slice(), &reply_public, b"\0/v1/chat/completions\0",
        model.as_bytes(), &[0, u8::from(outer["stream"].as_bool().unwrap())],
    ].concat();
    let mut key = [0; 32];
    Hkdf::<Sha256>::new(None, &shared).expand(b"ed25519_encryption", &mut key).unwrap();
    let frame = XChaCha20Poly1305::new(&key.into())
        .decrypt(&XNonce::from(<[u8; 24]>::try_from(&wire[32..56]).unwrap()), Payload { msg: &wire[56..], aad: &aad })
        .unwrap();
    assert_eq!(frame[0], 4);
    let ts = u64::from_be_bytes(frame[1..9].try_into().unwrap());
    assert!(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs().abs_diff(ts) <= 300);
    let request_nonce = frame[9..25].try_into().unwrap();
    let len = u32::from_be_bytes(frame[25..29].try_into().unwrap()) as usize;
    assert_eq!(frame.len(), (29 + len).next_multiple_of(256));
    assert!(frame[29 + len..].iter().all(|&b| b == 0));
    (serde_json::from_slice(&frame[29..29 + len]).unwrap(), Session { shared, reply_public, request_nonce })
}

#[derive(Clone, Copy)]
pub(crate) enum Answer { Sealed, Changed, Plain, Truncated, BadPadding, WrongRequestNonce, Reject400 }

pub(crate) fn seal_v4_hex(session: &Session, inner_plain: &[u8], answer: Answer) -> String {
    let (salt, nonce) = ([0x5au8; 16], [0x7bu8; 24]);
    let info = [b"nearai-e2ee-response-key-v4\x02".as_slice(), &session.reply_public, &[0], &session.request_nonce].concat();
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&salt), &session.shared).expand(&info, &mut key).unwrap();
    let mut req_nonce = session.request_nonce;
    if matches!(answer, Answer::WrongRequestNonce) { req_nonce[0] ^= 1; }
    let aad = [
        b"nearai-e2ee-response-v4\x02".as_slice(), &session.reply_public, &[0], &req_nonce, &[0],
        &salt, b"\0/v1/chat/completions", &[0, 0, 0, 1, 0], &0u64.to_be_bytes(), &[1],
    ].concat();
    let mut frame = (inner_plain.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(inner_plain);
    frame.resize(frame.len().next_multiple_of(64), 0);
    if matches!(answer, Answer::BadPadding) {
        assert!(frame.len() > inner_plain.len() + 4);
        *frame.last_mut().unwrap() = 1;
    }
    let ct = XChaCha20Poly1305::new(&key.into())
        .encrypt(&XNonce::from(nonce), Payload { msg: &frame, aad: &aad }).unwrap();
    let mut wire = [salt.as_slice(), &nonce, &ct].concat();
    match answer {
        Answer::Changed => *wire.last_mut().unwrap() ^= 1,
        Answer::Truncated => wire.truncate(wire.len() - 5),
        _ => {}
    }
    hex::encode(wire)
}

#[derive(Clone, Copy)]
enum SignaturePlan { None, ProviderTee, Gateway, TamperedHash, WrongSignerKey, UnavailableErrorCode }

struct Seen { head: String, body: Vec<u8>, reply_body: Vec<u8>, sig_head: Option<String> }

fn gate_route(addr: SocketAddr) -> Route<'static> {
    Route::Tor(Proxy { addr: SocksAddr::Tcp(addr), user: "gate", password: "check" })
}

fn request() -> Value {
    json!({
        "model": MODEL,
        "messages": [
            {"role": "system", "content": "Answer in one word."},
            {"role": "user", "content": [{"type": "text", "text": "ping"}]},
            {"role": "assistant", "content": null, "reasoning_content": "They want a word looked up.",
             "tool_calls": [{"id": "call-0", "type": "function", "function": {"name": "look_up", "arguments": "{\"word\":\"ping\"}"}}]},
            {"role": "tool", "tool_call_id": "call-0", "name": "look_up", "content": "a short sound"},
            {"role": "user", "content": "[\"and pong?\"]"}
        ],
        "tools": [{"type": "function", "function": {"name": "look_up", "description": "Looks a word up.",
            "parameters": {"type": "object", "properties": {"word": {"type": "string"}}, "required": ["word"]}}}],
        "tool_choice": {"type": "function", "function": {"name": "look_up"}},
        "temperature": 0.2, "stream": false
    })
}

fn plain_reply() -> Value {
    json!({
        "id": "chatcmpl-stand-in", "object": "chat.completion", "created": 1795125440, "model": MODEL,
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant", "content": "pong", "reasoning_content": "They said ping.", "refusal": null,
                "tool_calls": [{"id": "call-1", "type": "function", "function": {"name": "look_up", "arguments": "{\"word\":\"pong\"}"}}]
            },
            "logprobs": null, "finish_reason": "tool_calls"
        }],
        "usage": {"prompt_tokens": 40, "completion_tokens": 12, "total_tokens": 52}
    })
}

fn stand_in(answer: Option<Answer>, config: Arc<ServerConfig>, sig_plan: SignaturePlan) -> (SocketAddr, JoinHandle<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let h = thread::spawn(move || {
        let mut tls = accept_tls(&listener, config.clone(), 30, Some((b"gate", b"check")));
        let Some(answer) = answer else {
            let mut came = Vec::new();
            let _ = tls.read_to_end(&mut came);
            return Seen { head: String::new(), body: came, reply_body: Vec::new(), sig_head: None };
        };
        let (head, body) = read_request(&mut tls);
        let (status, reply) = match answer {
            Answer::Reject400 => ("400 Bad Request", br#"{"error":{"message":"unsupported encryption version"}}"#.to_vec()),
            other => {
                let (inner, session) = open_request(&head, &body);
                assert_eq!(inner, request());
                let plain = serde_json::to_vec(&plain_reply()).unwrap();
                let resp = if matches!(other, Answer::Plain) {
                    plain
                } else {
                    serde_json::to_vec_pretty(&json!({
                        "id": "untrusted-outer-id", "model": "untrusted-outer-model",
                        "usage": {"total_tokens": 1000},
                        "encrypted_response": seal_v4_hex(&session, &plain, other),
                    })).unwrap()
                };
                ("200 OK", resp)
            }
        };
        write_http_json(&mut tls, status, &reply);
        drop(tls);
        let sig_head = (!matches!(sig_plan, SignaturePlan::None)).then(|| {
            let mut sig_tls = accept_tls(&listener, config, 30, Some((b"gate", b"check")));
            let (s_head, _) = read_request(&mut sig_tls);
            let sig_body = match sig_plan {
                SignaturePlan::None => unreachable!(),
                SignaturePlan::ProviderTee => sig_json("provider_tee", &expected_signature_text(&body, &reply, Some(MODEL)).0, &model_signing_key()),
                SignaturePlan::Gateway => sig_json("gateway", &expected_signature_text(&body, &reply, None).0, &gateway_signing_key()),
                SignaturePlan::TamperedHash => sig_json("provider_tee", &expected_signature_text(&body, b"tampered-response", Some(MODEL)).0, &model_signing_key()),
                SignaturePlan::WrongSignerKey => sig_json("provider_tee", &expected_signature_text(&body, &reply, Some(MODEL)).0, &Ed25519KeyPair::from_seed_unchecked(&[0x99; 32]).unwrap()),
                SignaturePlan::UnavailableErrorCode => serde_json::to_vec(&json!({"error_code": "SIGNATURE_NOT_AVAILABLE", "message": "Signature not recorded for this completion."})).unwrap(),
            };
            write_http_json(&mut sig_tls, "200 OK", &sig_body);
            s_head
        });
        Seen { head, body, reply_body: reply, sig_head }
    });
    (addr, h)
}

fn run(answer: Option<Answer>, pin: [u8; 32]) -> (Result<Value, Stop>, Seen) {
    let plan = if matches!(answer, Some(Answer::Sealed)) { SignaturePlan::ProviderTee } else { SignaturePlan::None };
    let (addr, h) = stand_in(answer, server_config(), plan);
    let body = serde_json::to_vec(&request()).unwrap();
    let res = send(&proof(pin), &gate_route(addr), &roots(), MODEL, API_KEY, &body).map(|(r, tls)| {
        assert_eq!(tls.protocol, "TLS 1.3");
        assert!(!tls.key_exchange.is_empty() && tls.key_exchange != "unknown");
        r
    });
    (res, h.join().unwrap())
}

#[test]
fn nears_version_4_vector_matches_the_request_and_opens_the_reply() {
    let v: Value = serde_json::from_str(include_str!("../../tests/fixtures/near-inference-sdk/e2ee-v4-ed25519.json")).unwrap();
    let f = |k: &str| v[k].as_str().unwrap();
    assert_eq!(f("endpoint_path"), "/v1/chat/completions");
    let model = SealKey::from_ed25519(&fixed_hex(f("model_public_key_hex"))).unwrap();
    let published = hex::decode(f("request_ciphertext_hex")).unwrap();
    let (sealed, resp) = model.seal_v4_with_stream_parts(
        f("request_json").as_bytes(), fixed_hex(f("canonical_reply_public_key_hex")), f("model"),
        v["unix_secs"].as_u64().unwrap(), false, (fixed_hex(f("request_nonce_hex")), [0x66; 32], published[32..56].try_into().unwrap()),
    ).unwrap();
    assert_eq!(sealed, f("request_ciphertext_hex"));
    let opened: Value = serde_json::from_slice(&resp.open_v4(f("response_ciphertext_hex")).unwrap()).unwrap();
    assert_eq!(opened, v["response_json"]);

    // Official NEAR E2EE v4 Ed25519 streaming request + SSE event/end/abort vectors.
    let stream_pub = hex::decode(f("stream_request_ciphertext_hex")).unwrap();
    let (stream_sealed, stream_resp) = model.seal_v4_with_stream_parts(
        f("stream_request_json").as_bytes(),
        fixed_hex(f("canonical_reply_public_key_hex")),
        f("model"),
        v["unix_secs"].as_u64().unwrap(),
        true,
        (fixed_hex(f("request_nonce_hex")), [0x67; 32], stream_pub[32..56].try_into().unwrap()),
    ).unwrap();
    assert_eq!(stream_sealed, f("stream_request_ciphertext_hex"));

    let mut opener = stream_resp.stream_opener();
    let events = v["sse_events"].as_array().unwrap();
    for ev in events {
        let plain = opener.open_event(ev["ciphertext_hex"].as_str().unwrap()).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&plain).unwrap(), ev["plaintext"]);
    }
    assert_eq!(opener.seen_chunks(), 2);
    let count = opener.open_end(v["sse_end"]["ciphertext_hex"].as_str().unwrap()).unwrap();
    assert_eq!(count, v["sse_end"]["plaintext"]["chunk_count"].as_u64().unwrap());
    assert!(opener.is_finished());

    // Abort vector after 1 chunk (chunk_seq = 1).
    let (_, abort_resp) = model.seal_v4_with_stream_parts(
        f("stream_request_json").as_bytes(),
        fixed_hex(f("canonical_reply_public_key_hex")),
        f("model"),
        v["unix_secs"].as_u64().unwrap(),
        true,
        (fixed_hex(f("request_nonce_hex")), [0x67; 32], stream_pub[32..56].try_into().unwrap()),
    ).unwrap();
    let mut abort_opener = abort_resp.stream_opener();
    let first = abort_opener.open_event(events[0]["ciphertext_hex"].as_str().unwrap()).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&first).unwrap(), events[0]["plaintext"]);
    let abort = abort_opener.open_abort(v["sse_abort"]["ciphertext_hex"].as_str().unwrap()).unwrap();
    assert_eq!(abort.chunk_count, 1);
    assert_eq!(abort.message, "Upstream request failed");
    assert_eq!(abort.error_type.as_deref(), Some("upstream_error"));
    assert_eq!(abort.code, Some(json!(502)));
    assert!(abort_opener.is_finished());
}

#[test]
fn the_stand_in_opens_the_request_and_the_reply_comes_back_plain() {
    let (reply, seen) = run(Some(Answer::Sealed), pinned());
    assert_eq!(reply.unwrap(), plain_reply());
    assert_eq!(seen.head.split("\r\n").next(), Some("POST /v1/chat/completions HTTP/1.1"));
    let model_pub = hex::encode(model_public());
    for (k, v) in [
        ("host", "cloud-api.near.ai"), ("authorization", "Bearer sk-stand-in"), ("content-type", "application/json"),
        ("accept-encoding", "identity"), ("x-signing-algo", "ed25519"), ("x-encryption-version", "4"),
        ("x-no-aliasing", "true"), ("x-model-pub-key", &model_pub),
    ] {
        assert_eq!(header(&seen.head, k), Some(v), "{k}");
    }
    assert_eq!(header(&seen.head, "x-encrypt-all-fields"), None);
    let env: Value = serde_json::from_slice(&seen.body).unwrap();
    let outer = env.as_object().unwrap();
    assert_eq!((outer.len(), &outer["model"], &outer["stream"], outer["encrypted_request"].is_string()), (3, &json!(MODEL), &json!(false), true));
    assert_eq!(header(seen.sig_head.as_deref().unwrap(), "host"), Some("cloud-api.near.ai"));
    assert!(!String::from_utf8_lossy(&seen.body).contains("look_up"));
}

#[test]
fn v4_error_never_downgrades() {
    let (res, seen) = run(Some(Answer::Reject400), pinned());
    assert!(matches!(res, Err(Stop::Status { code: 400, .. })), "{res:?}");
    assert_eq!(header(&seen.head, "x-encryption-version"), Some("4"));
}

#[test]
fn a_reply_must_be_complete_and_authenticate_to_this_request() {
    let mut prev = None;
    for ans in [Answer::Changed, Answer::Plain, Answer::Truncated, Answer::BadPadding, Answer::WrongRequestNonce] {
        let (res, seen) = run(Some(ans), pinned());
        assert!(matches!(res, Err(Stop::Reply(_))), "{res:?}");
        let (_, s) = open_request(&seen.head, &seen.body);
        let id = (s.reply_public, s.request_nonce);
        if let Some((ok, on)) = prev.replace(id) { assert_ne!(id.0, ok); assert_ne!(id.1, on); }
    }
}

#[test]
fn another_certificate_key_is_refused_before_any_request_byte() {
    let mut pin = pinned();
    pin[0] ^= 1;
    let (res, seen) = run(None, pin);
    assert!(matches!(res, Err(Stop::Pin)), "{res:?}");
    assert!(seen.body.is_empty());
}

#[test]
fn strict_require_pq_succeeds_over_hybrid_mlkem_stand_in() {
    let (addr, h) = stand_in(Some(Answer::Sealed), server_config(), SignaturePlan::ProviderTee);
    let (reply, tls) = send_with_policy(&proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &serde_json::to_vec(&request()).unwrap(), true).unwrap();
    assert_eq!(reply, plain_reply());
    assert!(tls.is_hybrid_pqc());
    let _ = h.join().unwrap();
}

#[test]
fn strict_require_pq_refuses_classical_x25519_before_any_request_byte() {
    let (addr, h) = stand_in(None, classical_only_server_config(), SignaturePlan::None);
    let stop = send_with_policy(&proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &serde_json::to_vec(&request()).unwrap(), true).unwrap_err();
    assert!(!stop.sent());
    let msg = stop.to_string();
    assert!(msg.contains("post-quantum") && msg.contains("X25519"), "{msg}");
    assert!(h.join().unwrap().body.is_empty());
}

#[test]
fn response_signature_provider_tee_and_gateway_verify_end_to_end() {
    let body = serde_json::to_vec(&request()).unwrap();
    for (plan, exp_kind, exp_signer) in [
        (SignaturePlan::ProviderTee, SignatureKind::ProviderTee, hex::encode(model_public())),
        (SignaturePlan::Gateway, SignatureKind::Gateway, hex::encode(gateway_public())),
    ] {
        let (addr, h) = stand_in(Some(Answer::Sealed), server_config(), plan);
        let (reply, _, sig) = send_with_options(&proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &body, false, true).unwrap();
        assert_eq!(reply, plain_reply());
        let seen = h.join().unwrap();
        let (_, req_h, resp_h) = expected_signature_text(&seen.body, &seen.reply_body, Some(MODEL));
        assert_eq!(seen.sig_head.as_deref().and_then(|s| s.split("\r\n").next()), Some("GET /v1/signature/chatcmpl-stand-in?signing_algo=ed25519 HTTP/1.1"));
        match sig {
            SignatureOutcome::Verified { kind, chat_id, signing_algo, signing_address, request_hash, response_hash } => {
                assert_eq!((kind, chat_id.as_str(), signing_algo.as_str(), signing_address, request_hash, response_hash),
                    (exp_kind, "chatcmpl-stand-in", "ed25519", exp_signer, req_h, resp_h));
            }
            other => panic!("expected Verified, got {other:?}"),
        }
    }
}

#[test]
fn tampered_response_signature_always_fails_closed_even_when_optional() {
    let body = serde_json::to_vec(&request()).unwrap();
    for plan in [SignaturePlan::TamperedHash, SignaturePlan::WrongSignerKey] {
        let (addr, h) = stand_in(Some(Answer::Sealed), server_config(), plan);
        let err = send_with_options(&proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &body, false, false).unwrap_err();
        assert!(matches!(err, Stop::Reply(_)) && err.to_string().contains("response signature failed verification"), "{err:?}");
        let _ = h.join().unwrap();
    }
}

#[test]
fn unavailable_response_signature_respects_require_signature_policy() {
    let body = serde_json::to_vec(&request()).unwrap();
    let (addr, h) = stand_in(Some(Answer::Sealed), server_config(), SignaturePlan::UnavailableErrorCode);
    let (reply, _, sig) = send_with_options(&proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &body, false, false).unwrap();
    assert_eq!(reply, plain_reply());
    assert!(matches!(sig, SignatureOutcome::Unavailable { chat_id: Some(ref id), .. } if id == "chatcmpl-stand-in"), "{sig:?}");
    let _ = h.join().unwrap();

    let (addr, h) = stand_in(Some(Answer::Sealed), server_config(), SignaturePlan::UnavailableErrorCode);
    let err = send_with_options(&proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &body, false, true).unwrap_err();
    assert!(matches!(err, Stop::Reply(_)) && err.to_string().contains("required response signature unavailable"), "{err:?}");
    let _ = h.join().unwrap();
}

fn padme_block_len(len: usize, block: usize) -> usize {
    let exp = len.ilog2();
    let padme_block = 1usize << (exp - (u32::BITS - exp.leading_zeros()));
    len.next_multiple_of(block.max(padme_block))
}

#[allow(clippy::too_many_arguments)]
fn seal_v4_stream_frame(
    session: &Session,
    salt: [u8; 16],
    nonce: [u8; 24],
    frame_kind: u8,
    chunk_seq: u64,
    is_final: u8,
    inner_plain: &[u8],
    bad_padding: bool,
) -> String {
    let info = [b"nearai-e2ee-response-key-v4\x02".as_slice(), &session.reply_public, &[0], &session.request_nonce].concat();
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&salt), &session.shared).expand(&info, &mut key).unwrap();
    let aad = [
        b"nearai-e2ee-response-v4\x02".as_slice(), &session.reply_public, &[0], &session.request_nonce, &[0],
        &salt, b"\0/v1/chat/completions", &[0, 1, 0, frame_kind, 0], &chunk_seq.to_be_bytes(), &[is_final],
    ].concat();
    let mut frame = (inner_plain.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(inner_plain);
    frame.resize(padme_block_len(frame.len(), 64), 0);
    if bad_padding {
        assert!(frame.len() > inner_plain.len() + 4);
        *frame.last_mut().unwrap() = 0x42;
    }
    let ct = XChaCha20Poly1305::new(&key.into())
        .encrypt(&XNonce::from(nonce), Payload { msg: &frame, aad: &aad }).unwrap();
    hex::encode([salt.as_slice(), &nonce, &ct].concat())
}

fn is_peer_close(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::ConnectionAborted
    )
}

fn write_http_sse_chunked(tls: &mut StreamOwned<ServerConnection, TcpStream>, frames: &[String]) -> Vec<u8> {
    let mut raw_body = Vec::new();
    let header = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    if let Err(err) = tls.write_all(header) {
        if is_peer_close(&err) {
            return raw_body;
        }
        panic!("write SSE response headers failed: {err}");
    }
    for frame in frames {
        let bytes = frame.as_bytes();
        raw_body.extend_from_slice(bytes);
        let chunk_head = format!("{:x}\r\n", bytes.len());
        for part in [chunk_head.as_bytes(), bytes, b"\r\n"] {
            if let Err(err) = tls.write_all(part) {
                if is_peer_close(&err) {
                    return raw_body;
                }
                panic!("write SSE chunk failed: {err}");
            }
        }
        if let Err(err) = tls.flush() {
            if is_peer_close(&err) {
                return raw_body;
            }
            panic!("flush SSE chunk failed: {err}");
        }
    }
    if let Err(err) = tls.write_all(b"0\r\n\r\n") {
        if is_peer_close(&err) {
            return raw_body;
        }
        panic!("write SSE terminator failed: {err}");
    }
    tls.conn.send_close_notify();
    if let Err(err) = tls.flush() {
        if !is_peer_close(&err) {
            panic!("flush SSE close_notify failed: {err}");
        }
    }
    raw_body
}

fn stream_request_body() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "model": MODEL,
        "messages": [{"role": "user", "content": "stream ping"}],
        "stream": true,
        "stream_options": {"include_usage": true},
        "temperature": 0.2
    })).unwrap()
}

#[derive(Clone, Copy)]
enum StreamPlan {
    Happy,
    AbortAfterOne,
    SaltChanged,
    DroppedChunk,
    WrongChunkCount,
    DoneWithoutEnd,
    PrematureEof,
    TrailingEventAfterEnd,
    PlaintextDowngrade,
    UnauthenticatedErrorEvent,
    BadPadding,
    ZeroChunkEnd,
}

fn stream_stand_in(plan: StreamPlan, sig_plan: SignaturePlan) -> (SocketAddr, JoinHandle<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let config = server_config();
    let h = thread::spawn(move || {
        let mut tls = accept_tls(&listener, config.clone(), 30, Some((b"gate", b"check")));
        let (head, body) = read_request(&mut tls);
        let (inner, session) = open_request(&head, &body);
        assert_eq!(inner["stream"], json!(true));
        let salt = [0x5au8; 16];
        let c0 = serde_json::to_vec(&json!({
            "id": "chatcmpl-stream-1", "object": "chat.completion.chunk", "created": 1796050001, "model": MODEL,
            "choices": [{"index": 0, "delta": {"role": "assistant", "content": "Hel"}, "finish_reason": null}]
        })).unwrap();
        let c1 = serde_json::to_vec(&json!({
            "id": "chatcmpl-stream-1", "object": "chat.completion.chunk", "created": 1796050001, "model": MODEL,
            "choices": [{"index": 0, "delta": {"content": "lo!"}, "finish_reason": "stop"}]
        })).unwrap();
        let c2 = serde_json::to_vec(&json!({
            "id": "chatcmpl-stream-1", "object": "chat.completion.chunk", "created": 1796050001, "model": MODEL,
            "choices": [], "usage": {"prompt_tokens": 5, "completion_tokens": 2, "total_tokens": 7}
        })).unwrap();

        let ev = |s: [u8; 16], seq: u64, n: u8, p: &[u8], bad_pad: bool| {
            format!(
                "data: {}\n\n",
                json!({
                    "id": "outer-untrusted-id",
                    "encrypted_event": seal_v4_stream_frame(&session, s, [n; 24], 0x02, seq, 0, p, bad_pad)
                })
            )
        };
        let end_frame = |seq: u64, count: u64| {
            let p = serde_json::to_vec(&json!({"chunk_count": count})).unwrap();
            format!("data: {}\n\n", json!({"encrypted_end": seal_v4_stream_frame(&session, salt, [0xee; 24], 0x03, seq, 1, &p, false)}))
        };
        let abort_frame = |seq: u64, count: u64| {
            let p = serde_json::to_vec(&json!({
                "chunk_count": count,
                "error": {"message": "Upstream enclave timeout", "type": "upstream_error", "code": 504}
            })).unwrap();
            format!("data: {}\n\n", json!({"encrypted_abort": seal_v4_stream_frame(&session, salt, [0xab; 24], 0x04, seq, 1, &p, false)}))
        };

        let frames: Vec<String> = match plan {
            StreamPlan::Happy => vec![
                ": keepalive\n\n".into(),
                ev(salt, 0, 0x10, &c0, false),
                ev(salt, 1, 0x11, &c1, false),
                ev(salt, 2, 0x12, &c2, false),
                end_frame(3, 3),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::AbortAfterOne => vec![
                ev(salt, 0, 0x10, &c0, false),
                abort_frame(1, 1),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::SaltChanged => vec![
                ev(salt, 0, 0x10, &c0, false),
                ev([0x99u8; 16], 1, 0x11, &c1, false),
                end_frame(2, 2),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::DroppedChunk => vec![
                ev(salt, 0, 0x10, &c0, false),
                ev(salt, 2, 0x12, &c2, false),
                end_frame(3, 3),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::WrongChunkCount => vec![
                ev(salt, 0, 0x10, &c0, false),
                end_frame(1, 2),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::DoneWithoutEnd => vec![
                ev(salt, 0, 0x10, &c0, false),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::PrematureEof => vec![
                ev(salt, 0, 0x10, &c0, false),
            ],
            StreamPlan::TrailingEventAfterEnd => vec![
                ev(salt, 0, 0x10, &c0, false),
                end_frame(1, 1),
                ev(salt, 1, 0x11, &c1, false),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::PlaintextDowngrade => vec![
                format!("data: {}\n\n", String::from_utf8(c0).unwrap()),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::UnauthenticatedErrorEvent => vec![
                ev(salt, 0, 0x10, &c0, false),
                "event: error\ndata: {\"message\":\"mitm error\"}\n\n".into(),
            ],
            StreamPlan::BadPadding => vec![
                ev(salt, 0, 0x10, &c0, true),
                end_frame(1, 1),
                "data: [DONE]\n\n".into(),
            ],
            StreamPlan::ZeroChunkEnd => vec![
                end_frame(0, 0),
                "data: [DONE]\n\n".into(),
            ],
        };
        let raw_body = write_http_sse_chunked(&mut tls, &frames);
        drop(tls);

        let sig_head = (!matches!(sig_plan, SignaturePlan::None)).then(|| {
            let mut sig_tls = accept_tls(&listener, config, 30, Some((b"gate", b"check")));
            let (s_head, _) = read_request(&mut sig_tls);
            let sig_body = match sig_plan {
                SignaturePlan::None => unreachable!(),
                SignaturePlan::ProviderTee => sig_json("provider_tee", &expected_signature_text(&body, &raw_body, Some(MODEL)).0, &model_signing_key()),
                SignaturePlan::Gateway => sig_json("gateway", &expected_signature_text(&body, &raw_body, None).0, &gateway_signing_key()),
                SignaturePlan::TamperedHash => sig_json("provider_tee", &expected_signature_text(&body, b"tampered-sse", Some(MODEL)).0, &model_signing_key()),
                SignaturePlan::WrongSignerKey => sig_json("provider_tee", &expected_signature_text(&body, &raw_body, Some(MODEL)).0, &Ed25519KeyPair::from_seed_unchecked(&[0x99; 32]).unwrap()),
                SignaturePlan::UnavailableErrorCode => serde_json::to_vec(&json!({"error_code": "SIGNATURE_NOT_AVAILABLE"})).unwrap(),
            };
            write_http_json(&mut sig_tls, "200 OK", &sig_body);
            s_head
        });
        Seen { head, body, reply_body: raw_body, sig_head }
    });
    (addr, h)
}

#[test]
fn authenticated_streaming_verifies_chunks_end_and_exact_wire_signature() {
    let (addr, h) = stream_stand_in(StreamPlan::Happy, SignaturePlan::ProviderTee);
    let mut chunks = Vec::new();
    let (tls, sig, count) = send_stream_with_options(
        &proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &stream_request_body(), true, true,
        |c| { chunks.push(c); true },
    ).unwrap();
    let seen = h.join().unwrap();
    assert_eq!(count, 3);
    assert_eq!(chunks.len(), 3);
    assert_eq!(chunks[0]["choices"][0]["delta"]["content"], "Hel");
    assert_eq!(chunks[1]["choices"][0]["delta"]["content"], "lo!");
    assert_eq!(chunks[2]["usage"]["total_tokens"], 7);
    assert!(tls.is_hybrid_pqc());
    assert_eq!(header(&seen.head, "accept"), Some("text/event-stream"));
    assert_eq!(header(&seen.head, "x-encryption-version"), Some("4"));
    assert_eq!(
        seen.sig_head.as_deref().and_then(|s| s.split("\r\n").next()),
        Some("GET /v1/signature/chatcmpl-stream-1?signing_algo=ed25519 HTTP/1.1"),
    );
    let (_, exp_req_h, exp_resp_h) = expected_signature_text(&seen.body, &seen.reply_body, Some(MODEL));
    match sig {
        SignatureOutcome::Verified { kind, chat_id, request_hash, response_hash, .. } => {
            assert_eq!((kind, chat_id.as_str(), request_hash, response_hash),
                (SignatureKind::ProviderTee, "chatcmpl-stream-1", exp_req_h, exp_resp_h));
        }
        other => panic!("expected verified streaming provider_tee signature, got {other:?}"),
    }
}

#[test]
fn authenticated_streaming_abort_skips_signature_and_surfaces_enclave_error() {
    let (addr, h) = stream_stand_in(StreamPlan::AbortAfterOne, SignaturePlan::None);
    let mut chunks = Vec::new();
    let err = send_stream_with_options(
        &proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &stream_request_body(), false, true,
        |c| { chunks.push(c); true },
    ).unwrap_err();
    let seen = h.join().unwrap();
    assert_eq!(chunks.len(), 1);
    assert!(matches!(err, Stop::Reply(_)), "{err:?}");
    assert!(err.to_string().contains("Upstream enclave timeout"), "{err}");
    assert!(seen.sig_head.is_none());
}

#[test]
fn streaming_rejects_salt_swap_drops_truncation_plaintext_downgrade_and_tampered_sig() {
    for (label, plan, sig_plan) in [
        ("salt changed", StreamPlan::SaltChanged, SignaturePlan::None),
        ("dropped chunk", StreamPlan::DroppedChunk, SignaturePlan::None),
        ("wrong chunk_count", StreamPlan::WrongChunkCount, SignaturePlan::None),
        ("DONE without encrypted_end", StreamPlan::DoneWithoutEnd, SignaturePlan::None),
        ("premature EOF", StreamPlan::PrematureEof, SignaturePlan::None),
        ("event after encrypted_end", StreamPlan::TrailingEventAfterEnd, SignaturePlan::None),
        ("plaintext downgrade", StreamPlan::PlaintextDowngrade, SignaturePlan::None),
        ("unauthenticated event: error", StreamPlan::UnauthenticatedErrorEvent, SignaturePlan::None),
        ("bad padding", StreamPlan::BadPadding, SignaturePlan::None),
        ("zero-chunk encrypted_end", StreamPlan::ZeroChunkEnd, SignaturePlan::None),
        ("tampered wire signature", StreamPlan::Happy, SignaturePlan::TamperedHash),
    ] {
        let (addr, h) = stream_stand_in(plan, sig_plan);
        let err = send_stream_with_options(
            &proof(pinned()), &gate_route(addr), &roots(), MODEL, API_KEY, &stream_request_body(), false, false,
            |_| true,
        ).unwrap_err();
        assert!(matches!(err, Stop::Reply(_)), "{label}: {err:?}");
        let _ = h.join().unwrap();
    }
}
