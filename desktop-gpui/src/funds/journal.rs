use super::*;
use crate::library::Archive;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

/// Each review is a snapshot. A receipt can add evidence about an earlier event
/// but cannot replace it or cause the original request to run again.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Outcome {
    #[default]
    Draft,
    Snapshot,
    Unknown,
    Pending,
    Cancelled,
    ReportedSuccess,
    ReportedFailure,
    Refunded,
    Expired,
    Attention,
}
impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Draft => "Local draft",
            Self::Snapshot => "Snapshot",
            Self::Unknown => "Outcome unknown",
            Self::Pending => "Pending in file",
            Self::Cancelled => "Cancelled in file",
            Self::ReportedSuccess => "Success in file",
            Self::ReportedFailure => "Failure in file",
            Self::Refunded => "Refund in file",
            Self::Expired => "Expired in file",
            Self::Attention => "Check details",
        }
    }

    pub fn imported(status: &str) -> Self {
        match status.trim().to_ascii_lowercase().as_str() {
            "confirmed" | "success" | "succeeded" | "completed" | "confirmed_on_chain" | "ragequit_confirmed" => {
                Self::ReportedSuccess
            }
            "failure" | "failed" | "reverted" | "deposit_reverted" | "ragequit_reverted" | "reverted_on_chain" => {
                Self::ReportedFailure
            }
            "cancelled" | "canceled" | "rejected" | "denied" => Self::Cancelled,
            "refund" | "refunded" => Self::Refunded,
            "pending"
            | "submitted"
            | "broadcast"
            | "inflight"
            | "in_flight"
            | "in_flight_submitted"
            | "ragequit_in_flight" => Self::Pending,
            "poistandby" | "poi_standby" | "deposit_asp_screening_pending" | "asp_screening_pending" => Self::Attention,
            "expired_not_spent" => Self::Expired,
            _ => Self::Unknown,
        }
    }

    pub(super) fn terminal(self) -> bool {
        matches!(self, Self::ReportedSuccess | Self::ReportedFailure | Self::Cancelled | Self::Refunded | Self::Expired)
    }

    pub fn open(self) -> bool {
        matches!(self, Self::Pending | Self::Unknown | Self::Attention)
    }
}

