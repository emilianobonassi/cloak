//! Local cost estimates. Use only catalog prices and a read-only snapshot of
//! the workspace totals. No call, payment, reservation or policy change.
use super::{
    read::{amount, chain, decimal, grouped, network, symbol},
    view::controls,
    *,
};
use crate::cloud::{self, Route};
use cloak_core::{
    provider_catalog::CatalogModelEntry as Model,
    spend_guard::{SpendSnapshot, format_micro_usd},
};
use gpui_kit::component::progress::Progress;
use serde::{Deserialize, Serialize};

fn usd(micro: u64) -> String {
    let raw = format_micro_usd(micro);
    let (whole, fraction) = raw[1..].split_once('.').expect("formatted USD has cents");
    format!("${}.{fraction}", grouped(whole))
}

const TOO_LARGE: &str = "Try fewer requests or a smaller amount. This estimate is out of range.";
const NO_RATE: &str = "No complete rate for this model. Choose another provider or enter your own cost.";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Price {
    Model {
        route: Route,
        #[serde(default)]
        id: String,
        input: u64,
        output: u64,
    },
    Custom(u64),
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Plan {
    price: Price,
    requests: u64,
}

pub(super) struct Funding {
    model: Option<(Route, String)>,
    custom: bool,
    pub choosing: bool,
    page: usize,
    search: Entity<InputState>,
    prompt: Entity<InputState>,
    reply: Entity<InputState>,
    price: Entity<InputState>,
    requests: Entity<InputState>,
    custom_requests: Entity<InputState>,
}

fn rates(m: &Model) -> Option<(f64, f64)> {
    let p = m.pricing.as_ref()?;
    p.input_usd_per_mtok.zip(p.output_usd_per_mtok)
}

fn models(desk: &Desk) -> impl Iterator<Item = (Route, &Model)> {
    cloud::routes().flat_map(|r| desk.prefs.available_models(r).filter(|m| rates(m).is_some()).map(move |m| (r, m)))
}

fn find_model<'a>(desk: &'a Desk, route: Route, id: &str) -> Option<&'a Model> {
    if id.is_empty() {
        desk.prefs.model_for(route)
    } else {
        desk.prefs.available_models(route).find(|m| m.stable_id == id)
    }
}

impl Funding {
    pub fn new(w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let search = input("Provider or model", w, cx);
        cx.subscribe(&search, |s, _, e, _| {
            if matches!(e, InputEvent::Change) {
                s.funds.funding.page = 0;
            }
        })
        .detach();
        Self {
            model: None,
            custom: false,
            choosing: false,
            page: 0,
            search,
            prompt: input("Input tokens", w, cx),
            reply: input("Output tokens", w, cx),
            price: input("Cost in USD", w, cx),
            requests: input("1", w, cx),
            custom_requests: input("1", w, cx),
        }
    }

    fn chosen<'a>(&self, desk: &'a Desk) -> Option<(Route, &'a Model)> {
        if let Some((route, id)) = &self.model {
            return Some((*route, find_model(desk, *route, id)?));
        }
        models(desk).next()
    }

    fn incomplete(&self, cx: &App) -> bool {
        if self.custom {
            self.price.read(cx).value().is_empty()
        } else {
            self.prompt.read(cx).value().is_empty() || self.reply.read(cx).value().is_empty()
        }
    }

    fn quantity(&self,custom:bool)->&Entity<InputState>{
        if custom {&self.custom_requests} else {&self.requests}
    }

    fn plan(&self,custom:bool,desk:&Desk,cx:&App)->Read<Plan> {
        let count = |field: &Entity<InputState>| -> Read<u64> {
            let s = field.read(cx).value();
            let digits=s.trim();
            if digits.is_empty()||!digits.bytes().all(|b|b.is_ascii_digit()){
                return Err("Enter whole numbers for requests and tokens. Use zero if a token count is empty.");
            }
            digits.parse().map_err(|_|"This number is too large. Try fewer requests or tokens.")
        };
        let field=self.quantity(custom);
        let requests=if field.read(cx).value().trim().is_empty(){1}else{count(field)?};
        if requests == 0 {
            return Err("Enter at least one request.");
        }
        let price = if custom {
            let text = self.price.read(cx).value();
            let value = decimal(text.trim().strip_prefix('$').unwrap_or(text.trim()), 6)
                .map_err(|_| "Enter a price in USD with up to six decimal places.")?;
            Price::Custom(value.try_into().map_err(|_| TOO_LARGE)?)
        } else {
            let input = count(&self.prompt)?;
            let output = count(&self.reply)?;
            if input == 0 && output == 0 {
                return Err("Include at least one input or output token.");
            }
            let (route, model) = self.chosen(desk).ok_or(NO_RATE)?;
            Price::Model { route, id: model.stable_id.clone(), input, output }
        };
        Ok(Plan { price, requests })
    }

    fn restore(&mut self, plan: Plan, w: &mut Window, cx: &mut Context<Workspace>) {
        let mut set = |field: &Entity<InputState>, value: String| field.update(cx, |f, cx| f.set_value(value, w, cx));
        match plan.price {
            Price::Model { route, id, input, output } => {
                self.custom = false;
                self.model = Some((route, id));
                set(&self.prompt, input.to_string());
                set(&self.reply, output.to_string());
            }
            Price::Custom(micro) => {
                self.custom = true;
                set(&self.price, format_micro_usd(micro)[1..].to_string());
            }
        }
        set(self.quantity(self.custom),plan.requests.to_string());
    }
}

