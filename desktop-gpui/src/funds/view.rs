use super::*;
use gpui_kit::base::SelectableText;

fn mark(page: &str, cx: &App) -> AnyElement {
    match page {
        "railgun" | "privacy-pools" | "zcash" | "aztec" | "tacit" | "seal" => brand(page, 27., cx),
        _ => icon(Area::Private.at(page).tab().map_or(Glyph::Wallet, |t| t.icon)).size(px(23.)).into_any_element(),
    }
}

fn summary(key: &str) -> &'static str {
    match key {
        "privacy-pools" => "Public checks and local drafts only. Wallet operations are off.",
        "railgun" => "Public snapshots and testnet drafts only. Mainnet operations are off.",
        "zcash" => "Zcash testnet only. Wallet operations are off.",
        "ethereum" => "Devnet review only. Mainnet is off.",
        "aztec" => "Testnet requests and public status files only.",
        "tacit" => "Inspect public pools, contracts and archives. Wallet access is off.",
        "seal" => "Sepolia preview only. Mainnet is off.",
        "zama" => "Sepolia preview only. Mainnet is off.",
        "swaps" => "Review quotes and compare networks.",
        "funding" => "Plan provider costs using this workspace’s limits.",
        "signer" => "Read transaction details without signing.",
        "vaults" => "Review backup coverage and unresolved records.",
        _ => "Review files and drafts on this device. Wallet access is off.",
    }
}

pub(super) fn controls(cx:&App) -> Div {
    h_flex().flex_row_dir(cx).w_full().min_w_0().flex_wrap().gap_2()
}

fn selectable(id: impl Into<SharedString>, value: String) -> Div {
    div().w_full().min_w_0().text_sm().line_height(rems(1.38)).child(SelectableText::new(id.into(), value))
}

impl Workspace {
    pub fn funds_page(&self, cx: &Context<Self>) -> AnyElement {
        let title_text = if self.route.key == "overview" { "Private Funds".into() } else { self.heading(cx) };
        let hidden = self.funds.hidden;
        let header = h_flex().flex_row_dir(cx).w_full().min_w_0().gap_2()
            .when(!self.narrow,|v|v.child(mark(&self.route.key,cx)))
            .child(div().flex_1().min_w_0().child(title(title_text)))
            .child(tool("funds-hide",if hidden{Glyph::Eye}else{Glyph::EyeOff},if hidden{"Show this page"}else{"Hide this page"})
                .on_click(cx.listener(|s,_,w,cx|{
                    w.focus(&s.focus,cx);
                    s.funds.hidden=!s.funds.hidden;
                    if matches!(s.funds.sheet,Sheet::Busy{..}|Sheet::Remove){s.funds.stop();}
                    s.funds_top(cx);
                })));
        let mut body=stack().child(header);
        let page=page_scroll("funds-page",&self.scroll,self.narrow,cx);
        if hidden{
            let show=button("funds-reveal","Show").on_click(cx.listener(|s,_,_,cx|{s.funds.hidden=false;cx.notify();}));
            return page.child(body.child(panel(cx).child(row("Hidden in this window",
                "Other windows stay visible. Your device remains unlocked.",show,self.narrow,cx)))).into_any_element();
        }
        let data = &self.desk.read(cx).funds;
        body = match data.state {
            FileState::Locked => body.child(panel(cx).child(row(
                "Saved reviews are locked",
                "Check the library key and the original files. Saving is off.",
                button("funds-retry", "Retry").on_click(cx.listener(|s, _, _, cx| {
                    s.desk.update(cx, |d, cx| {
                        d.funds = Records::open(&d.archive, cx);
                        cx.notify();
                    })
                })),
                self.narrow,
                cx,
            ))),
            FileState::Opening => body.child(caption("Opening saved reviews…", cx)),
            FileState::Saving => body.child(caption("Saving the local changes…", cx)),
            FileState::Ready => body.when_some(data.message.clone(), |v, text| {
                v.child(controls(cx).child(caption(text, cx).min_w_0().when(self.narrow, |v| v.w_full())).child(
                    tool("funds-dismiss", Glyph::X, "Dismiss").on_click(cx.listener(|s, _, _, cx| {
                        s.desk.update(cx, |d, cx| {
                            d.funds.message = None;
                            cx.notify();
                        })
                    })),
                ))
            }),
        };
        if let Some(Problem::Page(message)) = self.funds.message {
            body = body.child(caption(message, cx).text_color(cx.theme().danger));
        }
        let panel_body = match &self.funds.sheet {
            Sheet::Busy { label, .. } => panel(cx).child(row(
                *label,
                "No data will be saved until you review it.",
                button("funds-cancel-open", "Cancel").on_click(cx.listener(|s,_,w,cx|s.exit_funds_sheet(w,cx))),
                self.narrow,
                cx,
            )),
            Sheet::Review(rows, at) => self.funds_preview(rows, *at, cx),
            Sheet::Closed | Sheet::Remove => match self.route.key.as_str() {
                "overview" => self.funds_overview(data, cx),
                "activity" => self.funds_activity(data, cx),
                _ => self.network_page(data, cx),
            },
        };
        page.child(body.child(panel_body)).into_any_element()
    }

