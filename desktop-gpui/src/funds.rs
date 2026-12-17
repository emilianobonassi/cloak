//! Local reviews and explicit public network checks. No wallet, signing,
//! authorization or submission path belongs to a review.
use crate::{Area, Desk, Workspace, ui::*};
use chrono::{DateTime, Local, Utc};
use serde_json::Value;
use std::sync::Arc;

mod funding;
mod journal;
mod labs;
mod pools;
mod read;
mod recovery;
mod runtime;
mod signer;
mod status;
mod swaps;
mod view;
mod zk_money;
pub use journal::Records;
use journal::*;

type Read<T> = Result<T, &'static str>;

fn local_date(when: DateTime<Utc>) -> String {
    when.with_timezone(&Local).format("%b %-d, %Y · %H:%M").to_string()
}
fn timestamp(unix: i64) -> String {
    DateTime::from_timestamp(unix, 0).filter(|_| unix > 0).map_or_else(|| "Time unavailable".into(), local_date)
}

#[derive(Clone)]
enum FileKind {
    Activity,
    Swap,
    Funding,
    Signer,
    Pool(pools::Protocol),
    Lab(labs::Lab),
    Receipt(String),
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Filter {
    #[default]
    All,
    Open,
    Drafts,
    Imports,
}

#[derive(Default)]
enum Sheet {
    #[default]
    Closed,
    Busy {
        label: &'static str,
        _read: Task<()>,
        live: Option<status::InFlight>,
        back: Option<(Items, usize)>,
    },
    Review(Items, usize),
    Remove,
}

#[derive(Clone, Copy)]
enum Problem {
    Page(&'static str),
    Field(&'static str),
}

pub struct Funds {
    search: Entity<InputState>,
    network_search: std::collections::HashMap<&'static str, Entity<InputState>>,
    row: Entity<InputState>,
    filter: Filter,
    activity_scroll: UniformListScrollHandle,
    sheet: Sheet,
    message: Option<Problem>,
    hidden: bool,
    profile: Option<(cloak_core::SecurityProfile, bool)>,
    details: bool,
    code_index: usize,
    tracking: bool,
    chain: u64,
    transaction: Entity<InputState>,
    worksheets: pools::Worksheets,
    swaps: swaps::Swaps,
    funding: funding::Funding,
    calculator: signer::Calculator,
    recovery: recovery::Recovery,
    lookup: std::collections::HashMap<labs::Lab, Entity<InputState>>,
}

impl Funds {
    pub fn new(w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let search = watch(filter_field("Network, asset or ID", w, cx),cx);
        let transaction = input("Public transaction ID", w, cx);
        cx.subscribe_in(&transaction, w, |s, field, event, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && s.route==Area::Private.at("activity")
                && s.funds.tracking && !s.funds.hidden && matches!(s.funds.sheet,Sheet::Closed)
                && !field.read(cx).value().trim().is_empty()
            {
                s.track_transaction(cx);
                if matches!(s.funds.sheet,Sheet::Review(..)){w.focus(&s.focus,cx);}
            }
        }).detach();
        let row = input("Row",w,cx);
        cx.subscribe_in(&row,w,|s,_,event,w,cx|{
            if matches!(event,InputEvent::PressEnter{..}) && !s.funds.hidden
                && let Some(at)=s.funds.chosen_row(cx)
            {
                s.select_review(at,w,cx);
            }
        }).detach();
        let lookup = [
            (labs::Lab::Aztec, "Aztec testnet name or public request"),
            (labs::Lab::Seal, "SEAL_…"),
            (labs::Lab::Tacit, "Contract name or address"),
        ]
        .into_iter()
        .map(|(app, hint)| {
            let field = input(hint, w, cx);
            cx.subscribe_in(&field, w, move |s, _, e, w, cx| {
                if matches!(e, InputEvent::PressEnter { .. })
                    && matches!(s.funds.sheet, Sheet::Closed)
                    && !s.funds.hidden
                    && s.route.area == Area::Private
                    && labs::Lab::from_page(&s.route.key) == Some(app)
                {
                    s.check_public_value(app, w, cx);
                }
            })
            .detach();
            (app, field)
        })
        .collect();
        Self {
            lookup,
            search,
            recovery: Default::default(),
            calculator: signer::Calculator::new(w, cx),
            funding: funding::Funding::new(w, cx),
            swaps: swaps::Swaps::new(w, cx),
            network_search: Area::Private
                .tabs()
                .iter()
                .filter(|t| !matches!(t.key, "activity" | "overview"))
                .map(|t| (t.key, watch(filter_field("Filter saved reviews", w, cx),cx)))
                .collect(),
            row,
            filter: Filter::All,
            activity_scroll: UniformListScrollHandle::new(),
            sheet: Sheet::Closed,
            message: None,
            hidden: false,
            worksheets: Default::default(),
            profile: None,
            details: false,
            code_index: 0,
            tracking: false,
            chain: 1,
            transaction,
        }
    }
    fn chosen_row(&self, cx:&App)->Option<usize> {
        let Sheet::Review(rows,_)=&self.sheet else {return None};
        self.row.read(cx).value().trim().parse::<usize>().ok()?.checked_sub(1).filter(|&i|i<rows.len())
    }

    fn reset_record(&mut self) {
        self.swaps.other=0;
        self.message=None;
        self.details=false;
        self.code_index=0;
    }

    fn input_error(&self) -> Option<&'static str> {
        match self.message {
            Some(Problem::Field(message)) => Some(message),
            _ => None,
        }
    }

