//! NEAR AI Cloud E2EE v4 for Ed25519 non-streaming and authenticated SSE streaming
//! (`nearai/inference-proxy` docs/e2ee.md).

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::montgomery::MontgomeryPoint;
use hkdf::Hkdf;
use serde::Deserialize;
use serde_json::Value;
use sha2::Sha256;

pub(crate) const CHAT_PATH: &str = "/v1/chat/completions";
const ED25519_SUITE_ID: u8 = 0x02;
const NON_STREAMING: u8 = 0;
const STREAMING: u8 = 1;
const JSON_RESPONSE: u8 = 0x01;
const STREAM_EVENT: u8 = 0x02;
const STREAM_END: u8 = 0x03;
const STREAM_ABORT: u8 = 0x04;
const REQUEST_HEADER_LEN: usize = 1 + 8 + 16 + 4;
const REQUEST_BLOCK: usize = 256;
const RESPONSE_HEADER_LEN: usize = 4;
const RESPONSE_BLOCK: usize = 64;

pub(crate) struct SealKey(MontgomeryPoint);

impl SealKey {
    /// Accept only a point of the curve's prime-order subgroup.
    pub(crate) fn from_ed25519(key: &[u8; 32]) -> Option<Self> {
        let point = CompressedEdwardsY(*key).decompress()?;
        (!point.is_small_order() && point.is_torsion_free()).then(|| Self(point.to_montgomery()))
    }

    pub(crate) fn seal_v4_stream(
        &self,
        inner_json: &[u8],
        reply_public: [u8; 32],
        model: &str,
        unix_seconds: u64,
        stream: bool,
    ) -> Option<(String, ResponseKey)> {
        self.seal_v4_with_stream_parts(
            inner_json,
            reply_public,
            model,
            unix_seconds,
            stream,
            (crate::random()?, crate::random()?, crate::random()?),
        )
    }

    pub(crate) fn seal_v4_with_stream_parts(
        &self,
        inner_json: &[u8],
        reply_public: [u8; 32],
        model: &str,
        unix_seconds: u64,
        stream: bool,
        (request_nonce, ephemeral_secret, aead_nonce): ([u8; 16], [u8; 32], [u8; 24]),
    ) -> Option<(String, ResponseKey)> {
        let shared = self.0.mul_clamped(ephemeral_secret);
        if shared.as_bytes() == &[0; 32] {
            return None;
        }
        let inner_len = u32::try_from(inner_json.len()).ok()?;
        let padded_end = padded_len(
            REQUEST_HEADER_LEN.checked_add(inner_json.len())?,
            REQUEST_BLOCK,
        )?;
        let mut frame = Vec::with_capacity(padded_end);
        frame.push(4);
        frame.extend_from_slice(&unix_seconds.to_be_bytes());
        frame.extend_from_slice(&request_nonce);
        frame.extend_from_slice(&inner_len.to_be_bytes());
        frame.extend_from_slice(inner_json);
        frame.resize(padded_end, 0);

        let stream_flag = if stream { STREAMING } else { NON_STREAMING };
        let aad = [
            b"nearai-e2ee-request-v4".as_slice(),
            &[ED25519_SUITE_ID],
            &reply_public,
            &[0],
            CHAT_PATH.as_bytes(),
            &[0],
            model.as_bytes(),
            &[0, stream_flag],
        ]
        .concat();
        let sealed = cipher(&shared, None, b"ed25519_encryption")?
            .encrypt(
                &XNonce::from(aead_nonce),
                Payload {
                    msg: &frame,
                    aad: &aad,
                },
            )
            .ok()?;
        let ephemeral_public = MontgomeryPoint::mul_base_clamped(ephemeral_secret);
        let wire = [ephemeral_public.as_bytes().as_slice(), &aead_nonce, &sealed].concat();
        Some((
            hex::encode(wire),
            ResponseKey {
                shared,
                reply_public,
                request_nonce,
            },
        ))
    }
}

pub(crate) struct ReplyKey(pub(crate) [u8; 32]);

impl ReplyKey {
    pub(crate) fn fresh() -> Option<Self> {
        crate::random().map(Self)
    }
    pub(crate) fn public(&self) -> [u8; 32] {
        EdwardsPoint::mul_base_clamped(self.0).compress().to_bytes()
    }
}