    fn funds_overview(&self,data:&Records,cx:&Context<Self>)->Div{
        let mut body=stack().child(caption("Review saved files and drafts on this device. Wallet access and live balances are unavailable.",cx));
        let mut pending=0;
        let mut totals=std::collections::HashMap::new();
        for e in &data.rows{
            pending+=usize::from(data.needs_review(e));
            *totals.entry(e.review.page.as_str()).or_insert(0usize)+=1;
        }
        let note=match (data.state,data.rows.len()){
            (FileState::Opening,_)=>"Opening saved records…".into(),
            (FileState::Locked,_)=>"Saved records are locked.".into(),
            (_,0)=>"Open a public receipt or review a saved draft.".into(),
            (_,n)=>format!("{} on this device.",count(n,"review","reviews")),
        };
        let actions=controls(cx).when(pending>0,|v|v.child(button("funds-unresolved",format!("Needs review · {}",number(pending))).primary()
            .on_click(cx.listener(|s,_,w,cx|s.show_activity(Filter::Open,w,cx)))))
            .child(button("funds-activity","View activity").when(pending==0,|b|b.primary())
                .on_click(cx.listener(|s,_,w,cx|s.show_activity(Filter::All,w,cx))));
        let mut recent=panel(cx).child(row("Activity",note,div().min_w_0().max_w_full().child(actions),self.narrow,cx));
        if !data.rows.is_empty(){
            recent=recent.child(divider(cx)).child(self.funds_rows(data.rows.iter().take(3).cloned().collect(),"funds-recent",cx));
        }
        body=body.child(recent);
        let tabs=Area::Private.tabs();
        for (label,planning) in [("Planning and recovery",true),("Networks and protocols",false)]{
            let pages=tabs.iter().filter(|t|!matches!(t.key,"activity"|"overview")
                && matches!(t.key,"swaps"|"funding"|"signer"|"vaults")==planning).collect::<Vec<_>>();
            let mut group=panel(cx).p_1();
            for (i,pair) in pages.chunks(if self.narrow{1}else{2}).enumerate(){
                if i>0{group=group.child(divider(cx));}
                group=group.child(columns(self.narrow,cx,pair.iter().map(|tab|{
                    let key=tab.key;
                    let mut note=summary(key).to_string();
                    if let Some(n)=totals.get(key){note+=&format!(" {} saved.",number(*n));}
                    let item=h_flex().flex_row_dir(cx).min_w_0().w_full().gap_2().px_3().py_3()
                        .when(!self.narrow,|v|v.child(div().w(px(30.)).child(mark(key,cx))))
                        .child(v_flex().flex_1().min_w_0().gap_1()
                            .child(section(tab.title).whitespace_normal()).child(caption(note.clone(),cx).whitespace_normal()))
                        .child(icon(chevron(true,cx)).text_color(cx.theme().muted_foreground));
                    div().min_w_0().child(Button::new(format!("funds-{key}")).w_full().ghost().h_auto().p_0()
                        .accessibility_label(format!("{} · {note}",tab.title)).child(item)
                        .on_click(cx.listener(move|s,_,w,cx|s.go(Area::Private.at(key),w,cx))))
                })).gap_0());
            }
            body=body.child(section(label)).child(group);
        }
        body.child(self.pack_panel(None,cx))
    }

