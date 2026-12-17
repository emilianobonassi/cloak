//! A dated, self-reported inventory. The only source of each status is an
//! explicit choice made here. No vault, backup, key or wallet is opened.
use super::{view::controls, *};
use gpui_kit::component::progress::Progress;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

struct Topic {
    key: &'static str,
    title: &'static str,
    description: &'static str,
}

const TOPICS: &[Topic] = &[
    Topic {
        key: "evm",
        title: "EVM wallets",
        description: "Your .cloakvault inventory for the EVM accounts you use. This page cannot tell which accounts a file contains.",
    },
    Topic {
        key: "privacy-pools",
        title: "Privacy Pools v2",
        description: "Pool recovery records and activity notes, including any interrupted changes.",
    },
    Topic {
        key: "railgun",
        title: "RAILGUN",
        description: "Recovery information for the RAILGUN account and any separate activity or viewing records.",
    },
    Topic { key: "zcash", title: "Zcash", description: "The separate Zcash recovery record and testnet sync history." },
    Topic {
        key: "ethereum",
        title: "PQAI Ethereum",
        description: "Devnet account records and any unfinished frame reviews.",
    },
    Topic { key: "aztec", title: "Aztec", description: "Testnet account records and any unresolved requests." },
    Topic { key: "tacit", title: "Tacit", description: "STARFISH archive references and migration bookmarks." },
    Topic {
        key: "seal",
        title: "SEAL",
        description: "Separate Sepolia records for off-chain quotes, memos and pending requests.",
    },
    Topic {
        key: "zama",
        title: "Zama",
        description: "Token access records, observer information and any unresolved requests.",
    },
    Topic {
        key: "cloud",
        title: "Cloud and bridges",
        description: "Usage receipts, open reservations and transfer journals. A receipt does not establish a balance.",
    },
    Topic {
        key: "work",
        title: "Work accounts",
        description: "Recovery records for Work and Taskmarket, including outstanding work items.",
    },
];