#[derive(Clone, Copy)]
struct Projection {
    label: &'static str,
    spent: u64,
    held: u64,
    limit: u64,
    estimate: u64,
}
impl Projection {
    fn total(self) -> u128 {
        u128::from(self.spent) + u128::from(self.held) + u128::from(self.estimate)
    }
    fn summary(self) -> String {
        let total = self.total();
        let limit = u128::from(self.limit);
        let difference = amount(total.abs_diff(limit), 6);
        format!("${difference} {} · ${} projected", if total > limit { "over" } else { "left" }, amount(total, 6))
    }
    fn details(self) -> String {
        format!("{} counted · {} reserved · {} limit", usd(self.spent), usd(self.held), usd(self.limit))
    }
    fn meter(self, cx: &App) -> Div {
        let percent = if self.total() == 0 {
            0.
        } else if self.limit == 0 {
            100.
        } else {
            (self.total() as f64 * 100. / self.limit as f64).min(100.) as f32
        };
        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(div().text_sm().font_semibold().child(format!("{} · {}", self.label, self.summary())))
            .child(Progress::new(format!("plan-{}", self.label)).value(percent))
            .child(caption(self.details(), cx))
    }
}

struct Estimate {
    record: Review,
    price: u64,
    total: u64,
    periods: Vec<Projection>,
}

// Dollars per million tokens are numerically equal to microdollars per
// token. Round up once, after combining input and output, for each request.
fn model_cost(input: u64, output: u64, rates: (f64, f64)) -> Read<u64> {
    let by_tokens = |rate: f64, count: u64| -> Read<u128> {
        let n = decimal(&rate.to_string(), 18).map_err(|_| NO_RATE)?;
        n.checked_mul(u128::from(count)).ok_or(TOO_LARGE)
    };
    let sum = by_tokens(rates.0, input)?.checked_add(by_tokens(rates.1, output)?).ok_or(TOO_LARGE)?;
    sum.div_ceil(10u128.pow(18)).try_into().map_err(|_| TOO_LARGE)
}