    fn network_page(&self, data: &Records, cx: &Context<Self>) -> Div {
        let key = self.route.key.as_str();
        let mut body = stack().child(caption(summary(key), cx));
        if let Some(protocol)=pools::Protocol::from_page(key){body=body.child(self.pool_page(protocol,cx));}
        if let Some(app)=labs::Lab::from_page(key){body=body.child(self.lab_page(app,cx));}
        body=match key{
            "vaults"=>body.child(self.recovery_page(data,cx)),
            "signer"=>body.child(self.signer_page(cx)),
            "funding"=>body.child(self.funding_page(cx)),
            "swaps"=>body.child(self.swaps_page(cx)),
            _=>body,
        };
        if let Some(status)=self.public_status(cx){body=body.child(status);}
        if let Some(group)=runtime::group(key){body=body.child(self.pack_panel(Some(group),cx));}
        let mut related = data.rows.iter().filter(|r| r.review.page == key).cloned().collect::<Items>();
        if !related.is_empty() {
            body = body.child(section("Saved reviews"));
            if related.len() > 5 {
                let filter = &self.funds.network_search[key];
                body = body.child(search("funds-network-filter", filter, "Filter saved reviews"));
                let term = filter.read(cx).value().trim().to_lowercase();
                related.retain(|e| e.matches(&term));
            }
            body = if related.is_empty() {
                body.child(caption("No reviews match this filter.", cx))
            } else {
                body.child(panel(cx).child(self.funds_rows(related, "funds-network-items", cx)))
            };
        }
        body.child(controls(cx).child(self.link("funds-guide", "Guide", self.route.guide(), cx)).child(self.link(
            "funds-open-history",
            "Activity",
            Area::Private.at("activity"),
            cx,
        )))
    }

    fn funds_activity(&self, data:&Records, cx:&Context<Self>) -> Div {
        if let Some(key)=&self.route.detail { return self.saved_review(key, data, cx); }

        let actions=controls(cx)
            .child(button("funds-open","Open file…").primary()
                .on_click(cx.listener(|s,_,w,cx|s.choose_funds(FileKind::Activity,w,cx))))
            .child(button("funds-track","Track an ID").selected(self.funds.tracking)
                .on_click(cx.listener(|s,_,w,cx|{
                    s.funds.tracking=!s.funds.tracking;
                    s.funds.message=None;
                    if s.funds.tracking { s.funds.transaction.update(cx, |f,cx|f.focus(w,cx)); }
                    cx.notify();
                })))
            .child(self.link("funds-usage","AI usage",Area::Cloud.at("usage"),cx).ghost());
        let mut body=stack().child(caption("Local drafts and imported records. File outcomes are unverified.",cx))
            .child(actions).when_else(self.funds.tracking,
                |v|v.child(self.track_form(cx)),
                |v|v.child(caption("Open a receipt with a network ID, a Cloak activity or bridge JSON file, or a redacted CSV. Keep wallet and key files out.",cx)));
        if data.rows.is_empty() {
            return body.when(data.state==FileState::Ready, |v|v.child(panel(cx).child(row(
                "No saved reviews yet","You can inspect a file without keeping a copy.",
                self.link("funds-start","Explore",Area::Private.home(),cx),self.narrow,cx))));
        }

        let term=self.funds.search.read(cx).value().trim().to_lowercase();
        let mut categories=[
            (Filter::All,"All",0), (Filter::Open,"Needs review",0), (Filter::Drafts,"Drafts",0), (Filter::Imports,"Files",0)
        ];
        let mut rows=Items::new();
        for entry in data.rows.iter().filter(|e|e.matches(&term)) {
            for (filter,_,total) in &mut categories {
                let belongs=match filter {
                    Filter::All=>true,
                    Filter::Open=>data.needs_review(entry),
                    Filter::Drafts=>entry.review.outcome==Outcome::Draft,
                    Filter::Imports=>entry.source.is_some(),
                };
                if belongs {
                    *total+=1;
                    if *filter==self.funds.filter {rows.push(entry.clone());}
                }
            }
        }
        let filters=controls(cx).children(categories.into_iter().enumerate().map(|(i,(filter,name,total))|{
            button(("funds-filter",i),format!("{name} · {}",number(total))).ghost()
                .selected(self.funds.filter==filter).on_click(cx.listener(move |s,_,_,cx|{
                    s.funds.filter=filter;
                    s.funds.activity_scroll=UniformListScrollHandle::new();
                    cx.notify();
                }))
        }));
        body=body.child(search("funds-search",&self.funds.search,"Search activity")).child(filters);
        let content=if rows.is_empty(){
            let (title,detail,label)=if term.is_empty() && self.funds.filter==Filter::Open {
                ("No open questions","No saved record is waiting for local review.","All activity")
            } else { ("No matching records","Try a shorter search or clear the filters.","Clear") };
            row(title,detail,button("funds-clear",label).on_click(cx.listener(|s,_,w,cx|s.show_activity(Filter::All,w,cx))),self.narrow,cx)
        } else { self.funds_rows(rows,"funds-saved",cx) };
        body.child(panel(cx).child(content))
    }

