use crate::{Area,Workspace,ui::*,cloud};
use chrono::{Local,Utc};
use cloak_core::spend_guard::{SpendPolicy,SpendReceipt,SpendReceiptStatus,SpendCostSource,format_micro_usd as usd,parse_usd_to_micro,summarize_spend_receipts,export_spend_receipts_csv,export_spend_receipts_json};
use gpui_kit::component::progress::Progress;
use std::cell::Cell;

fn status(x:&SpendReceipt)->&'static str{
    use SpendReceiptStatus::*;
    match x.status{
        Reserved=>"Reserved",Ambiguous=>"Charge unknown",Released=>"Released",Failed=>"Failed · Reservation released",
        Settled=>match x.cost_source{
            Some(SpendCostSource::Estimated)=>"Estimated",
            Some(SpendCostSource::Unknown)=>"Charge unknown",
            _ if x.actual_charge_micro_usd.is_some()=>"Reported",
            _=>"Charge unknown"
        }
    }
}
fn shown(x:&SpendReceipt)->String{
    match (x.status,x.actual_charge_micro_usd,x.cost_source){
        (SpendReceiptStatus::Settled,Some(amount),source) if source!=Some(SpendCostSource::Unknown)=>format!("{} · {}",status(x),usd(amount)),
        (SpendReceiptStatus::Reserved,..)=>format!("Reserved · {}",usd(x.authorized_max_micro_usd)),
        (SpendReceiptStatus::Ambiguous,..)=>format!("Charge unknown · {} counted toward limit",usd(x.authorized_max_micro_usd)),
        _=>status(x).into()
    }
}
fn meter(label:&str,spent:u64,held:u64,max:u64,cx:&App)->Div{
    let used=spent.saturating_add(held);
    let percent=if max==0{100.}else{(used as f64/max as f64*100.).min(100.) as f32};
    v_flex().min_w_0().gap_2().child(section(format!("{label} · {} left",usd(max.saturating_sub(used)))))
        .child(Progress::new(format!("usage-{label}")).value(percent))
        .child(caption(format!("{} counted · {} reserved · {} limit",usd(spent),usd(held),usd(max)),cx))
}
impl Workspace{
    pub fn usage_page(&self,cx:&Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        let policy=&d.prefs.cloud.spend;
        let now=Utc::now();
        let ledger=&d.cloud.ledger;
        let summary=ledger.snapshot(now);
        let mut body=stack().child(title("Usage"));
        if summary.corruption.is_some(){
            body=body.child(panel(cx).p_4().gap_2().child(section("Spending records are unreadable")).child(caption("Paid sends are paused. Keep this copy for recovery.",cx)));
        }else{
            let mut limits=panel(cx).p_4().gap_4()
                .child(meter("Today",summary.spent_today_micro_usd,summary.reserved_micro_usd,policy.daily_limit_micro_usd,cx));
            if let Some(max)=policy.monthly_limit_micro_usd{
                limits=limits.child(meter("This month",summary.spent_this_month_micro_usd,summary.reserved_this_month_micro_usd,max,cx));
            }
            body=body.child(limits.child(h_flex().flex_wrap().gap_3().child(caption(format!("{} per request",usd(policy.per_call_limit_micro_usd)),cx))
                .child(button("edit-limits","Edit limits").on_click(cx.listener(|s,_,w,cx|s.edit_limits(w,cx))))))
                .child(caption("Limits apply to this workspace. A reservation sets aside room in the budget. When the charge is unknown, the original maximum counts toward your limit.",cx));
        }
        let filter=&self.cloud.receipts;
        let query=filter.query(cx);
        let mut receipts=ledger.all_receipts();
        if !query.is_empty(){
            receipts.retain(|x|format!("{} {} {} {}",x.provider,x.service,x.id,status(x)).to_lowercase().contains(&query));
        }
        let bill=std::rc::Rc::new(summarize_spend_receipts(&receipts,self.cloud.range,"all",now));
        let (tools,rows)=filter.page(&bill.receipts,self.narrow,cx);
        body=body.child(section("Spending history"))
            .child(h_flex().flex_wrap().gap_1().children([("today","Today"),("7d","7 days"),("30d","30 days"),("all","All")].into_iter().enumerate().map(|(i,(range,label))|{
                button(("range",i),label).ghost().selected(self.cloud.range==range).on_click(cx.listener(move|s,_,_,cx|{
                    s.cloud.range=range;s.cloud.receipts.reset();cx.notify();
                }))
            }))).when(!receipts.is_empty()||!query.is_empty(),|e|e.child(tools));
        if !rows.is_empty(){
            let amount=|reported:usize,est:usize,unknown:usize,money:u64|{
                if reported+est==0{
                    if unknown>0{"Charge unknown".to_string()}else{"No confirmed charge".to_string()}
                }else{
                    format!("{} {}",usd(money),if est>0&&reported==0{"estimated"}else if est>0{"including estimates"}else{"reported"})
                }
            };
            let mut block=panel(cx).p_4().gap_3().child(section(amount(bill.reported_count,bill.estimated_count,bill.unresolved_count,bill.total_compute_micro_usd)))
                .child(caption(format!("{} reported · {} estimated · {} unresolved",number(bill.reported_count),number(bill.estimated_count),number(bill.unresolved_count)),cx));
            for provider in &bill.provider_breakdowns{
                block=block.child(h_flex().flex_wrap().gap_3().justify_between().child(div().text_sm().child(provider.provider_name.clone()))
                    .child(section(amount(provider.reported_count,provider.estimated_count,provider.unresolved_count,provider.total_compute_micro_usd))));
            }
            let bill=bill.clone();
            let csv=bill.clone();
            block=block.child(h_flex().flex_wrap().gap_2()
                .child(button("save-csv","Export CSV…").on_click(cx.listener(move|s,_,_,cx|s.save_export("Cloak Usage.csv",export_spend_receipts_csv(&csv).into_bytes(),cx))))
                .child(button("save-json","Export JSON…").on_click(cx.listener(move|s,_,_,cx|match export_spend_receipts_json(&bill){
                    Ok(bytes)=>s.save_export("Cloak Usage.json",bytes,cx),Err(_)=>s.notice("Couldn’t export these records.",cx)
                }))));
            body=body.child(block);
            let mut list=panel(cx);
            for (i,item) in rows.iter().enumerate(){
                if i!=0{list=list.child(divider(cx));}
                let item=item.clone();
                let route=cloud::Route::from_cli_slug(&item.provider);
                let provider=route.map_or_else(||item.provider.clone(),|r|cloud::title(r).to_string());
                let date=item.timestamp.with_timezone(&Local).format("%b %-d, %Y %H:%M");
                list=list.child(row(format!("{provider} · {}",shown(&item)),format!("{date} · {}",middle(&item.service,42)),
                    button(("receipt",i),"Receipt").on_click(cx.listener(move|s,_,w,cx|s.open_receipt(item.clone(),w,cx))),self.narrow,cx));
            }
            body=body.child(list);
        }else if query.is_empty(){
            body=body.child(panel(cx).child(row("No cloud spending in this period","Local replies are free and appear in Benchmarks.",
                self.link("usage-local","Benchmarks",Area::Local.at("benchmarks"),cx),self.narrow,cx)));
        }
        page_scroll("usage",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }
    fn open_receipt(&self,x:SpendReceipt,w:&mut Window,cx:&mut Context<Self>){
        w.open_dialog(cx,move|dialog,w,cx|{
            let mut info=v_flex().gap_1().child(section(shown(&x)))
                .child(caption(x.timestamp.with_timezone(&Local).format("%b %-d, %Y %H:%M:%S %Z").to_string(),cx));
            for (label,value) in [("Provider",x.provider.clone()),("Service",x.service.clone()),("Original reservation",usd(x.authorized_max_micro_usd)),
                ("Billing",if x.is_account_credit(){"Provider account".into()}else{"Wallet".into()}),("Sent",x.leaves_this_device.clone()),("Receipt ID",x.id.to_string())]{
                info=info.child(caption(label,cx)).child(div().text_sm().child(value));
            }
            if x.status==SpendReceiptStatus::Ambiguous{info=info.child(caption("Check the provider’s records before trying again. The final charge is unknown.",cx));}
            let id=x.id.to_string();
            dialog.title(dialog_heading("Receipt")).w((w.viewport_size().width-px(24.)).min(px(440.))).p(px(14.)).child(sheet("receipt-details",w)
                .child(info.child(h_flex().flex_wrap().gap_2().child(button("copy-receipt","Copy ID").on_click(move|_,_,cx|copy(id.clone(),cx)))
                    .child(button("receipt-done","Done").primary().on_click(|_,w,cx|w.close_dialog(cx))))))
        });
    }
}
impl Workspace{
    pub fn edit_limits(&self,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let old=desk.read(cx).prefs.cloud.spend.clone();
        let fields=[Some(old.per_call_limit_micro_usd),Some(old.daily_limit_micro_usd),old.monthly_limit_micro_usd].map(|amount|
            cx.new(|cx|InputState::new(w,cx).default_value(amount.map(usd).unwrap_or_default())));
        let weak=cx.weak_entity();
        let first=Cell::new(true);
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){fields[0].update(cx,|i,cx|i.focus(w,cx));}
            let labels=["Per request","Daily","Monthly"];
            let mut controls=v_flex().gap_2().child(caption("Enter amounts in USD. Zero pauses paid requests.",cx));
            for (i,field) in fields.iter().enumerate(){
                controls=controls.child(caption(labels[i],cx)).child(Input::new(field).id(("limit",i)).aria_label(labels[i]));
            }
            let values=fields.each_ref().map(|field|{
                let s=field.read(cx).value();
                if s.contains(',')||!s.chars().any(|c|c.is_ascii_digit()){None}else{parse_usd_to_micro(&s)}
            });
            let stale=desk.read(cx).prefs.cloud.spend!=old;
            let policy=if let [Some(per),Some(day),Some(month)]=values{
                Some(SpendPolicy{enabled:true,per_call_limit_micro_usd:per,daily_limit_micro_usd:day,monthly_limit_micro_usd:Some(month),..old.clone()})
            }else{None};
            if stale||policy.is_none(){controls=controls.child(caption(if stale{"Limits changed in another window. Reopen this form."}else{"Enter three amounts. Use a decimal point and up to six decimal places."},cx).text_color(cx.theme().danger));}
            let weak=weak.clone();
            controls=controls.child(h_flex().flex_wrap().gap_2().child(button("cancel-limits","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                .child(button("save-limits","Save limits").primary().disabled(stale||policy.is_none())
                    .on_click(move|_,w,cx|if let Some(value)=&policy{
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|s.change(w,cx,|p|p.cloud.spend=value.clone()));
                    })));
            dialog.title(dialog_heading(compact_label(w,"Spending limits","Limits"))).w((w.viewport_size().width-px(24.)).min(px(420.))).p(px(14.)).child(sheet("spending-limits",w).child(controls))
        });
    }
}