impl Topic {
    fn reference(&self) -> String {
        format!("inventory/{}", self.key)
    }
    fn current<'a>(&self, records: &'a Records) -> Option<&'a Arc<Entry>> {
        records.latest(&self.reference())
    }
    fn status(&self, records: &Records) -> String {
        self.current(records)
            .and_then(|entry| {
                entry.review.check.as_ref().map(|note| format!("{} · {}", note.mark.label(), entry.date()))
            })
            .unwrap_or_else(|| "No entry yet".into())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Mark {
    Copy,
    Reviewed,
    FollowUp,
    Unused,
}

impl Mark {
    fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy noted",
            Self::Reviewed => "Reviewed",
            Self::FollowUp => "Follow up",
            Self::Unused => "Not used",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Check {
    mark: Mark,
    prior: Option<String>,
}

impl Check {
    fn new(topic: &Topic, mark: Mark, records: &Records) -> Self {
        Self { mark, prior: topic.current(records).map(|e| e.id.clone()) }
    }

    pub fn changed(&self, record: &Entry, data: &Records) -> bool {
        data.get(&record.id).is_none()
            && record
                .review
                .reference
                .as_ref()
                .is_some_and(|key| data.latest(key).map(|e| &e.id) != self.prior.as_ref())
    }

    fn review(&self, topic: &Topic, records: &Records) -> Arc<Entry> {
        let mut r = Review::new("vaults", topic.title, format!("Recovery · {}", self.mark.label()));
        r.check = Some(self.clone());
        r.outcome = if self.mark == Mark::FollowUp { Outcome::Attention } else { Outcome::Snapshot };
        r.reference = Some(topic.reference());
        r.observed = Some(Utc::now().timestamp());
        r.line("Your entry", self.mark.label());
        r.line("Previous entry", topic.status(records));
        r.line("Scope", topic.description);
        r.note("This records your own assessment. Cloak did not inspect a backup or attempt a restore.");
        Entry::prepare(r, None)
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    active: usize,
    pending: BTreeMap<usize, Check>,
}

impl Recovery {
    pub fn select(&mut self, key: &str) {
        if let Some(i) = TOPICS.iter().position(|t| t.reference() == key) {
            self.active = i;
        }
    }

    pub fn sync(&mut self, records: &Records) {
        self.pending
            .retain(|i, check| TOPICS[*i].current(records).and_then(|r| r.review.check.as_ref()) != Some(check));
    }

    fn next_open(&self, records: &Records) -> Option<usize> {
        (1..=TOPICS.len()).map(|offset| (self.active + offset) % TOPICS.len()).find(|i| {
            !self.pending.contains_key(i) && TOPICS[*i].current(records).is_none_or(|e| records.needs_review(e))
        })
    }
}

impl Workspace {
    fn review_inventory(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let data = &self.desk.read(cx).funds;
        let mut entries = Vec::new();
        for (&i, check) in &mut self.funds.recovery.pending {
            let topic = &TOPICS[i];
            *check = Check::new(topic, check.mark, data);
            entries.push(check.review(topic, data));
        }
        if !entries.is_empty() {
            self.funds.row.update(cx, |row, cx| row.set_value("", w, cx));
            self.preview_funds(entries, cx);
        }
    }

    pub(super) fn recovery_page(&self, data: &Records, cx: &Context<Self>) -> Div {
        let form = &self.funds.recovery;
        let active = form.active;
        let topic = &TOPICS[active];
        let draft = form.pending.get(&active);
        let previous = topic.current(data);
        let saved = previous.and_then(|e| e.review.check.as_ref());
        let selected = draft.or(saved).map(|c| c.mark);
        let recorded = TOPICS.iter().filter(|topic| topic.current(data).is_some()).count();
        let available = matches!(data.state, FileState::Ready | FileState::Saving);
        let remaining = data.rows.iter().filter(|e| data.needs_review(e)).count();
        let mut summary=panel(cx).p_4().gap_2()
            .child(section(if available{format!("{recorded} of {} topics recorded",TOPICS.len())}else{"Your recovery inventory".into()}))
            .when(available,|v|v.child(Progress::new("recovery-count").value(recorded as f32*100./TOPICS.len() as f32)))
            .child(caption("Only your choices are recorded. Cloak doesn’t open backups or verify a restore. Keep all recovery words and keys out of these notes.",cx));
        if !available {
            return stack()
                .child(summary.child(caption("The inventory will appear when saved reviews are available.", cx)));
        }
        if remaining > 0 {
            summary = summary.child(
                controls(cx)
                    .child(
                        caption(
                            format!("{} across Private Funds.", count(remaining, "open question", "open questions")),
                            cx,
                        )
                        .min_w_0()
                        .when(self.narrow, |v| v.w_full()),
                    )
                    .child(
                        button("recovery-questions", "See activity")
                            .on_click(cx.listener(|s, _, w, cx| s.show_activity(Filter::Open, w, cx))),
                    ),
            );
        }
        let choose = |i: usize| {
            cx.listener(move |s, _, _, cx| {
                s.funds.recovery.active = i;
                s.funds.message = None;
                s.funds_top(cx);
            })
        };
        let mut pages = controls(cx)
            .child(
                tool("recovery-prev", Glyph::ChevronLeft, "Previous topic")
                    .disabled(active == 0)
                    .on_click(choose(active.saturating_sub(1))),
            )
            .child(caption(format!("{} of {}", active + 1, TOPICS.len()), cx))
            .child(
                tool("recovery-next", Glyph::ChevronRight, "Next topic")
                    .disabled(active + 1 == TOPICS.len())
                    .on_click(choose((active + 1).min(TOPICS.len() - 1))),
            );
        if let Some(i) = form.next_open(data).filter(|i| *i != active) {
            pages = pages.child(button("recovery-open", "Next open").ghost().on_click(choose(i)));
        }
        let mut statuses = controls(cx);
        for (n, mark) in [Mark::Copy, Mark::Reviewed, Mark::FollowUp, Mark::Unused].into_iter().enumerate() {
            statuses = statuses.child(
                button(("recovery-mark", n), mark.label())
                    .selected(selected == Some(mark))
                    .when(selected == Some(mark), |b| b.icon(Glyph::Check))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let check = Check::new(&TOPICS[active], mark, &s.desk.read(cx).funds);
                        s.funds.message = None;
                        s.funds.recovery.pending.insert(active, check);
                        cx.notify();
                    })),
            );
        }
        let mut form_panel = panel(cx)
            .p_4()
            .gap_2()
            .child(pages)
            .child(section(topic.title))
            .child(caption(topic.description, cx))
            .child(caption(
                if previous.is_some() {
                    format!("Saved · {}", topic.status(data))
                } else {
                    "No saved entry yet.".into()
                },
                cx,
            ))
            .child(statuses);
        if let Some(edit) = draft {
            form_panel = form_panel.child(
                controls(cx)
                    .child(
                        caption(format!("Unsaved · {}", edit.mark.label()), cx)
                            .min_w_0()
                            .when(self.narrow, |v| v.w_full()),
                    )
                    .child(button("recovery-undo", "Undo").ghost().on_click(cx.listener(move |s, _, _, cx| {
                        s.funds.message = None;
                        s.funds.recovery.pending.remove(&active);
                        cx.notify();
                    }))),
            );
        }
        if !form.pending.is_empty() {
            form_panel = form_panel.child(
                controls(cx).child(
                    button("recovery-review", format!("Review {}", number(form.pending.len())))
                        .accessibility_label("Review unsaved inventory entries")
                        .primary()
                        .disabled(data.state != FileState::Ready)
                        .on_click(cx.listener(|s, _, w, cx| s.review_inventory(w, cx))),
                ),
            );
        }
        let mut inventory = panel(cx);
        for (i, item) in TOPICS.iter().enumerate() {
            if i != 0 {
                inventory = inventory.child(divider(cx));
            }
            let detail =
                form.pending.get(&i).map_or_else(|| item.status(data), |d| format!("Unsaved · {}", d.mark.label()));
            inventory = inventory.child(row(
                item.title,
                detail,
                button(("recovery-topic", i), "Open")
                    .selected(i == active)
                    .accessibility_label(format!("Review {}", item.title))
                    .on_click(choose(i)),
                self.narrow,
                cx,
            ));
        }
        stack().child(summary).child(form_panel).child(section("All topics")).child(inventory)
    }
}