    fn track_form(&self,cx:&Context<Self>)->Div {
        let chains=controls(cx).children([1,8453,11155111,4217,5042,42161,137].into_iter().enumerate().map(|(i,n)|{
            button(("funds-chain",i),read::network(n)).selected(self.funds.chain==n)
                .on_click(cx.listener(move|s,_,_,cx|{
                    s.funds.chain=n;
                    s.funds.message=None;
                    cx.notify();
                }))
        }));
        let field=&self.funds.transaction;
        panel(cx).p_4().gap_3().child(section("Follow up on a transaction")).child(chains)
            .child(caption("Use a public transaction ID beginning with 0x. Never enter a key.",cx))
            .child(Input::new(field).id("funds-hash").aria_label("Public transaction ID").small())
            .when_some(self.funds.input_error(),|v,error|v.child(caption(error,cx).text_color(cx.theme().danger)))
            .child(controls(cx).child(button("funds-track-review","Review ID").primary()
                .disabled(field.read(cx).value().trim().is_empty()).on_click(cx.listener(|s,_,_,cx|s.track_transaction(cx)))))
    }

    fn saved_review(&self,key:&str,data:&Records,cx:&Context<Self>)->Div {
        let back=self.back_link("funds-back","Activity",Area::Private.at("activity"),cx);
        let body=stack().child(controls(cx).child(back));
        let Some(e)=data.get(key) else {
            return body.when(data.state==FileState::Ready,|v|v.child(caption("This review is no longer saved.",cx)));
        };
        let body=body.child(self.funds_report(e,false,cx));
        let busy=data.state!=FileState::Ready;
        if !matches!(self.funds.sheet,Sheet::Remove) {
            return body.child(controls(cx).child(button("funds-remove","Remove local copy").ghost().disabled(busy)
                .on_click(cx.listener(|s,_,_,cx|{s.funds.sheet=Sheet::Remove;cx.notify();}))));
        }
        let note=if e.review.check.is_some() {
            "Only this local note will be removed. An older entry may become current again."
        } else { "This won’t change the original file or any transaction." };
        let keep=button("funds-keep","Keep").on_click(cx.listener(|s,_,w,cx|s.exit_funds_sheet(w,cx)));
        let remove=button("funds-confirm-remove","Remove").danger().disabled(busy)
            .on_click(cx.listener(|s,_,_,cx|{
                if let Some(key)=&s.route.detail { s.desk.update(cx,|d,cx|d.forget_review(key,cx)); }
                s.funds.stop();
                s.funds_top(cx);
            }));
        body.child(panel(cx).p_4().gap_3().child(section("Remove this local review?"))
            .child(caption(note,cx)).child(controls(cx).child(keep).child(remove)))
    }

