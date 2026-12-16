//! Shared Cloak UI Kit primitives over GPUI Kit `1.0+`.
//!
//! Implements `docs/design-guide.md` (Apple macOS System Settings craft):
//! - Calm neutral grouped surfaces with hairline borders and inset dividers (zero nested cards)
//! - Strict color discipline (90% neutral, pure blue links/primary CTA, sparing green/orange/red)
//! - Okabe-Ito colorblind-safe privacy posture indicators paired with explicit non-color markers
//! - Structurally safe formatting (`middle_truncate`, `human_plural`, `format_bytes`, `format_usd`)
//! - Opt-in "Agent Details" metadata cards (`Settings -> Advanced -> Show Agent Tooltips`)
//! - Dev-only `/break-ui` worst-case mode enum (`BreakUiMode`).

extern crate gpui_kit as gpui;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Dev-only `/break-ui` data-boundary stress mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BreakUiMode {
    #[default]
    Normal,
    WorstCase,
    Empty,
    One,
    Huge,
}

impl BreakUiMode {
    pub const ALL: &'static [Self] = &[
        Self::Normal,
        Self::WorstCase,
        Self::Empty,
        Self::One,
        Self::Huge,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Live",
            Self::WorstCase => "Worst case",
            Self::Empty => "Empty",
            Self::One => "One",
            Self::Huge => "1,000 rows",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Normal => "break-ui-normal",
            Self::WorstCase => "break-ui-worst",
            Self::Empty => "break-ui-empty",
            Self::One => "break-ui-one",
            Self::Huge => "break-ui-huge",
        }
    }
}

/// Okabe-Ito colorblind-safe privacy posture tones paired with non-color prefixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyBadgeTone {
    LocalOnly,
    AnonymousTor,
    PrivateCloud,
    Caution,
    Neutral,
}

impl PrivacyBadgeTone {
    pub const fn accent_hex(self) -> u32 {
        match self {
            Self::LocalOnly => 0x009E73,
            Self::AnonymousTor => 0x56B4E9,
            Self::PrivateCloud => 0xE69F00,
            Self::Caution => 0xD55E00,
            Self::Neutral => 0x6B7280,
        }
    }

    pub const fn shape_marker(self) -> &'static str {
        match self {
            Self::LocalOnly => "[L]",
            Self::AnonymousTor => "[T]",
            Self::PrivateCloud => "[C]",
            Self::Caution => "[!]",
            Self::Neutral => "[-]",
        }
    }
}

/// Strict color discipline for notice banners (`docs/design-guide.md §2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeTone {
    Neutral,
    InfoBlue,
    LiveGreen,
    SecurityOrange,
    ErrorRed,
}

impl NoticeTone {
    pub fn border_hex(self, dark: bool) -> u32 {
        match (self, dark) {
            (Self::Neutral, true) => 0x3A3A3C,
            (Self::Neutral, false) => 0xD1D1D6,
            (Self::InfoBlue, true) => 0x0A84FF,
            (Self::InfoBlue, false) => 0x007AFF,
            (Self::LiveGreen, true) => 0x30D158,
            (Self::LiveGreen, false) => 0x34C759,
            (Self::SecurityOrange, true) => 0xFF9F0A,
            (Self::SecurityOrange, false) => 0xFF9500,
            (Self::ErrorRed, true) => 0xFF453A,
            (Self::ErrorRed, false) => 0xFF3B30,
        }
    }
}

/// Standard Element Tier (`docs/design-guide.md §4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementTier {
    Surface,
    Group,
    Row,
    Action,
    Notice,
}

impl ElementTier {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Surface => "Surface",
            Self::Group => "Group",
            Self::Row => "Row",
            Self::Action => "Action",
            Self::Notice => "Notice",
        }
    }
}

/// Metadata surfaced when `Settings -> Advanced -> Show Agent Tooltips` is enabled.
#[derive(Debug, Clone)]
pub struct AgentDetailsSpec {
    pub element_id: &'static str,
    pub tier: ElementTier,
    pub boundary: &'static str,
    pub mcp_tools: &'static [&'static str],
}