    fn close_read(&mut self) {
        if let Sheet::Busy { back: Some((items, at)), .. } = std::mem::take(&mut self.sheet) {
            self.sheet = Sheet::Review(items, at);
        }
    }

    pub fn stop(&mut self) {
        self.sheet = Sheet::Closed;
        self.funding.choosing = false;
        self.reset_record();
    }
}

fn input(hint: &'static str, w: &mut Window, cx: &mut Context<Workspace>) -> Entity<InputState> {
    watch(cx.new(|cx| InputState::new(w, cx).placeholder(hint)),cx)
}
fn watch(field:Entity<InputState>,cx:&mut Context<Workspace>)->Entity<InputState>{
    cx.subscribe(&field, |s, field, e, cx| {
        if matches!(e, InputEvent::Change) {
            if field == s.funds.search { s.funds.activity_scroll = UniformListScrollHandle::new(); }
            s.funds.message = None;
            cx.notify();
        }
    })
    .detach();
    field
}

impl Workspace {
    fn fund_inputs(&self,fields:&[(&'static str,SharedString,&Entity<InputState>)],cx:&App)->Div {
        columns(self.narrow,cx,fields.iter().map(|(id,label,field)|{
            let label=label.clone();
            v_flex().min_w_0().gap_1().child(caption(label.clone(),cx))
                .child(text_field(field).small().id(*id).aria_label(label))
        })).gap_2()
    }

    fn draft_actions(&self,(review,title,clear):(&'static str,&'static str,&'static str),
        fields:&[(&'static str,SharedString,&Entity<InputState>)],valid:bool,
        read:impl Fn(&Self,&App)->Read<Review>+'static,cx:&Context<Self>)->Div {
        let inputs=fields.iter().map(|(_,_,field)|(*field).clone()).collect::<Vec<_>>();
        let preview=button(review,title).primary().disabled(!valid).on_click(cx.listener(move|s,_,w,cx|{
            let result=read(s,cx);
            w.focus(&s.focus,cx);
            s.review_funds(result,cx);
        }));
        let reset=button(clear,"Clear").ghost().on_click(cx.listener(move|s,_,w,cx|{
            for field in &inputs{field.update(cx,|f,cx|f.set_value("",w,cx));}
            if let Some(first)=inputs.first(){first.update(cx,|f,cx|f.focus(w,cx));}
            s.funds.message=None;
            cx.notify();
        }));
        view::controls(cx).child(preview).child(reset)
    }

    fn funds_import(&self,id:&'static str,title:&'static str,note:&'static str,kind:FileKind,cx:&Context<Self>)->Div {
        let primary=!matches!(kind,FileKind::Funding|FileKind::Lab(labs::Lab::Aztec));
        let open=button(id,"Open JSON…").when(primary,|b|b.primary())
            .on_click(cx.listener(move|s,_,w,cx|s.choose_funds(kind.clone(),w,cx)));
        panel(cx).child(row(title,note,open,self.narrow,cx))
    }

    pub fn sync_funds(&mut self, cx: &App) {
        let desk = self.desk.read(cx);
        let prefs = &desk.prefs;
        let profile = (prefs.effective(), prefs.offline);
        let changed = self.funds.profile.replace(profile).is_some_and(|before| before != profile);
        let disconnected = matches!(&self.funds.sheet,Sheet::Busy{live:Some(job),..} if !job.current(desk));
        if changed || disconnected {
            self.funds.stop();
            if disconnected {
                self.scroll.set_offset(point(px(0.), px(0.)));
                self.funds.message = Some(Problem::Page(status::INTERRUPTED));
            }
        }
        if desk.funds.state == FileState::Ready {
            self.funds.recovery.sync(&desk.funds);
            if matches!(self.funds.sheet,Sheet::Remove)
                && self.route.detail.as_deref().and_then(|key|desk.funds.get(key)).is_none()
            {
                self.funds.stop();
            }
            if let Sheet::Review(entries, _) = &self.funds.sheet
                && entries.first().is_some_and(|e| e.review.check.is_some())
                && entries.iter().any(|e| e.review.check.as_ref().is_some_and(|check| check.changed(e, &desk.funds)))
            {
                self.funds.stop();
                self.scroll.set_offset(point(px(0.), px(0.)));
                self.funds.message =
                    Some(Problem::Page("A recovery entry changed in another view. Review your selections again."));
            }
        }
    }

    pub fn exit_funds_sheet(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.funds.hidden { return; }
        let keep_position=matches!(self.funds.sheet,Sheet::Remove);
        match self.funds.sheet {
            Sheet::Busy{..} => self.funds.close_read(),
            Sheet::Closed => return,
            Sheet::Remove|Sheet::Review(..) => self.funds.stop(),
        }
        w.focus(&self.focus,cx);
        if keep_position { cx.notify(); } else { self.funds_top(cx); }
    }

    fn funds_top(&mut self, cx: &mut Context<Self>) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn review_funds(&mut self, result: Read<Review>, cx: &mut Context<Self>) {
        match result {
            Ok(record) => self.preview_funds(vec![Entry::prepare(record, None)], cx),
            Err(message) => {
                self.funds.message = Some(Problem::Page(message));
                self.funds_top(cx);
            }
        }
    }

    fn review_field(&mut self, result: Read<Review>, cx: &mut Context<Self>) {
        match result {
            Ok(review) => self.review_funds(Ok(review), cx),
            Err(message) => {
                self.funds.message = Some(Problem::Field(message));
                cx.notify();
            }
        }
    }

    fn select_review(&mut self,index:usize,w:&mut Window,cx:&mut Context<Self>) {
        if let Sheet::Review(rows,at)=&mut self.funds.sheet {
            *at=index.min(rows.len()-1);
            self.funds.reset_record();
            self.funds.row.update(cx,|f,cx|f.set_value("",w,cx));
            w.focus(&self.focus,cx);
            cx.notify();
        }
    }

    fn preview_funds(&mut self, rows: Items, cx: &mut Context<Self>) {
        self.funds.sheet = Sheet::Review(rows, 0);
        self.funds.reset_record();
        self.funds_top(cx);
    }

    fn choose_funds(&mut self, kind: FileKind, w: &mut Window, cx: &mut Context<Self>) {
        let prompt =
            if matches!(kind, FileKind::Activity) { "Open public JSON or redacted CSV" } else { "Open public JSON" };
        self.inspect_funds(Some(prompt), "Opening a public file…", w, cx, move |path, _| {
            read::inspect(path.as_deref().ok_or("Choose a public file.")?, kind)
        })
    }

    fn inspect_funds(
        &mut self,
        prompt: Option<&'static str>,
        label: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
        inspect: impl FnOnce(Option<std::path::PathBuf>, std::sync::Weak<()>) -> Read<Items> + Send + 'static,
    ) {
        self.funds.row.update(cx, |r, cx| r.set_value("", w, cx));
        let picker = prompt.map(|text| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(text.into()),
            })
        });
        self.funds.message = None;
        let back = match std::mem::take(&mut self.funds.sheet) {
            Sheet::Review(items, at) => Some((items, at)),
            _ => None,
        };
        self.funds.sheet = Sheet::Busy {
            label,
            live: None,
            back,
            _read: cx.spawn_in(w, async move |weak, cx| {
                let result = async {
                    let path = if let Some(picker) = picker {
                        let Some(path) = picker
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .ok_or("Couldn’t open the file picker. Try again.")?
                            .and_then(|mut paths| paths.pop())
                        else {
                            return Ok(None);
                        };
                        Some(path)
                    } else {
                        None
                    };
                    // Dropping this sheet releases interest even if the disk read is in progress.
                    let active = Arc::new(());
                    let link = Arc::downgrade(&active);
                    let rows = smol::unblock(move || inspect(path, link)).await?;
                    drop(active);
                    Ok(Some(rows))
                }
                .await;
                let _ = weak.update_in(cx, |s, _, cx| {
                    s.funds.close_read();
                    match result {
                        Ok(Some(mut rows)) => {
                            if let Sheet::Review(items, at) = &mut s.funds.sheet {
                                if let Some(existing) = items.iter().position(|e| e.id == rows[0].id) {
                                    *at = existing;
                                } else {
                                    *at = items.len();
                                    items.append(&mut rows);
                                }
                                s.funds.reset_record();
                                s.funds_top(cx);
                            } else {
                                s.preview_funds(rows, cx);
                            }
                        }
                        Ok(None) => cx.notify(),
                        Err(message) => {
                            s.funds.message = Some(Problem::Page(message));
                            s.funds_top(cx);
                        }
                    }
                });
            }),
        };
        self.funds_top(cx);
    }

    fn track_transaction(&mut self, cx: &mut Context<Self>) {
        let id = self.funds.chain;
        let raw = Value::String(self.funds.transaction.read(cx).value().trim().into());
        let result = read::hash(&raw).map(|hash| {
            let mut r = Review::new("activity", "Transaction follow-up", read::network(id));
            r.mark(id, &hash);
            r.line("Network", read::network(id));
            r.outcome = Outcome::Unknown;
            r.note("Open a receipt to compare the network and ID offline.");
            r
        });
        self.review_field(result, cx);
    }

    fn show_activity(&mut self, filter: Filter, w: &mut Window, cx: &mut Context<Self>) {
        self.funds.filter = filter;
        self.funds.activity_scroll = UniformListScrollHandle::new();
        self.funds.tracking = false;
        self.funds.search.update(cx, |q, cx| q.set_value("", w, cx));
        self.go(Area::Private.at("activity"), w, cx);
        self.funds_top(cx);
    }
}