    fn funds_rows(&self, rows:Items, id:&'static str, cx:&Context<Self>) -> Div {
        let (narrow,len)=(self.narrow,rows.len());
        let h=if narrow {5.65} else {4.85};
        let weak=cx.weak_entity();
        let desk=self.desk.clone();
        let list=uniform_list(id,len,move|range,_,cx|{
            let data=&desk.read(cx).funds;
            range.map(|i|{
                let e=&rows[i];
                let go=Area::Private.at("activity").detail(&e.id);
                let view=weak.clone();
                let outcome=if data.historical(e) {"Earlier entry"}
                    else if data.conflict(e) {"Conflicting files"}
                    else if data.filed(e) {"Reviewed locally"}
                    else {e.review.outcome.label()};
                let info=if narrow {format!("{} · {}",middle(&e.id,7),e.date())}
                    else {format!("{} · {} · {}",e.review.context,e.date(),middle(&e.id,8))};
                let label=format!("{} · {outcome} · {} · {} · {}",e.review.title,e.review.context,e.date(),middle(&e.id,8));
                let cells=h_flex().flex_row_dir(cx).w_full().min_w_0().px_3().gap_2()
                    .when(!narrow,|v|v.child(mark(&e.review.page,cx)))
                    .child(v_flex().flex_1().min_w_0().child(section(e.review.title.clone()).truncate())
                        .child(caption(outcome,cx).truncate())
                        .when(narrow,|v|v.child(caption(e.review.context.clone(),cx).truncate()))
                        .child(caption(info,cx).truncate()))
                    .child(icon(chevron(true,cx)).text_color(cx.theme().muted_foreground));
                div().w_full().min_w_0().h(rems(h)).overflow_hidden().border_b_1().border_color(cx.theme().border)
                    .child(Button::new(("funds-item",i)).ghost().size_full().p_0().tooltip(label.clone())
                        .accessibility_label(label).child(cells).on_click(move|_,w,cx|{
                            let _=view.update(cx,|s,cx|s.go(go.clone(),w,cx));
                        }))
            }).collect()
        }).when(id=="funds-saved",|v|v.track_scroll(&self.funds.activity_scroll))
            .w_full().h(rems(h*len.min(7) as f32)).flex_shrink_0();
        div().w_full().min_w_0().overflow_hidden().rounded(px(12.)).child(list)
    }

    fn funds_preview(&self, rows: &Items, at: usize, cx: &Context<Self>) -> Div {
        let data = &self.desk.read(cx).funds;
        let n=rows.iter().filter(|r|data.get(&r.id).is_none()).count();
        let saved=data.get(&rows[at].id);
        let current=saved.unwrap_or(&rows[at]);
        let busy=data.state!=FileState::Ready;
        let mut actions=controls(cx);
        if n>0 {
            let text=if rows.len()==1 {"Save review".into()} else {format!("Save {} new",number(n))};
            actions=actions.child(button("funds-save",text).primary().disabled(busy)
                .on_click(cx.listener(|s,_,_,cx|{
                    if let Sheet::Review(entries,_)=&s.funds.sheet {
                        s.desk.update(cx,|d,cx|d.save_reviews(entries,cx));
                    }
                })));
        }
        if saved.is_some() {
            let target=Area::Private.at("activity").detail(&current.id);
            actions=actions.child(button("funds-view-saved","View saved").on_click(cx.listener(move|s,_,w,cx|{
                s.funds.stop();
                s.go(target.clone(),w,cx);
                s.funds_top(cx);
            })));
        } else if n>1 {
            let chosen=vec![current.clone()];
            actions=actions.child(button("funds-save-this","Save this one").disabled(busy)
                .on_click(cx.listener(move |s,_,_,cx|s.desk.update(cx,|d,cx|d.save_reviews(&chosen,cx)))));
        }
        let close=if data.state==FileState::Saving {"Close"} else if n>0 {"Cancel"} else {"Done"};
        actions=actions.child(button("funds-cancel",close).on_click(cx.listener(|s,_,w,cx|s.exit_funds_sheet(w,cx))));
        let mut body=stack().child(section(if n==0 {"Saved on this device"} else {"Review before saving"})).child(actions);
        if rows.len()>1 {
            let select=|index|cx.listener(move|s,_,w,cx|s.select_review(index,w,cx));
            body=body.child(controls(cx)
                .child(tool("funds-prev",chevron(false,cx),"Previous record").disabled(at==0).on_click(select(at.saturating_sub(1))))
                .child(caption(format!("{} of {}",number(at+1),number(rows.len())),cx))
                .child(tool("funds-next",chevron(true,cx),"Next record").disabled(at+1==rows.len()).on_click(select(at+1)))
                .child(caption(format!("{} new · {} already saved",number(n),number(rows.len()-n)),cx)
                    .when(self.narrow,|v|v.w_full().min_w_0())));
        }
        if rows.len()>5 {
            let chosen=self.funds.chosen_row(cx);
            let invalid=chosen.is_none()&&!self.funds.row.read(cx).value().trim().is_empty();
            body=body.child(controls(cx)
                .child(div().w(rems(5.)).child(Input::new(&self.funds.row).small().id("funds-jump").aria_label("Record number")))
                .child(button("funds-jump-to","Go").disabled(chosen.is_none()).accessibility_label("Go to record")
                    .on_click(cx.listener(move|s,_,w,cx|if let Some(i)=chosen{s.select_review(i,w,cx);})))
                .when(invalid,|v|v.child(caption(format!("Enter a row from 1 to {}.",number(rows.len())),cx).text_color(cx.theme().danger))));
        }
        let note=if n==0 {
            if rows.len()==1 {"This record is in Activity. No transaction was submitted."}
            else {"These records are in Activity. No transaction was submitted."}
        } else if current.source.is_some() {
            "From a file you chose. Only the reviewed fields and file fingerprint are saved. The source and outcome are unverified."
        } else { "Saving creates an encrypted local record. No transaction is submitted." };
        body.child(caption(note,cx)).child(self.funds_report(current,true,cx))
    }