pub(crate) struct ResponseKey {
    shared: MontgomeryPoint,
    reply_public: [u8; 32],
    request_nonce: [u8; 16],
}

impl ResponseKey {
    fn key_info(&self) -> Vec<u8> {
        [
            b"nearai-e2ee-response-key-v4".as_slice(),
            &[ED25519_SUITE_ID],
            &self.reply_public,
            &[0],
            &self.request_nonce,
        ]
        .concat()
    }

    fn response_aad(
        &self,
        salt: &[u8],
        stream_flag: u8,
        frame_kind: u8,
        chunk_seq: u64,
        is_final: u8,
    ) -> Vec<u8> {
        [
            b"nearai-e2ee-response-v4".as_slice(),
            &[ED25519_SUITE_ID],
            &self.reply_public,
            &[0],
            &self.request_nonce,
            &[0],
            salt,
            &[0],
            CHAT_PATH.as_bytes(),
            &[0, stream_flag, 0, frame_kind, 0],
            &chunk_seq.to_be_bytes(),
            &[is_final],
        ]
        .concat()
    }

    pub(crate) fn open_v4(&self, sealed: &str) -> Option<Vec<u8>> {
        let wire = hex::decode(sealed).ok()?;
        let (salt, body) = wire.split_at_checked(16)?;
        let (nonce, ciphertext) = body.split_at_checked(24)?;
        let nonce: [u8; 24] = nonce.try_into().ok()?;
        let info = self.key_info();
        let aad = self.response_aad(salt, NON_STREAMING, JSON_RESPONSE, 0, 1);
        let frame = cipher(&self.shared, Some(salt), &info)?
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .ok()?;
        unpad_response_frame(&frame)
    }

