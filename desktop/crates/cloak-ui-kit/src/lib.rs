//! Shared Cloak UI Kit primitives over `gpui-kit 1.0`.
//!
//! Establishes Okabe-Ito colorblind-safe privacy posture indicators (always pairing hue with
//! explicit text/symbol labels, never color alone) and reusable card surfaces for WP-1D & Wave 2.

extern crate gpui_kit as gpui;

use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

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
    /// Returns the Okabe-Ito accent hex color for this privacy tone.
    pub const fn accent_hex(self) -> u32 {
        match self {
            Self::LocalOnly => 0x009E73,
            Self::AnonymousTor => 0x56B4E9,
            Self::PrivateCloud => 0xE69F00,
            Self::Caution => 0xD55E00,
            Self::Neutral => 0x6B7280,
        }
    }

    /// Returns a compact text-safe shape prefix so color is never the sole channel.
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

/// Renders a compact Okabe-Ito privacy posture pill with explicit text + shape marker.
pub fn privacy_pill(label: impl Into<SharedString>, tone: PrivacyBadgeTone, cx: &App) -> Div {
    let accent = rgb(tone.accent_hex());
    let text: SharedString = format!("{} {}", tone.shape_marker(), label.into()).into();
    h_flex()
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

/// Renders a standard Cloak grouped section card container.
pub fn section_card(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let mut card = v_flex()
        .id(id)
        .p_3()
        .gap_2()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .child(div().text_xs().font_semibold().child(title.into()));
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