impl Plan {
    fn estimate(self, desk: &Desk) -> Read<Estimate> {
        let now = Utc::now();
        let summary: SpendSnapshot = desk.cloud.ledger.snapshot(now);
        let (mut r, price) = match self.price {
            Price::Model { route, ref id, input, output } => {
                let model = find_model(desk, route, id).ok_or(NO_RATE)?;
                let rates = rates(model).ok_or(NO_RATE)?;
                let mut r = Review::new("funding", "Model cost estimate", cloud::title(route));
                r.line("Model", middle(&model.display_name, 120));
                r.line("Model ID", &model.stable_id);
                r.line("Rate in this workspace", cloud::price(model));
                if model.context_window > 0 && input.saturating_add(output) > model.context_window
                    || model.max_output > 0 && output > model.max_output
                {
                    r.note("The token counts exceed a published model limit. This is a cost comparison only.");
                }
                r.line(
                    "Tokens per request",
                    format!("{} in · {} out", grouped(&input.to_string()), grouped(&output.to_string())),
                );
                r.note("Uses the model’s standard token rates, rounded up to the next millionth of a dollar per request. Discounts and extra fees are excluded.");
                (r, model_cost(input, output, rates)?)
            }
            Price::Custom(price) => (Review::new("funding", "Cost estimate", "Your price per request"), price),
        };
        let total = price.checked_mul(self.requests).ok_or(TOO_LARGE)?;

        r.line("Requests", grouped(&self.requests.to_string()));
        r.line("Per request", usd(price));
        r.line("Estimated total", usd(total));
        let limits = &desk.prefs.cloud.spend;
        let mut periods = Vec::new();
        if summary.corruption.is_some() {
            r.note("Usage records are unavailable. No limit comparison is shown.");
        } else if !limits.enabled {
            r.note("Workspace limits are off. No limit comparison is shown.");
        } else {
            r.line("Per-request limit", usd(limits.per_call_limit_micro_usd));
            if price > limits.per_call_limit_micro_usd {
                r.note("The estimate exceeds the per-request limit.");
            }
            periods.push(Projection {
                label: "Today",
                spent: summary.spent_today_micro_usd,
                held: summary.reserved_micro_usd,
                limit: limits.daily_limit_micro_usd,
                estimate: total,
            });
            if let Some(limit) = limits.monthly_limit_micro_usd {
                periods.push(Projection {
                    label: "This month",
                    spent: summary.spent_this_month_micro_usd,
                    held: summary.reserved_this_month_micro_usd,
                    limit,
                    estimate: total,
                });
            }
            for p in &periods {
                r.line(p.label, format!("{} · {}", p.summary(), p.details()));
            }
            r.line("Usage date · UTC", now.format("%Y-%m-%d"));
        }
        r.plan = Some(self);
        r.note("This comparison doesn’t check a balance or grant permission. No credit is reserved.");
        Ok(Estimate { record: r, price, total, periods })
    }
}