    fn funds_report(&self, entry: &Entry, preview: bool, cx: &Context<Self>) -> Div {
        let data = &self.desk.read(cx).funds;
        let r = &entry.review;
        let mut body = stack();
        let mut header = panel(cx)
            .p_4()
            .gap_2()
            .child(section(r.title.clone()))
            .child(caption(r.context.clone(), cx))
            .child(div().text_sm().font_semibold().child(r.outcome.label()));
        if !preview
            && r.check.is_some()
            && let Some(key) = &r.reference
        {
            if let Some(latest) = data.latest(key)
                && latest.id != entry.id
            {
                header = header.child(caption("A later entry exists for this topic.", cx)).child(controls(cx).child(
                    self.link("recovery-latest", "Most recent", Area::Private.at("activity").detail(&latest.id), cx),
                ));
            } else {
                header = header.child(caption("Most recent entry for this topic.", cx));
            }
        }
        if let Some(at) = r.observed {
            header = header.child(caption(format!("Reported {}", timestamp(at)), cx));
        }
        if let Some(at) = r.valid_until {
            header = header.child(caption(
                format!("{} {}", if at <= Utc::now().timestamp() { "Expired" } else { "Expiry" }, timestamp(at)),
                cx,
            ));
        }
        let conflict = data.conflict_reason(entry).or_else(|| match &self.funds.sheet {
            Sheet::Review(rows, _) => rows.iter().find_map(|e| r.disagreement(&e.review)),
            _ => None,
        });
        if let Some(reason) = conflict {
            header = header.child(
                caption(format!("{reason} Keep both records and check the original source."), cx)
                    .text_color(cx.theme().danger),
            );
        } else if matches!(r.outcome, Outcome::Unknown | Outcome::Pending) && !data.filed(entry) {
            header = header.child(caption(
                "Check the original source before trying again. A missing receipt doesn’t mean the request failed.",
                cx,
            ));
        }
        for note in &r.notes {
            header = header.child(caption(note.clone(), cx));
        }
        if !preview
            && r.check.is_none()
            && !data.conflict(entry)
            && (r.outcome == Outcome::Attention || r.reference.is_none() && r.outcome.open())
        {
            let id = entry.id.clone();
            let unread = entry.noted.is_none();
            let message = entry.noted.map_or_else(
                || "This changes only the local review list. The reported result stays the same.".into(),
                |time| format!("Marked read {} · The original report is unchanged.", local_date(time)),
            );
            header = header.child(caption(message, cx)).child(
                controls(cx).child(
                    button("funds-note", if unread { "Mark read" } else { "Reopen note" })
                        .disabled(data.state != FileState::Ready)
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.desk.update(cx, |d, cx| d.note_review(&id, unread, cx))),
                        ),
                ),
            );
        }
        if !preview
            && entry.source.is_some()
            && r.outcome.terminal()
            && !data.conflict(entry)
            && let Some(target) = data
                .related(entry)
                .find(|e| data.needs_review(e) && data.receipt_for(e).is_some_and(|candidate| candidate.id == entry.id))
        {
            header = header.child(controls(cx).child(self.link(
                "funds-followup",
                "Review follow-up",
                Area::Private.at("activity").detail(&target.id),
                cx,
            )));
        }
        if !preview && let Some(receipt) = data.receipt_for(entry) {
            let filed = data.filed(entry);
            let target = (!filed).then(|| receipt.id.clone());
            let id = entry.id.clone();
            header = header
                .child(caption(
                    if filed {
                        "Reviewed locally against a matching record. The network result remains unverified.".into()
                    } else {
                        format!(
                            "Another file reports “{}” for this ID. You can mark the follow-up reviewed locally.",
                            receipt.review.outcome.label()
                        )
                    },
                    cx,
                ))
                .child(
                    controls(cx)
                        .child(self.link(
                            "funds-matched",
                            "See match",
                            Area::Private.at("activity").detail(&receipt.id),
                            cx,
                        ))
                        .child(
                            button("funds-file", if filed { "Reopen" } else { "Mark reviewed" })
                                .disabled(data.state != FileState::Ready)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.desk.update(cx, |d, cx| d.link_review(&id, target.clone(), cx))
                                })),
                        ),
                );
        }
        if !preview
            && matches!(r.outcome, Outcome::Unknown | Outcome::Pending)
            && !data.filed(entry)
            && let Some(reference) = r.reference.clone()
            && reference.starts_with(|c: char| c.is_ascii_digit())
        {
            header = header.child(controls(cx).child(button("funds-reconcile", "Compare receipt…").primary().on_click(
                cx.listener(move |s, _, w, cx| s.choose_funds(FileKind::Receipt(reference.clone()), w, cx)),
            )));
        }
        if let Some(pack) = r.pack.clone() {
            header = header.child(
                controls(cx).child(
                    button("funds-archive", if self.narrow { "Compare…" } else { "Compare archive…" })
                        .accessibility_label("Compare pack archive")
                        .on_click(cx.listener(move |s, _, w, cx| s.compare_pack(pack.clone(), w, cx))),
                ),
            );
        }
        if !preview && let Some(editor) = self.edit_amount(r, cx) {
            header = header.child(editor);
        }
        if !preview && let Some(plan) = r.plan.clone() {
            header = header.child(self.edit_cost(plan, cx));
        }
        body = body.child(header);
        if !preview && !r.legs.is_empty() {
            let mut panel = panel(cx);
            for (i, (network, key)) in r.legs.iter().enumerate() {
                if i > 0 {
                    panel = panel.child(divider(cx));
                }
                let (status, action) = if let Some(receipt) = data.leg_receipt(key) {
                    let label =
                        if data.conflict(receipt) { "Conflicting receipts" } else { receipt.review.outcome.label() };
                    (
                        label,
                        self.link(
                            format!("funds-leg-{i}"),
                            "See receipt",
                            Area::Private.at("activity").detail(&receipt.id),
                            cx,
                        )
                        .accessibility_label(format!("See {network} receipt")),
                    )
                } else {
                    let reference = key.clone();
                    (
                        "No matching receipt",
                        button(("funds-leg-compare", i), "Compare…")
                            .accessibility_label(format!("Compare {network} receipt"))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.choose_funds(FileKind::Receipt(reference.clone()), w, cx)
                            })),
                    )
                };
                panel = panel.child(row(network.clone(), status, action, self.narrow, cx));
            }
            body = body.child(section("Receipts by network")).child(panel);
        }
        if let Some(summary) = self.compare_quote(entry, preview, cx) {
            body = body.child(summary);
        }
        if !r.counts.is_empty() {
            body = body.child(self.event_counts(entry, preview, cx));
        }
        if !r.lines.is_empty() {
            let mut details = panel(cx);
            for (i, (key, value)) in r.lines.iter().enumerate() {
                if i > 0 {
                    details = details.child(divider(cx));
                }
                let mut label = controls(cx)
                    .justify_between()
                    .child(caption(key.clone(), cx).min_w_0().when(self.narrow && key.len() > 18, |v| v.w_full()));
                if value.len() > 21 {
                    let full = value.clone();
                    label = label.child(tool(("funds-copy", i), Glyph::Copy, format!("Copy {key}")).on_click(
                        cx.listener(move |s, _, _, cx| {
                            copy(full.clone(), cx);
                            s.notice("Copied to the clipboard.", cx);
                        }),
                    ));
                }
                details = details.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px_4()
                        .py_2()
                        .gap_1()
                        .child(label)
                        .child(selectable(format!("funds-{}-{i}", entry.id), value.clone())),
                );
            }
            body = body.child(details);
        }
        if !r.changed_code.is_empty() {
            body = body.child(self.code_differences(entry, cx));
        }
        let related = data.related(entry).cloned().collect::<Items>();
        if !preview && !related.is_empty() {
            body = body
                .child(section("Same reference in Activity"))
                .child(caption("Each saved record keeps the result it reported.", cx))
                .child(panel(cx).child(self.funds_rows(related, "funds-related", cx)));
        }
        let mut actions = controls(cx).child(
            button("funds-info", if self.funds.details { "Hide source" } else { "Source details" }).on_click(
                cx.listener(|s, _, _, cx| {
                    s.funds.details = !s.funds.details;
                    cx.notify();
                }),
            ),
        );
        if !preview
            && r.check.is_some()
            && let Some(key) = r.reference.clone()
        {
            actions = actions.child(button("recovery-edit", "Show topic").on_click(cx.listener(move |s, _, w, cx| {
                s.funds.recovery.select(&key);
                s.go(Area::Private.at("vaults"), w, cx);
            })));
        } else if !preview && r.page != "activity" {
            actions = actions.child(self.link("funds-origin", entry.tab(), Area::Private.at(&r.page), cx));
        }
        body = body.child(actions);
        if self.funds.details {
            let mut source = panel(cx)
                .p_4()
                .gap_2()
                .child(caption(
                    if preview { "Prepared locally".into() } else { format!("Saved {}", local_date(entry.when)) },
                    cx,
                ))
                .child(caption("Review fingerprint · SHA-256", cx))
                .child(selectable("funds-checksum", entry.id.clone()));
            if let Some(hash) = &entry.source {
                source = source
                    .child(caption("Original file · SHA-256", cx))
                    .child(selectable("funds-file-checksum", hash.clone()));
            }
            body = body.child(source);
        }
        body
    }
}