    pub(crate) fn stream_opener(self) -> StreamOpener {
        StreamOpener {
            key: self,
            response_salt: None,
            cached_cipher: None,
            next_seq: 0,
            finished: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StreamAbort {
    pub(crate) chunk_count: u64,
    pub(crate) message: String,
    pub(crate) error_type: Option<String>,
    pub(crate) code: Option<Value>,
}

impl StreamAbort {
    pub(crate) fn describe(&self) -> String {
        match (&self.error_type, &self.code) {
            (Some(t), Some(c)) => format!("{} ({t}, code {c})", self.message),
            (Some(t), None) => format!("{} ({t})", self.message),
            (None, Some(c)) => format!("{} (code {c})", self.message),
            (None, None) => self.message.clone(),
        }
    }
}

#[derive(Deserialize)]
struct StreamEndPayload {
    chunk_count: u64,
}

#[derive(Deserialize)]
struct StreamAbortPayload {
    chunk_count: u64,
    #[serde(default)]
    error: Option<StreamAbortError>,
}

#[derive(Deserialize)]
struct StreamAbortError {
    #[serde(default)]
    message: Option<String>,
    #[serde(rename = "type", default)]
    error_type: Option<String>,
    #[serde(default)]
    code: Option<Value>,
}

pub(crate) struct StreamOpener {
    key: ResponseKey,
    response_salt: Option<[u8; 16]>,
    cached_cipher: Option<XChaCha20Poly1305>,
    next_seq: u64,
    finished: bool,
}

impl StreamOpener {
    pub(crate) fn is_finished(&self) -> bool {
        self.finished
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn seen_chunks(&self) -> u64 {
        self.next_seq
    }

    pub(crate) fn open_event(&mut self, sealed: &str) -> Result<Vec<u8>, &'static str> {
        if self.finished {
            return Err("stream received an event after finishing");
        }
        let seq = self.next_seq;
        let plain = self.open_frame(sealed, STREAM_EVENT, seq, 0)?;
        self.next_seq = seq.checked_add(1).ok_or("stream sequence overflow")?;
        Ok(plain)
    }

    pub(crate) fn open_end(&mut self, sealed: &str) -> Result<u64, &'static str> {
        if self.finished {
            return Err("duplicate stream terminator");
        }
        let plain = self.open_frame(sealed, STREAM_END, self.next_seq, 1)?;
        let end: StreamEndPayload = serde_json::from_slice(&plain)
            .map_err(|_| "authenticated encrypted_end payload is not valid JSON")?;
        if end.chunk_count != self.next_seq {
            return Err("encrypted_end chunk_count does not match received chunks");
        }
        self.finished = true;
        Ok(end.chunk_count)
    }

    pub(crate) fn open_abort(&mut self, sealed: &str) -> Result<StreamAbort, &'static str> {
        if self.finished {
            return Err("duplicate stream terminator");
        }
        let plain = self.open_frame(sealed, STREAM_ABORT, self.next_seq, 1)?;
        let abort: StreamAbortPayload = serde_json::from_slice(&plain)
            .map_err(|_| "authenticated encrypted_abort payload is not valid JSON")?;
        if abort.chunk_count != self.next_seq {
            return Err("encrypted_abort chunk_count does not match received chunks");
        }
        self.finished = true;
        let err = abort.error;
        let message = err
            .as_ref()
            .and_then(|e| e.message.as_deref())
            .filter(|m| !m.is_empty())
            .unwrap_or("stream aborted by model enclave")
            .to_owned();
        Ok(StreamAbort {
            chunk_count: abort.chunk_count,
            message,
            error_type: err.as_ref().and_then(|e| e.error_type.clone()),
            code: err.and_then(|e| e.code),
        })
    }

    fn open_frame(
        &mut self,
        sealed: &str,
        frame_kind: u8,
        chunk_seq: u64,
        is_final: u8,
    ) -> Result<Vec<u8>, &'static str> {
        let wire = hex::decode(sealed).map_err(|_| "invalid hex in v4 stream frame")?;
        let (salt_slice, body) = wire
            .split_at_checked(16)
            .ok_or("truncated v4 stream frame")?;
        let salt: [u8; 16] = salt_slice
            .try_into()
            .map_err(|_| "truncated v4 stream salt")?;
        let (nonce_slice, ciphertext) = body
            .split_at_checked(24)
            .ok_or("truncated v4 stream nonce")?;
        let nonce: [u8; 24] = nonce_slice
            .try_into()
            .map_err(|_| "truncated v4 stream nonce")?;

        if let Some(expected_salt) = self.response_salt {
            if salt != expected_salt {
                return Err("v4 stream response_salt changed mid-stream");
            }
        }
        let aad = self
            .key
            .response_aad(&salt, STREAMING, frame_kind, chunk_seq, is_final);
        let frame = if let Some(ref c) = self.cached_cipher {
            c.decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| "v4 stream frame failed AEAD authentication")?
        } else {
            let info = self.key.key_info();
            let c = cipher(&self.key.shared, Some(&salt), &info)
                .ok_or("could not derive v4 stream response key")?;
            let decrypted = c
                .decrypt(
                    &XNonce::from(nonce),
                    Payload {
                        msg: ciphertext,
                        aad: &aad,
                    },
                )
                .map_err(|_| "v4 stream frame failed AEAD authentication")?;
            self.response_salt = Some(salt);
            self.cached_cipher = Some(c);
            decrypted
        };
        unpad_response_frame(&frame).ok_or("v4 stream frame failed Padme padding validation")
    }
}

fn unpad_response_frame(frame: &[u8]) -> Option<Vec<u8>> {
    let inner_len = u32::from_be_bytes(frame.get(..RESPONSE_HEADER_LEN)?.try_into().ok()?);
    let payload_end = RESPONSE_HEADER_LEN.checked_add(inner_len as usize)?;
    if frame.len() != padded_len(payload_end, RESPONSE_BLOCK)?
        || frame.get(payload_end..)?.iter().any(|&b| b != 0)
    {
        return None;
    }
    Some(frame.get(RESPONSE_HEADER_LEN..payload_end)?.to_vec())
}

fn cipher(shared: &MontgomeryPoint, salt: Option<&[u8]>, info: &[u8]) -> Option<XChaCha20Poly1305> {
    let mut key = Key::default();
    Hkdf::<Sha256>::new(salt, shared.as_bytes())
        .expand(info, &mut key)
        .ok()?;
    Some(XChaCha20Poly1305::new(&key))
}

fn padded_len(len: usize, block: usize) -> Option<usize> {
    let exp = len.checked_ilog2()?;
    let padme_block = 1usize << (exp - (u32::BITS - exp.leading_zeros()));
    len.checked_next_multiple_of(block.max(padme_block))
}