impl Workspace {
    fn pick_cost_model(&self, cx: &Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let form = &self.funds.funding;
        let term = form.search.read(cx).value().trim().to_lowercase();
        let choices = models(desk)
            .filter(|(r, m)| {
                term.split_whitespace().all(|word| {
                    [cloud::title(*r), &m.display_name, &m.upstream_model_id]
                        .iter()
                        .any(|s| s.to_lowercase().contains(word))
                })
            })
            .collect::<Vec<_>>();
        let n = choices.len();
        let page = form.page.min(n.saturating_sub(1) / 4);
        let start = page * 4;
        let mut bar = controls(cx).child(div().when(self.narrow, |v| v.w_full()).child(
            button("cost-cancel", "Back").icon(Glyph::ArrowLeft).on_click(cx.listener(|s, _, _, cx| {
                s.funds.funding.choosing = false;
                s.funds_top(cx);
            })),
        ));
        if n > 4 {
            bar = bar
                .child(tool("cost-prev", Glyph::ChevronLeft, "Previous models").disabled(page == 0).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.funds.funding.page = page.saturating_sub(1);
                        s.funds_top(cx);
                    }),
                ))
                .child(caption(format!("{}–{} of {}", number(start + 1), number((start + 4).min(n)), number(n)), cx))
                .child(tool("cost-next", Glyph::ChevronRight, "Next models").disabled(start + 4 >= n).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.funds.funding.page = page + 1;
                        s.funds_top(cx);
                    }),
                ));
        }
        let body = stack()
            .child(section("Models with token prices"))
            .child(caption("Only this estimate changes. Your Cloud settings stay the same.", cx))
            .child(search("cost-model-search", &form.search, "Find a model or provider"))
            .child(bar);
        if n == 0 {
            return body.child(caption(
                if term.is_empty() {
                    "No model rates in this workspace. Return to the worksheet to enter your own price."
                } else {
                    "No matching models with prices. Try a shorter name."
                },
                cx,
            ));
        }
        let mut list = panel(cx);
        for (i, (route, model)) in choices.into_iter().skip(start).take(4).enumerate() {
            if i > 0 {
                list = list.child(divider(cx));
            }
            let id = model.stable_id.clone();
            let label = middle(&model.display_name, 90);
            let chosen = form.chosen(desk).is_some_and(|(r, m)| route == r && id == m.stable_id);
            let pick = button(("cost-pick", i), "Use")
                .accessibility_label(format!("Use {label} from {}", cloud::title(route)))
                .when(chosen, |b| b.icon(Glyph::Check))
                .on_click(cx.listener(move |s, _, _, cx| {
                    let form = &mut s.funds.funding;
                    form.model = Some((route, id.clone()));
                    form.choosing = false;
                    s.funds_top(cx);
                }));
            list = list.child(row(
                label,
                format!("{} · {}", cloud::title(route), cloud::price(model)),
                pick,
                self.narrow,
                cx,
            ));
        }
        body.child(list)
    }

    pub(super) fn funding_page(&self, cx: &Context<Self>) -> Div {
        let desk = self.desk.read(cx);
        let form = &self.funds.funding;
        if form.choosing {
            return self.pick_cost_model(cx);
        }
        let mut modes = controls(cx);
        for (i, (custom, label)) in [(false, "Model rates"), (true, "Your price")].into_iter().enumerate() {
            modes = modes.child(
                button(("cost-mode", i), label)
                    .selected(custom == form.custom)
                    .when(custom == form.custom, |b| b.icon(Glyph::Check))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.funds.funding.custom = custom;
                        cx.notify();
                    })),
            );
        }
        let mut body = panel(cx)
            .p_4()
            .gap_3()
            .child(controls(cx).justify_between().child(section("Cost worksheet")).child(self.link(
                "cost-usage",
                "Usage",
                Area::Cloud.at("usage"),
                cx,
            )))
            .child(modes);
        let mut fields = vec![];
        if form.custom {
            fields.push(("cost-price", "USD per request".into(), &form.price));
        } else {
            let mut row = controls(cx);
            if let Some((route, model)) = form.chosen(desk) {
                let description = format!("{} · {}", cloud::title(route), cloud::price(model));
                row = row.when(!self.narrow, |v| v.child(brand(cloud::mark(route), 27., cx))).child(
                    v_flex()
                        .gap_1()
                        .min_w_0()
                        .when_else(self.narrow, |v| v.w_full(), |v| v.flex_1())
                        .child(section(middle(&model.display_name, 90)))
                        .child(caption(description, cx)),
                );
            } else {
                row = row.child(caption(NO_RATE, cx).w_full().min_w_0());
            }
            body = body.child(row.child(button("cost-model", "Choose model").on_click(cx.listener(|s, _, _, cx| {
                s.funds.funding.choosing = true;
                s.funds_top(cx);
            }))));
            fields.push(("cost-input", "Input tokens".into(), &form.prompt));
            fields.push(("cost-output", "Output tokens".into(), &form.reply));
        }
        fields.push(("cost-requests", "Requests".into(), form.quantity(form.custom)));
        body = body.child(self.fund_inputs(&fields,cx));
        let result = form.plan(form.custom,desk,cx).and_then(|plan| plan.estimate(desk));
        let mut comparison = stack();
        match &result {
            Ok(plan) => {
                body = body.child(section(format!("{} estimated · {} each", usd(plan.total), usd(plan.price))));
                let policy = &desk.prefs.cloud.spend;
                if plan.periods.is_empty() {
                    body = body.child(caption("Limit comparison unavailable. Check Usage for details.", cx));
                } else {
                    let mut above = vec![];
                    if plan.price > policy.per_call_limit_micro_usd {
                        above.push("per request");
                    }
                    for p in &plan.periods {
                        if p.total() > p.limit.into() {
                            above.push(if p.label == "Today" { "daily" } else { "monthly" });
                        }
                    }
                    let summary = if above.is_empty() {
                        format!("Per-request limit · {}. No credit reserved.", usd(policy.per_call_limit_micro_usd))
                    } else {
                        format!("Above the workspace limit ({}) · No credit reserved.", above.join(", "))
                    };
                    body = body.child(caption(summary, cx));
                    let mut meters = panel(cx).p_4().gap_3().child(section("With these requests · UTC"));
                    for p in &plan.periods {
                        meters = meters.child(p.meter(cx));
                    }
                    comparison = comparison.child(meters);
                }
            }
            Err(_) if form.incomplete(cx) => {
                body = body.child(caption(
                    if form.custom {
                        "Enter USD per request. Leave requests blank for one."
                    } else {
                        "Enter both token counts per request. Leave requests blank for one."
                    },
                    cx,
                ))
            }
            Err(e) => body = body.child(caption(*e, cx).text_color(cx.theme().danger)),
        }
        let review=self.draft_actions(("cost-review","Review estimate","cost-clear"),&fields,result.is_ok(),|s,cx|{
            let desk=s.desk.read(cx);
            let form=&s.funds.funding;
            form.plan(form.custom,desk,cx).and_then(|p|p.estimate(desk)).map(|p|p.record)
        },cx);
        stack().child(body.child(review)).when(result.is_ok(),|v|v.child(comparison))
            .child(self.funds_import("cost-open","Review a funding quote",
                "Compare reported fees, credits and expiry in a public Cloak estimate.",FileKind::Funding,cx))
    }

    pub(super) fn edit_cost(&self, plan: Plan, cx: &Context<Self>) -> Div {
        let form = &self.funds.funding;
        let has_edits = match &plan.price {
            Price::Custom(_) => !form.price.read(cx).value().is_empty(),
            Price::Model { .. } => !form.prompt.read(cx).value().is_empty() || !form.reply.read(cx).value().is_empty(),
        };
        let custom=matches!(&plan.price,Price::Custom(_));
        let differs=(has_edits||!form.quantity(custom).read(cx).value().is_empty())
            && form.plan(custom,self.desk.read(cx),cx).as_ref().ok()!=Some(&plan);
        let mut buttons =
            controls(cx).child(caption("Reopening uses current workspace rates and usage.", cx).w_full().min_w_0());
        if differs {
            buttons = buttons
                .child(caption("There are different edits in this window.", cx).w_full().min_w_0())
                .child(button("cost-current","Keep current").on_click(cx.listener(move|s,_,w,cx|{
                    s.funds.funding.custom=custom;
                    s.go(Area::Private.at("funding"),w,cx);
                })));
        }
        buttons.child(button("cost-copy", if differs { "Use saved" } else { "Recalculate" }).on_click(cx.listener(
            move |s, _, w, cx| {
                s.funds.funding.restore(plan.clone(), w, cx);
                s.go(Area::Private.at("funding"), w, cx);
            },
        )))
    }
}