impl AgentDetailsSpec {
    pub fn markdown_summary(&self) -> String {
        let tools = if self.mcp_tools.is_empty() {
            "none".to_owned()
        } else {
            self.mcp_tools.join(", ")
        };
        format!(
            "Element: `{}` ({})\nBoundary: {}\nMCP tools: {}",
            self.element_id,
            self.tier.label(),
            self.boundary,
            tools
        )
    }
}

/// Renders a compact Okabe-Ito privacy posture pill with explicit text + shape marker.
pub fn privacy_pill(label: impl Into<SharedString>, tone: PrivacyBadgeTone, cx: &App) -> Div {
    let accent = rgb(tone.accent_hex());
    let text: SharedString = format!("{} {}", tone.shape_marker(), label.into()).into();
    h_flex()
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .gap_1()
        .items_center()
        .rounded_sm()
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(accent)
        .text_xs()
        .text_color(cx.theme().foreground)
        .child(text)
}

/// Renders an Apple System Settings grouped surface card (`10px` radius, hairline border).
pub fn section_card(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let mut card = v_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .p_3()
        .gap_2()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(title.into()),
        );
    if let Some(sub) = subtitle {
        card = card.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(sub),
        );
    }
    card
}

/// Renders an Apple System Settings section header placed *above* a grouped card.
pub fn section_header(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    cx: &App,
) -> Div {
    let mut header = v_flex().w_full().min_w_0().gap_0p5().child(
        div()
            .text_sm()
            .font_semibold()
            .text_color(cx.theme().foreground)
            .child(title.into()),
    );
    if let Some(sub) = subtitle {
        header = header.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(sub),
        );
    }
    header
}

/// Renders a clean Apple Settings grouped container (10px radius, hairline border, vertical rows).
pub fn settings_group(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    v_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .overflow_hidden()
}

/// Renders an inset hairline divider between rows inside `settings_group`.
pub fn row_divider(cx: &App) -> Div {
    div().w_full().h(px(1.)).bg(cx.theme().border)
}

/// Renders a single labeled Apple Settings row with guaranteed flex-overflow safety:
/// left column has `flex_1().min_w_0()` and right control has `flex_shrink_0()`.
pub fn settings_row(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    right: impl IntoElement,
    cx: &App,
) -> Div {
    let mut left = v_flex().flex_1().min_w_0().gap_0p5().child(
        div()
            .text_sm()
            .font_medium()
            .text_color(cx.theme().foreground)
            .child(title.into()),
    );
    if let Some(sub) = subtitle {
        left = left.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(sub),
        );
    }
    h_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_3()
        .items_start()
        .justify_between()
        .child(left)
        .child(h_flex().flex_shrink_0().items_center().gap_2().child(right))
}

/// Renders a quiet right-aligned metadata value inside `settings_row`.
pub fn quiet_value(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Renders a disciplined Cloak notice callout (Neutral / InfoBlue / LiveGreen / SecurityOrange / ErrorRed).
pub fn notice_banner(
    tone: NoticeTone,
    title: impl Into<SharedString>,
    body: Option<SharedString>,
    cx: &App,
) -> Div {
    let border = rgb(tone.border_hex(cx.theme().is_dark()));
    let mut box_el = v_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_1()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(border)
        .child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(title.into()),
        );
    if let Some(text) = body {
        box_el = box_el.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(text),
        );
    }
    box_el
}

/// Renders a calm sphere page header with title, optional subtitle, and optional right action slot.
pub fn page_header(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    right_slot: Option<AnyElement>,
    cx: &App,
) -> Div {
    let mut left = v_flex().flex_1().min_w_0().gap_0p5().child(
        div()
            .text_lg()
            .font_semibold()
            .text_color(cx.theme().foreground)
            .child(title.into()),
    );
    if let Some(sub) = subtitle {
        left = left.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(sub),
        );
    }
    h_flex()
        .w_full()
        .min_w_0()
        .gap_3()
        .items_start()
        .justify_between()
        .flex_wrap()
        .child(left)
        .when_some(right_slot, |el, right| {
            el.child(h_flex().flex_shrink_0().items_center().gap_2().child(right))
        })
}

