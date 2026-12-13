//! Shared bounded HTTP, `Retry-After` parsing, and race-free per-request
//! cancellation primitives for Cloak Work providers (`regents_work`, `yukon`).

use chrono::Utc;
use reqwest::header::HeaderMap;
use std::{
    collections::HashMap,
    sync::{Mutex, atomic::{AtomicU64, Ordering}},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

const MAX_TOMBSTONES: usize = 64;
const TOMBSTONE_TTL: Duration = Duration::from_secs(30);
pub const MAX_RETRY_AFTER_SECS: u64 = 3600;

enum CancelSlot { Active(u64, oneshot::Sender<()>), Tombstone(Instant) }

pub(crate) struct InFlightRegistry {
    slots: Mutex<HashMap<String, CancelSlot>>,
    next_token: AtomicU64,
}

pub(crate) struct CancelGuard<'a> { registry: &'a InFlightRegistry, key: String, token: u64 }

impl Drop for CancelGuard<'_> {
    fn drop(&mut self) {
        let mut g = self.registry.slots.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(g.get(&self.key), Some(CancelSlot::Active(t, _)) if *t == self.token) {
            g.remove(&self.key);
        }
    }
}

impl InFlightRegistry {
    pub(crate) fn new() -> Self { Self { slots: Mutex::new(HashMap::new()), next_token: AtomicU64::new(1) } }

    pub(crate) fn valid_key(id: &str) -> Option<&str> {
        let k = id.trim();
        (!k.is_empty() && k.len() <= 128).then_some(k)
    }

    fn prune(g: &mut HashMap<String, CancelSlot>, now: Instant) {
        g.retain(|_, v| !matches!(v, CancelSlot::Tombstone(ts) if now.saturating_duration_since(*ts) > TOMBSTONE_TTL));
    }

    pub(crate) fn cancel(&self, id: &str) {
        let Some(key) = Self::valid_key(id) else { return };
        let mut g = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(CancelSlot::Active(_, tx)) = g.remove(key) {
            let _ = tx.send(());
            return;
        }
        let now = Instant::now();
        Self::prune(&mut g, now);
        let (mut count, mut oldest): (usize, Option<(String, Instant)>) = (0, None);
        for (k, v) in g.iter() {
            if let CancelSlot::Tombstone(ts) = v {
                count += 1;
                if oldest.as_ref().is_none_or(|(_, old)| ts < old) { oldest = Some((k.clone(), *ts)) }
            }
        }
        if count >= MAX_TOMBSTONES
            && let Some((k, _)) = oldest
        {
            g.remove(&k);
        }
        g.insert(key.to_owned(), CancelSlot::Tombstone(now));
    }

    pub(crate) fn register(
        &self, request_id: Option<&str>, canceled_msg: &'static str, in_progress_msg: &'static str,
    ) -> Result<(oneshot::Receiver<()>, CancelGuard<'_>), &'static str> {
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let key = request_id.and_then(Self::valid_key).map(ToOwned::to_owned).unwrap_or_else(|| format!("anon-{token}"));
        let mut g = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        Self::prune(&mut g, Instant::now());
        match g.get(&key) {
            Some(CancelSlot::Tombstone(_)) => {
                g.remove(&key);
                return Err(canceled_msg);
            }
            Some(CancelSlot::Active(_, _)) => return Err(in_progress_msg),
            None => {}
        }
        let (tx, rx) = oneshot::channel();
        g.insert(key.clone(), CancelSlot::Active(token, tx));
        Ok((rx, CancelGuard { registry: self, key, token }))
    }
}

/// Parses HTTP `Retry-After` (integer seconds or GMT RFC-2822 date) clamped to `1..=3600`s.
pub fn parse_retry_after_seconds(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return None }
    let parsed = trimmed.parse::<u64>().ok().or_else(|| {
        let delta = chrono::DateTime::parse_from_rfc2822(trimmed).ok()?.signed_duration_since(Utc::now()).num_seconds();
        (delta > 0).then_some(delta as u64)
    })?;
    Some(parsed.clamp(1, MAX_RETRY_AFTER_SECS))
}

pub(crate) fn retry_after_seconds(headers: &HeaderMap) -> Option<u64> {
    headers.get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(parse_retry_after_seconds)
}

pub(crate) fn rate_limit_message(headers: &HeaderMap, suffix: &str) -> String {
    match retry_after_seconds(headers) {
        Some(s) if s >= 60 && s % 60 == 0 => format!("Too many requests. Wait {} {} before {suffix}.", s / 60, if s == 60 { "minute" } else { "minutes" }),
        Some(s) => format!("Too many requests. Wait {s} {} before {suffix}.", if s == 1 { "second" } else { "seconds" }),
        None => format!("Too many requests. Wait before {suffix}."),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoundedReadError { Oversized, Transport }

pub(crate) async fn read_bounded_bytes(response: &mut reqwest::Response, limit: usize) -> Result<Vec<u8>, BoundedReadError> {
    if response.content_length().is_some_and(|n| n > limit as u64) { return Err(BoundedReadError::Oversized) }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| BoundedReadError::Transport)? {
        if bytes.len().saturating_add(chunk.len()) > limit { return Err(BoundedReadError::Oversized) }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