pub(super) fn inspect(json: &Value) -> Read<Review> {
    let data = json.get("quote").unwrap_or(json);
    let (route, expected, token) = match data["target"].as_str() {
        Some("veniceBaseUsdc") => (Route::Venice, 8453, "USDC"),
        Some("zkapiEth") => (Route::Zkapi, 1, "ETH"),
        Some("boundlessTempoUsdce") => (Route::Tempo, 4217, "USDC.e"),
        _ => return Err("Choose a public funding quote for Venice, zkAPI or Boundless."),
    };
    if chain(&data["destinationChainId"])? != expected || data["destinationTokenSymbol"] != token {
        return Err("The destination network and asset don’t match this provider’s quote format.");
    }
    let source = chain(&data["sourceChainId"])?;
    let symbol = symbol(&data["sourceTokenSymbol"])?;
    let input = swaps::positive(&data["sourceAmountDecimal"])?;
    let minimum = swaps::positive(&data["minReceivedDecimal"])?;
    let estimate = swaps::positive(&data["estimatedAiCreditsUsd"])?;
    let fee = swaps::value(&data["feeDecimal"])?;
    let mut r = Review::new("funding", "Funding quote", cloud::title(route));
    r.outcome = Outcome::Snapshot;
    r.line("Input", format!("{} {symbol} · {}", amount(input, 18), network(source)));
    r.line("Minimum in file", format!("{} {token} · {}", amount(minimum, 18), network(expected)));
    r.line("Estimated credits", format!("${}", amount(estimate, 18)));
    r.line("Fee as reported", amount(fee, 18));
    swaps::reference_rate(&mut r, data)?;
    r.note("Estimated credits aren’t a balance. No provider, payment destination or account was checked.");
    Ok(r)
}