impl Workspace {
    fn code_differences(&self, entry: &Entry, cx: &Context<Self>) -> Div {
        let items = &entry.review.changed_code;
        let last = items.len() - 1;
        let i = self.funds.code_index.min(last);
        let item = &items[i];
        let step = |delta: isize| {
            cx.listener(move |s, _, _, cx| {
                s.funds.code_index = i.saturating_add_signed(delta).min(last);
                cx.notify();
            })
        };
        let mut panel = panel(cx).p_4().gap_2().child(section("Changed contracts"));
        if items.len() > 1 {
            panel = panel.child(
                controls(cx)
                    .child(
                        tool("code-previous", Glyph::ChevronLeft, "Previous changed contract")
                            .disabled(i == 0)
                            .on_click(step(-1)),
                    )
                    .child(caption(format!("{} of {}", i + 1, items.len()), cx))
                    .child(
                        tool("code-next", Glyph::ChevronRight, "Next changed contract")
                            .disabled(i == last)
                            .on_click(step(1)),
                    ),
            );
        }
        for (field, (name, value)) in
            [("Address", &item.address), ("Reference hash", &item.expected), ("Returned hash", &item.returned)]
                .into_iter()
                .enumerate()
        {
            let text = value.clone();
            panel = panel
                .child(controls(cx).justify_between().child(caption(name, cx)).child(
                    tool(("code-copy", field), Glyph::Copy, format!("Copy {name}")).on_click(cx.listener(
                        move |s, _, _, cx| {
                            copy(text.clone(), cx);
                            s.notice("Copied to the clipboard.", cx);
                        },
                    )),
                ))
                .child(selectable(format!("code-{}-{i}-{field}", entry.id), value.clone()));
        }
        panel
    }
}