/// Renders a compact key-value metric cell (tabular, quiet, zero jitter).
pub fn metric_tile(
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
    sub: Option<SharedString>,
    cx: &App,
) -> Div {
    let mut tile = v_flex()
        .flex_1()
        .min_w(px(130.))
        .p_3()
        .gap_0p5()
        .rounded(px(10.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label.into()),
        )
        .child(
            div()
                .text_base()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(value.into()),
        );
    if let Some(s) = sub {
        tile = tile.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(s),
        );
    }
    tile
}

/// Renders an opt-in Agent Details bar when `show_agent_tooltips` is enabled in Advanced settings.
pub fn agent_details_strip(
    spec: &AgentDetailsSpec,
    on_copy: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let tools = if spec.mcp_tools.is_empty() {
        "MCP: none".to_owned()
    } else {
        format!("MCP: {}", spec.mcp_tools.join(", "))
    };
    h_flex()
        .w_full()
        .min_w_0()
        .px_2p5()
        .py_1p5()
        .gap_2()
        .items_center()
        .justify_between()
        .flex_wrap()
        .rounded(px(8.))
        .bg(cx.theme().secondary)
        .border_1()
        .border_color(rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark())))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(Icon::new(IconName::Bot).xsmall())
                .child(div().text_xs().font_semibold().child(format!(
                    "{} · {}",
                    spec.element_id,
                    spec.tier.label()
                )))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{} · {}", spec.boundary, tools)),
                ),
        )
        .child(
            Button::new(format!("agent-copy-{}", spec.element_id))
                .xsmall()
                .ghost()
                .label("Copy for Agent")
                .on_click(on_copy),
        )
}

/// Truncates a long identifier, hash, path, or email in the middle so both prefix and suffix stay visible.
pub fn middle_truncate(input: &str, max_chars: usize) -> String {
    let chars: Vec<char> = input.chars().collect();
    if chars.len() <= max_chars || max_chars < 5 {
        return input.to_owned();
    }
    let keep_start = (max_chars - 1) / 2;
    let keep_end = max_chars - 1 - keep_start;
    let mut out = String::with_capacity(input.len().min(max_chars * 4));
    for c in &chars[..keep_start] {
        out.push(*c);
    }
    out.push('…');
    for c in &chars[chars.len() - keep_end..] {
        out.push(*c);
    }
    out
}

/// Truncates trailing metadata cleanly at grapheme/char boundaries with an ellipsis.
pub fn end_truncate(input: &str, max_chars: usize) -> String {
    let chars: Vec<char> = input.chars().collect();
    if chars.len() <= max_chars || max_chars < 2 {
        return input.to_owned();
    }
    let mut out: String = chars[..max_chars - 1].iter().collect();
    out.push('…');
    out
}

/// Singular/plural formatter so the UI never prints `"1 items"` or `"0 item"`.
pub fn human_plural(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{} {plural}", format_thousands(count as u64))
    }
}

/// Formats integer counts with thousands separators (`1,284`).
pub fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().enumerate() {
        if idx > 0 && (s.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats byte counts cleanly without raw floats or `NaN`.
pub fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

/// Formats integer micro-USD (`1_000_000 = $1.00`) without floating-point drift or double currency tags.
pub fn format_usd_micros(micros: u64) -> String {
    let dollars = micros / 1_000_000;
    let cents = (micros % 1_000_000) / 10_000;
    let frac = micros % 10_000;
    if dollars == 0 && cents == 0 && frac > 0 {
        format!("${}.{:04}", dollars, micros / 100)
    } else {
        format!("${}.{:02}", format_thousands(dollars), cents)
    }
}