const STATUS_CONFLICT: &str = "Files report different outcomes for the same reference.";
const BRIDGE_CONFLICT: &str = "Bridge files give different routes or input amounts for this request.";
const LEG_CONFLICT: &str = "Bridge files give different transaction IDs for the same network.";

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Bridge {
    from: u64,
    to: u64,
    input: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Review {
    pub page: String,
    pub title: String,
    pub context: String,
    pub outcome: Outcome,
    pub lines: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<pools::SavedAmount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<swaps::Quote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<funding::Plan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<recovery::Check>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<runtime::Pack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<read::Receipt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_code: Vec<status::Difference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legs: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bridge: Option<Bridge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub counts: Vec<(String, u64, u64)>,
    pub notes: Vec<String>,
    pub valid_until: Option<i64>,
    pub reference: Option<String>,
    pub observed: Option<i64>,
}

impl Review {
    pub fn new(page: &str, title: impl Into<String>, context: impl Into<String>) -> Self {
        Self {
            page: page.into(),
            title: title.into(),
            context: context.into(),
            outcome: Outcome::Draft,
            lines: vec![],
            draft: None,
            quote: None,
            plan: None,
            check: None,
            pack: None,
            receipt: None,
            changed_code: vec![],
            legs: vec![],
            bridge: None,
            counts: vec![],
            notes: vec![],
            valid_until: None,
            reference: None,
            observed: None,
        }
    }

    pub fn line(&mut self, name: impl Into<String>, value: impl ToString) {
        self.lines.push((name.into(), value.to_string()));
    }

    pub fn disagreement(&self, other: &Self) -> Option<&'static str> {
        if self.reference.is_none() || self.reference != other.reference {
            return None;
        }
        if self.outcome != other.outcome && self.outcome.terminal() && other.outcome.terminal() {
            return Some(STATUS_CONFLICT);
        }
        if let (Some(a), Some(b)) = (&self.bridge, &other.bridge)
            && a != b
        {
            return Some(BRIDGE_CONFLICT);
        }
        if self.legs.iter().any(|(name, key)| other.legs.iter().any(|(network, id)| name == network && key != id)) {
            return Some(LEG_CONFLICT);
        }
        self.receipt.as_ref()?.disagreement(other.receipt.as_ref()?)
    }

    pub fn bridge(&mut self, id: &str, from: u64, to: u64, input: String) {
        self.reference = Some(format!("bridge/{}", id.to_ascii_lowercase()));
        self.bridge = Some(Bridge { from, to, input });
        self.line("Request ID", id);
    }

    pub fn note(&mut self, value: impl Into<String>) {
        self.notes.push(value.into());
    }
    pub fn mark(&mut self, chain: u64, hash: &str) {
        self.reference = Some(format!("{chain}/{hash}"));
        self.line("Transaction ID", hash);
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    pub id: String,
    pub when: DateTime<Utc>,
    pub review: Review,
    pub source: Option<String>,
    #[serde(default)]
    pub linked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noted: Option<DateTime<Utc>>,
}

pub(super) type Items = Vec<Arc<Entry>>;

pub(super) fn digest(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

impl Entry {
    pub fn prepare(review: Review, source: Option<String>) -> Arc<Self> {
        // Only the fields displayed in the preview enter the encrypted notebook.
        // Ignore file name, path and import time when comparing equivalent reviews.
        let id = digest(&serde_json::to_vec(&(&review, &source)).expect("only serializable fields"));
        Arc::new(Self { id, when: Utc::now(), review, source, linked: None, noted: None })
    }

    pub fn tab(&self) -> String {
        Area::Private.at(&self.review.page).tab().map_or("Private Funds", |t| t.title).into()
    }

    pub fn date(&self) -> String {
        self.review.observed.map_or_else(|| local_date(self.when), timestamp)
    }

    pub fn matches(&self, term: &str) -> bool {
        let item = &self.review;
        term.is_empty()
            || [&item.context, &item.title, item.outcome.label(), &self.tab(), &self.id, &self.date()]
                .iter()
                .any(|s| s.to_lowercase().contains(term))
            || item.lines.iter().any(|(k, v)| k.to_lowercase().contains(term) || v.to_lowercase().contains(term))
    }
}

#[derive(Default)]
pub(super) struct References {
    by_id: HashMap<String, usize>,
    by_reference: HashMap<String, Vec<usize>>,
    conflicts: HashMap<String, &'static str>,
    terminal: HashMap<String, usize>,
}

impl References {
    fn new(rows: &Items) -> Self {
        let mut refs = Self::default();
        let mut finished = HashMap::new();
        let mut receipts = HashMap::<&str, read::Receipt>::new();
        let mut bridges = HashMap::new();
        let mut legs = HashMap::new();
        for (i, e) in rows.iter().enumerate() {
            refs.by_id.insert(e.id.clone(), i);
            if let Some(key) = &e.review.reference {
                refs.by_reference.entry(key.clone()).or_default().push(i);
                if let Some(next) = &e.review.receipt {
                    let previous = receipts.entry(key).or_insert_with(|| next.clone());
                    if let Some(reason) = previous.disagreement(next) {
                        refs.conflicts.insert(key.clone(), reason);
                    }
                    previous.fill(next);
                }
                if let Some(current) = &e.review.bridge
                    && bridges.insert(key, current).is_some_and(|other| other != current)
                {
                    refs.conflicts.insert(key.clone(), BRIDGE_CONFLICT);
                }
                for (network, tx) in &e.review.legs {
                    if legs.insert((key, network), tx).is_some_and(|other| other != tx) {
                        refs.conflicts.insert(key.clone(), LEG_CONFLICT);
                    }
                }
                let status = e.review.outcome;
                if status.terminal() && e.source.is_some() {
                    refs.terminal.entry(key.clone()).or_insert(i);
                }
                if status.terminal() && finished.insert(key, status).is_some_and(|s| s != status) {
                    refs.conflicts.insert(key.clone(), STATUS_CONFLICT);
                }
            }
        }
        refs
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FileState {
    Opening,
    Ready,
    Saving,
    Locked,
}

pub struct Records {
    pub(super) rows: Items,
    pub(super) state: FileState,
    pub(super) message: Option<String>,
    refs: References,
}

const SECTION: &str = "funds";
const BOOK: &str = "reviews-v1";

impl Records {
    pub fn open(archive: &Archive, cx: &mut Context<Desk>) -> Self {
        let rx = archive.run(|db| -> anyhow::Result<Items> {
            if db.ids(SECTION)?.iter().any(|id| id == BOOK) { db.read(SECTION, BOOK) } else { Ok(vec![]) }
        });
        cx.spawn(async move |weak, cx| {
            let result = rx.recv().await;
            let _ = weak.update(cx, |d, cx| {
                match result {
                    Ok(Ok(rows)) => d.funds.replace(rows),
                    _ => d.funds.state = FileState::Locked,
                }
                cx.notify();
            });
        })
        .detach();
        Self { rows: vec![], state: FileState::Opening, message: None, refs: References::default() }
    }

    fn replace(&mut self, rows: Items) {
        self.refs = References::new(&rows);
        self.rows = rows;
        self.state = FileState::Ready;
    }

    pub(super) fn get(&self, id: &str) -> Option<&Arc<Entry>> {
        self.refs.by_id.get(id).map(|i| &self.rows[*i])
    }

    pub(super) fn latest(&self, key: &str) -> Option<&Arc<Entry>> {
        self.refs.by_reference.get(key)?.first().map(|i| &self.rows[*i])
    }

    pub(super) fn related<'a>(&'a self, e: &'a Entry) -> impl Iterator<Item = &'a Arc<Entry>> {
        e.review
            .reference
            .as_ref()
            .and_then(|k| self.refs.by_reference.get(k))
            .into_iter()
            .flatten()
            .map(|i| &self.rows[*i])
            .filter(|r| r.id != e.id)
    }

    pub(super) fn conflict_reason(&self, e: &Entry) -> Option<&'static str> {
        let key = e.review.reference.as_ref()?;
        if let Some(&reason) = self.refs.conflicts.get(key) {
            return Some(reason);
        }
        if self.get(&e.id).is_some() {
            return None;
        }
        self.related(e).find_map(|other| e.review.disagreement(&other.review))
    }

    pub(super) fn conflict(&self, e: &Entry) -> bool {
        self.conflict_reason(e).is_some()
    }

    pub(super) fn leg_receipt(&self, reference: &str) -> Option<&Arc<Entry>> {
        self.refs.by_reference.get(reference)?.iter().map(|&i| &self.rows[i]).find(|r| r.review.receipt.is_some())
    }

    pub(super) fn receipt_for(&self, e: &Entry) -> Option<&Arc<Entry>> {
        if !matches!(e.review.outcome, Outcome::Pending | Outcome::Unknown) || self.conflict(e) {
            return None;
        }
        let key = e.review.reference.as_ref()?;
        let result = match &e.linked {
            Some(id) => self.get(id)?,
            None => &self.rows[*self.refs.terminal.get(key)?],
        };
        (result.review.reference == e.review.reference && result.source.is_some() && result.review.outcome.terminal())
            .then_some(result)
    }

    pub(super) fn filed(&self, e: &Entry) -> bool {
        e.noted.is_some() || e.linked.is_some() && self.receipt_for(e).is_some()
    }

    pub(super) fn historical(&self, e: &Entry) -> bool {
        e.review.check.is_some()
            && e.review.reference.as_ref().and_then(|key| self.latest(key)).is_some_and(|last| last.id != e.id)
    }

    pub(super) fn needs_review(&self, e: &Entry) -> bool {
        if self.historical(e) {
            return false;
        }
        self.conflict(e) || (e.review.outcome.open() && !self.filed(e))
    }
}

impl Desk {
    pub(super) fn save_reviews(&mut self, new: &Items, cx: &mut Context<Self>) {
        let mut changes = new.iter().filter(|r| self.funds.get(&r.id).is_none()).cloned().collect::<Items>();
        if changes.is_empty() {
            return;
        }
        let now = Utc::now();
        for entry in &mut changes {
            Arc::make_mut(entry).when = now;
        }
        changes.extend(self.funds.rows.iter().cloned());
        self.write_reviews(changes, cx);
    }

    pub(super) fn note_review(&mut self, id: &str, read: bool, cx: &mut Context<Self>) {
        let Some(&i) = self.funds.refs.by_id.get(id) else {
            return;
        };
        let mut rows = self.funds.rows.clone();
        Arc::make_mut(&mut rows[i]).noted = read.then(Utc::now);
        self.write_reviews(rows, cx);
    }

    pub(super) fn forget_review(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut next = self.funds.rows.iter().filter(|e| e.id != id).cloned().collect::<Items>();
        for row in &mut next {
            if row.linked.as_deref() == Some(id) {
                Arc::make_mut(row).linked = None;
            }
        }
        self.write_reviews(next, cx);
    }

    pub(super) fn link_review(&mut self, id: &str, receipt: Option<String>, cx: &mut Context<Self>) {
        let Some(&index) = self.funds.refs.by_id.get(id) else {
            return;
        };
        let mut rows = self.funds.rows.clone();
        let current = &rows[index];
        if let Some(chosen) = &receipt
            && self.funds.receipt_for(current).is_none_or(|r| &r.id != chosen)
        {
            return;
        }
        Arc::make_mut(&mut rows[index]).linked = receipt;
        self.write_reviews(rows, cx);
    }

    fn write_reviews(&mut self, rows: Items, cx: &mut Context<Self>) {
        let records = &mut self.funds;
        if records.state != FileState::Ready {
            return;
        }
        records.state = FileState::Saving;
        records.message = None;
        cx.notify();
        let rx = self.archive.run(move |db| db.write(SECTION, BOOK, &rows).map(|_| rows));
        cx.spawn(async move |weak, cx| {
            let result = rx.recv().await;
            let _ = weak.update(cx, |d, cx| {
                match result {
                    Ok(Ok(rows)) => {
                        d.funds.replace(rows);
                        d.funds.message = None;
                    }
                    _ => {
                        d.funds.state = FileState::Ready;
                        let message = "Couldn’t save. Check storage and the library key.";
                        d.funds.message = Some(message.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
