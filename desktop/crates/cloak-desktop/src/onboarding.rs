//! First-run Welcome to Cloak onboarding modal and non-blocking inline Route Tour strip.
//!
//! Never opens automatically in unit tests, `fixture-pilot`, `read_only_host`, headless CLI
//! probe launches, locked sessions, or non-Normal `BreakUiMode`. Persists completion only in
//! `Normal` mode when not read-only and not locked.

use crate::state::{AppSession, CloakSphere};
use crate::workspace::WorkspaceWindow;
use cloak_core::security_profile::SecurityProfile;
use cloak_desktop_service::domains::door_gateway::DoorGatewaySnapshot;
use cloak_platform::chrome::{CloakDestination, RegentsSubRoute};
use cloak_ui_kit::{LucideIcon, NoticeTone, clamped_sheet, lucide_icon, quiet_value};
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const TOTAL_STEPS: usize = 3;

/// Inputs deciding whether a newly opened window should auto-open onboarding or the tour strip.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OnboardingInit {
    pub completed: bool,
    pub tour_dismissed: bool,
    pub read_only_host: bool,
    pub fixture_mode: bool,
    pub headless_cli_probe: bool,
    pub locked: bool,
    pub break_ui_active: bool,
    pub prefs_load_error: bool,
}

/// Per-window UI state for the Welcome modal and non-blocking inline Route Tour strip.
#[derive(Debug, Clone, Default)]
pub(crate) struct OnboardingState {
    pub modal_open: bool,
    pub step: usize,
    pub tour_open: bool,
    pub tour_index: usize,
    pub selected_profile: Option<SecurityProfile>,
    pub mode_error: Option<String>,
    pub backdrop_press_started: bool,
}

impl OnboardingState {
    pub(crate) fn initial(init: OnboardingInit) -> Self {
        let allow_auto = !cfg!(test)
            && !init.read_only_host
            && !init.fixture_mode
            && !init.headless_cli_probe
            && !init.locked
            && !init.break_ui_active
            && !init.prefs_load_error;
        let modal_open = allow_auto && !init.completed;
        let tour_open = allow_auto && init.completed && !init.tour_dismissed;
        Self {
            modal_open,
            tour_open,
            ..Self::default()
        }
    }

    pub(crate) fn open_replay(&mut self) {
        self.modal_open = true;
        self.step = 0;
        self.tour_open = false;
        self.selected_profile = None;
        self.mode_error = None;
        self.backdrop_press_started = false;
    }

    pub(crate) fn close_for_lock(&mut self) {
        self.modal_open = false;
        self.tour_open = false;
        self.selected_profile = None;
        self.mode_error = None;
        self.backdrop_press_started = false;
    }

    pub(crate) fn sync_active_sphere(&mut self, sphere: CloakSphere) {
        if let Some(idx) = tour_index_for_sphere(sphere) {
            self.tour_index = idx;
        }
    }

    pub(crate) fn active_index(&self, sphere: CloakSphere) -> usize {
        tour_index_for_sphere(sphere).unwrap_or(self.tour_index.min(TOUR_ROUTES.len() - 1))
    }
}

struct TourRouteSpec {
    sphere: CloakSphere,
    id: &'static str,
    name: &'static str,
    shortcut_digit: &'static str,
    headline: &'static str,
    example: &'static str,
}

impl TourRouteSpec {
    fn destination(&self) -> CloakDestination {
        WorkspaceWindow::default_destination_for_sphere(self.sphere)
    }

    fn example_for_port(&self, door_port: u16) -> String {
        if self.example.contains("{port}") {
            self.example.replace("{port}", &door_port.to_string())
        } else {
            self.example.to_owned()
        }
    }

    fn shortcut_label(&self) -> String {
        if cfg!(target_os = "macos") {
            format!("⌘⌥{}", self.shortcut_digit)
        } else {
            format!("Ctrl+Alt+{}", self.shortcut_digit)
        }
    }
}

const TOUR_ROUTES: &[TourRouteSpec] = &[
    TourRouteSpec {
        sphere: CloakSphere::Chat,
        id: "chat",
        name: "Chat",
        shortcut_digit: "1",
        headline: "Private Chat & Project Agent",
        example: concat!(
            "Ask a model to review a project folder — staged edits wait in a diff for your ",
            "approval before writing to disk, and your first message locks the route so history ",
            "stays isolated."
        ),
    },
    TourRouteSpec {
        sphere: CloakSphere::Local,
        id: "local",
        name: "Local",
        shortcut_digit: "2",
        headline: "Models, Files, Voice & Offline Packs",
        example: concat!(
            "Download a hardware-matched GGUF or MLX model, sync verified Model Swarm snapshots, ",
            "or import an offline model file to run chats and voice at $0 without internet."
        ),
    },
    TourRouteSpec {
        sphere: CloakSphere::Cloud,
        id: "cloud",
        name: "Cloud",
        shortcut_digit: "3",
        headline: "Cloud Providers & Credits",
        example: concat!(
            "Compare NEAR AI, Venice, Phala, zkAPI, Orbio, and other routes side by side, check ",
            "exact spend caps, and add keys or credits only when you choose to step beyond local."
        ),
    },
    TourRouteSpec {
        sphere: CloakSphere::Apps,
        id: "apps",
        name: "Apps",
        shortcut_digit: "4",
        headline: "Connected Apps & Agent Home",
        example: concat!(
            "Route Claude Code, Codex, or other coding tools through CloakDoor on ",
            "127.0.0.1:{port}. Secrets are blocked before sending, and agent proposals wait in ",
            "one inbox."
        ),
    },
    TourRouteSpec {
        sphere: CloakSphere::PrivateFunds,
        id: "private-funds",
        name: "Private Funds",
        shortcut_digit: "5",
        headline: "Shielded Balances & Clear Signing",
        example: concat!(
            "Inspect opt-in shielded wallets and confirm exact human-readable amounts before ",
            "signing. Optional prover packs download over Tor, and leaving clears active QR slots."
        ),
    },
    TourRouteSpec {
        sphere: CloakSphere::Work,
        id: "work",
        name: "Work",
        shortcut_digit: "6",
        headline: "Supervised Work & Research",
        example: concat!(
            "Track Taskmarket tasks, Yukon research runs, or other supported work surfaces where ",
            "agents prepare drafts and every external action stays gated behind your review."
        ),
    },
    TourRouteSpec {
        sphere: CloakSphere::Regents,
        id: "regents",
        name: "Regents",
        shortcut_digit: "7",
        headline: "All Apps, Identities & Mobile Pairing",
        example: concat!(
            "Browse Regents apps, check agent identities, and pair Regents Mobile to monitor ",
            "active runs or approve sensitive actions from your phone."
        ),
    },
];

fn tour_index_for_sphere(sphere: CloakSphere) -> Option<usize> {
    TOUR_ROUTES.iter().position(|r| r.sphere == sphere)
}

struct ModeChoice {
    profile: SecurityProfile,
    id: &'static str,
    title: &'static str,
    badge: &'static str,
    summary: &'static str,
}

const MODE_CHOICES: &[ModeChoice] = &[
    ModeChoice {
        profile: SecurityProfile::LocalOnly,
        id: "onboarding-mode-local",
        title: "Local only",
        badge: "Default",
        summary: concat!(
            "Zero external egress. Local models, files, and voice stay on this computer, and ",
            "CloakDoor only accepts loopback traffic on 127.0.0.1."
        ),
    },
    ModeChoice {
        profile: SecurityProfile::AnonCloud,
        id: "onboarding-mode-anon",
        title: "Anon only",
        badge: "Tor",
        summary: concat!(
            "Tor-routed anonymous cloud with optional prompt rewriting and bounded cover traffic ",
            "(turned on automatically by Paranoid Mode). Requires Tor to be running (and ",
            "supported routes) before cloud requests can send."
        ),
    },
    ModeChoice {
        profile: SecurityProfile::PrivateCloud,
        id: "onboarding-mode-all",
        title: "All modes",
        badge: "Cloud + Local",
        summary: concat!(
            "Allows local AI, configured private cloud providers, and opt-in private funds. ",
            "Nothing bills or connects automatically until you pick a route or add keys."
        ),
    },
];

fn mode_title(profile: SecurityProfile) -> &'static str {
    MODE_CHOICES
        .iter()
        .find(|c| c.profile == profile)
        .map_or("Local only", |c| c.title)
}

fn step_eyebrow_and_title(step: usize) -> (&'static str, &'static str, &'static str) {
    match step {
        0 => (
            "STEP 1 OF 3 · WELCOME & SECURITY",
            "Choose your allowed connections",
            concat!(
                "One switch governs Chat, connected coding tools, and background checks. ",
                "You can change it anytime from the sidebar pill or Settings."
            ),
        ),
        1 => (
            "STEP 2 OF 3 · ROUTE TOUR",
            "Seven spheres, one calm workspace",
            concat!(
                "Pick any sphere below to jump straight there with a non-blocking tour bar, ",
                "or press Next for keyboard shortcuts."
            ),
        ),
        _ => (
            "STEP 3 OF 3 · READY TO GO",
            "Quick keyboard shortcuts",
            concat!(
                "Move around Cloak without leaving the keyboard. Replay this walkthrough anytime ",
                "from Settings → Advanced or the Cloak Guide header."
            ),
        ),
    }
}

impl WorkspaceWindow {
    pub fn is_onboarding_open(&self) -> bool {
        self.onboarding.modal_open || self.onboarding.tour_open
    }

    pub fn replay_onboarding_and_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).locked {
            return;
        }
        if self.help_open {
            self.close_help_guide(window, cx);
        }
        self.dismiss_command_wheel(window, cx);
        self.dismiss_quick_bar(window, cx);
        self.close_transient_popovers();
        self.onboarding.open_replay();
        window.focus(&self.window_focus, cx);
        cx.notify();
    }

    fn onboarding_mode_disabled_reason(
        &self,
        sess: &AppSession,
        door: &DoorGatewaySnapshot,
        cx: &mut App,
    ) -> Option<&'static str> {
        if self.service.has_external_readonly_host() {
            Some("Read-only preview — connection mode cannot be changed here.")
        } else if self.is_any_break_ui_active(cx) {
            Some("BreakUI preview active — connection mode changes are paused.")
        } else if door.paranoid.enabled {
            Some("Paranoid Mode is currently on and locks this switch.")
        } else if sess.offline_session_enforced {
            Some("Offline Session is active — turn it off in Settings to change modes.")
        } else {
            None
        }
    }

    pub(crate) fn dismiss_onboarding_modal(
        &mut self,
        dismiss_tour: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.onboarding.modal_open = false;
        self.onboarding.selected_profile = None;
        self.onboarding.mode_error = None;
        self.onboarding.backdrop_press_started = false;
        if dismiss_tour {
            self.onboarding.tour_open = false;
        }
        self.persist_onboarding_flags(Some(true), dismiss_tour.then_some(true), cx);
        window.focus(&self.window_focus, cx);
        cx.notify();
    }

    /// Commits any staged Step 1 security profile change once on finish (since switching
    /// profiles triggers the service's intentional hard-lock teardown to refresh session epoch),
    /// then persists onboarding flags and optionally launches the inline Route Tour.
    fn finish_onboarding(
        &mut self,
        dismiss_tour: bool,
        start_tour_idx: Option<usize>,
        dest_override: Option<CloakDestination>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sess = self.session.read(cx).clone();
        if sess.locked || self.is_any_break_ui_active(cx) {
            self.onboarding.close_for_lock();
            cx.notify();
            return;
        }
        let staged = self
            .onboarding
            .selected_profile
            .filter(|&p| p != sess.security_profile);
        if let Some(prof) = staged {
            let door = self.service.door_gateway_snapshot();
            if let Some(reason) = self.onboarding_mode_disabled_reason(&sess, &door, cx) {
                self.onboarding.mode_error = Some(reason.to_owned());
                self.onboarding.step = 0;
                cx.notify();
                return;
            }
            if let Err(err) = self.set_security_profile_from_ui_checked(prof, cx) {
                self.onboarding.mode_error = Some(err);
                self.onboarding.step = 0;
                cx.notify();
                return;
            }
        }
        self.onboarding.modal_open = false;
        self.onboarding.selected_profile = None;
        self.onboarding.mode_error = None;
        self.onboarding.backdrop_press_started = false;
        let locked_now = self.session.read(cx).locked;
        if let Some(idx) = start_tour_idx {
            let clamped = idx.min(TOUR_ROUTES.len() - 1);
            self.onboarding.tour_index = clamped;
            self.onboarding.tour_open = !locked_now;
            self.return_link = None;
            self.close_transient_popovers();
        } else if dismiss_tour {
            self.onboarding.tour_open = false;
        }
        self.persist_onboarding_flags_inner(Some(true), Some(dismiss_tour), staged.is_some(), cx);
        if !locked_now && let Some(dest) = dest_override {
            self.return_link = None;
            self.close_transient_popovers();
            let _ = self.navigate_destination(dest, window, cx);
        } else if !locked_now && let Some(idx) = start_tour_idx {
            let clamped = idx.min(TOUR_ROUTES.len() - 1);
            let _ = self.navigate_destination(TOUR_ROUTES[clamped].destination(), window, cx);
        } else {
            window.focus(&self.window_focus, cx);
        }
        cx.notify();
    }

    fn start_tour_at_index(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let clamped = idx.min(TOUR_ROUTES.len() - 1);
        let dest = TOUR_ROUTES[clamped].destination();
        self.onboarding.modal_open = false;
        self.onboarding.tour_open = true;
        self.onboarding.tour_index = clamped;
        self.return_link = None;
        self.close_transient_popovers();
        let _ = self.navigate_destination(dest, window, cx);
        cx.notify();
    }

    fn step_route_tour(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let len = TOUR_ROUTES.len();
        let hidden = self.settings_hidden_spheres(cx);
        let current = self.onboarding.active_index(self.active_sphere);
        let mut next = current;
        for offset in 1..=len {
            let candidate = if delta >= 0 {
                (current + offset) % len
            } else {
                (current + len - (offset % len)) % len
            };
            let sphere = TOUR_ROUTES[candidate].sphere;
            if sphere == CloakSphere::Chat || !hidden.contains(sphere.id()) {
                next = candidate;
                break;
            }
        }
        self.onboarding.tour_index = next;
        self.return_link = None;
        self.close_transient_popovers();
        let _ = self.navigate_destination(TOUR_ROUTES[next].destination(), window, cx);
        cx.notify();
    }

    fn dismiss_route_tour(&mut self, cx: &mut Context<Self>) {
        self.onboarding.tour_open = false;
        self.persist_onboarding_flags(None, Some(true), cx);
        cx.notify();
    }

    pub(crate) fn render_route_tour_strip(
        &self,
        door_port: u16,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.onboarding.tour_open
            || self.onboarding.modal_open
            || self.help_open
            || self.session.read(cx).locked
        {
            return None;
        }
        let idx = self.onboarding.active_index(self.active_sphere);
        let spec = &TOUR_ROUTES[idx];
        let example_text = spec.example_for_port(door_port);
        let on_settings = self.active_sphere == CloakSphere::Settings;
        let accent = rgb(NoticeTone::InfoBlue.border_hex(cx.theme().is_dark()));

        Some(
            h_flex()
                .id("route-tour-strip")
                .w_full()
                .min_w_0()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg(cx.theme().secondary)
                .border_b_1()
                .border_color(accent)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py(px(1.))
                                .rounded_sm()
                                .border_1()
                                .border_color(accent)
                                .text_size(px(10.))
                                .font_semibold()
                                .child(format!(
                                    "Tour {}/{} · {}",
                                    idx + 1,
                                    TOUR_ROUTES.len(),
                                    spec.name
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(140.))
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(example_text),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .items_center()
                        .when(on_settings, |el| {
                            el.child(
                                Button::new("route-tour-resume")
                                    .xsmall()
                                    .ghost()
                                    .label(format!("Open {}", spec.name))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.start_tour_at_index(idx, window, cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new("route-tour-prev")
                                .xsmall()
                                .ghost()
                                .label("Previous")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.step_route_tour(-1, window, cx);
                                })),
                        )
                        .child(
                            Button::new("route-tour-next")
                                .xsmall()
                                .ghost()
                                .label("Next")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.step_route_tour(1, window, cx);
                                })),
                        )
                        .child(
                            Button::new("route-tour-done")
                                .xsmall()
                                .primary()
                                .label("Done")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dismiss_route_tour(cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn render_onboarding_modal(
        &self,
        door: &DoorGatewaySnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.onboarding.modal_open || self.session.read(cx).locked {
            return None;
        }
        let step = self.onboarding.step.min(TOTAL_STEPS - 1);
        let (eyebrow, step_title, step_sub) = step_eyebrow_and_title(step);
        let door_port = door.bound_port.unwrap_or(door.configured_port);
        let body = match step {
            0 => self.render_onboarding_step_modes(door, cx),
            1 => self.render_onboarding_step_routes(door_port, cx),
            _ => self.render_onboarding_step_shortcuts(cx),
        };
        let dots = h_flex()
            .gap_1p5()
            .items_center()
            .children((0..TOTAL_STEPS).map(|i| {
                let active = i == step;
                let color = if active {
                    cx.theme().primary
                } else {
                    cx.theme().muted_foreground.opacity(0.35)
                };
                Button::new(("onboarding-step-dot", i))
                    .xsmall()
                    .ghost()
                    .px(px(3.))
                    .py(px(3.))
                    .accessibility_label(format!("Step {} of {TOTAL_STEPS}", i + 1))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.onboarding.step = i;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(if active { 14. } else { 7. }))
                            .h(px(7.))
                            .rounded_full()
                            .bg(color),
                    )
            }));

        let card = v_flex()
            .id("onboarding-modal-card")
            .w_full()
            .max_w(px(580.))
            .max_h_full()
            .min_w_0()
            .rounded(px(14.))
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.onboarding.backdrop_press_started = false;
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.onboarding.backdrop_press_started = false;
                    cx.stop_propagation();
                }),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px_5()
                    .pt_4()
                    .pb_3()
                    .gap_3()
                    .items_start()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .font_semibold()
                                    .text_color(cx.theme().primary)
                                    .child(eyebrow),
                            )
                            .child(
                                div()
                                    .text_lg()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child("Welcome to Cloak"),
                            )
                            .child(quiet_value("Local AI. Cloud power. Private money.", cx)),
                    )
                    .child(
                        Button::new("onboarding-close")
                            .xsmall()
                            .ghost()
                            .accessibility_label("Close welcome guide")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dismiss_onboarding_modal(true, window, cx);
                            }))
                            .child(lucide_icon(LucideIcon::X, 14.0)),
                    ),
            )
            .child(
                clamped_sheet("onboarding-modal-scroll", window)
                    .flex_1()
                    .min_h(px(80.))
                    .px_5()
                    .py_3p5()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(cx.theme().foreground)
                                    .child(step_title),
                            )
                            .child(quiet_value(step_sub, cx)),
                    )
                    .child(body),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px_5()
                    .py_3()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .when(step > 0, |el| {
                                el.child(
                                    Button::new("onboarding-back")
                                        .xsmall()
                                        .ghost()
                                        .label("Back")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.onboarding.step =
                                                this.onboarding.step.saturating_sub(1);
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("onboarding-skip")
                                    .xsmall()
                                    .ghost()
                                    .label("Skip")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_onboarding_modal(true, window, cx);
                                    })),
                            ),
                    )
                    .child(dots)
                    .child(if step + 1 < TOTAL_STEPS {
                        h_flex().child(
                            Button::new("onboarding-next")
                                .xsmall()
                                .primary()
                                .label("Next")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.onboarding.step =
                                        (this.onboarding.step + 1).min(TOTAL_STEPS - 1);
                                    cx.notify();
                                })),
                        )
                    } else {
                        let show_pair_phone = !self
                            .settings_hidden_spheres(cx)
                            .contains(CloakSphere::Regents.id());
                        h_flex()
                            .min_w_0()
                            .max_w_full()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .when(show_pair_phone, |el| {
                                el.child(
                                    Button::new("onboarding-pair-phone")
                                        .xsmall()
                                        .ghost()
                                        .label("Pair Phone")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.finish_onboarding(
                                                true,
                                                None,
                                                Some(CloakDestination::regents(
                                                    RegentsSubRoute::Companion,
                                                )),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .child(
                                Button::new("onboarding-start-tour")
                                    .xsmall()
                                    .ghost()
                                    .label("Start Tour")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.finish_onboarding(false, Some(0), None, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("onboarding-get-started")
                                    .xsmall()
                                    .primary()
                                    .label("Get Started")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.finish_onboarding(true, None, None, window, cx);
                                    })),
                            )
                    }),
            );

        Some(
            div()
                .id("onboarding-modal-backdrop")
                .absolute()
                .inset_0()
                .size_full()
                .occlude()
                .bg(hsla(0., 0., 0., 0.36))
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.onboarding.backdrop_press_started = true;
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        if std::mem::take(&mut this.onboarding.backdrop_press_started) {
                            this.dismiss_onboarding_modal(true, window, cx);
                        }
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    fn render_onboarding_step_modes(
        &self,
        door: &DoorGatewaySnapshot,
        cx: &mut Context<Self>,
    ) -> Div {
        let sess = self.session.read(cx).clone();
        let disabled_note = self.onboarding_mode_disabled_reason(&sess, door, cx);
        let disabled = disabled_note.is_some();
        let chosen = self
            .onboarding
            .selected_profile
            .filter(|_| !disabled)
            .unwrap_or(sess.security_profile);
        let pending_note = (chosen != sess.security_profile && !disabled).then(|| {
            format!(
                concat!(
                    "Switching to {} applies when you finish setup and locks Cloak once ",
                    "to refresh session security."
                ),
                mode_title(chosen)
            )
        });
        let tor_note = if chosen == SecurityProfile::AnonCloud {
            if door.cover_traffic.tor_available {
                Some("Tor status: SOCKS5 connected.")
            } else {
                Some(concat!(
                    "Tor status: not running — Tor-routed cloud requests are blocked ",
                    "until Tor is running."
                ))
            }
        } else {
            None
        };
        let mode_error = self.onboarding.mode_error.clone();

        v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .children(MODE_CHOICES.iter().map(|choice| {
                let selected = chosen == choice.profile;
                let prof = choice.profile;
                let border = if selected {
                    cx.theme().primary
                } else {
                    cx.theme().border
                };
                h_flex()
                    .w_full()
                    .min_w_0()
                    .p_2p5()
                    .gap_2()
                    .items_start()
                    .justify_between()
                    .flex_wrap()
                    .rounded(px(10.))
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(160.))
                            .max_w_full()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(cx.theme().foreground)
                                            .child(choice.title),
                                    )
                                    .child(quiet_value(choice.badge, cx)),
                            )
                            .child(quiet_value(choice.summary, cx)),
                    )
                    .child({
                        let mut b = Button::new(choice.id)
                            .xsmall()
                            .disabled(disabled)
                            .label(if selected { "Selected" } else { "Use" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if disabled {
                                    return;
                                }
                                this.onboarding.selected_profile = Some(prof);
                                this.onboarding.mode_error = None;
                                cx.notify();
                            }));
                        b = if selected { b.primary() } else { b.ghost() };
                        b
                    })
            }))
            .when_some(disabled_note, |el, note| el.child(quiet_value(note, cx)))
            .when_some(tor_note, |el, note| el.child(quiet_value(note, cx)))
            .when_some(pending_note, |el, note| el.child(quiet_value(note, cx)))
            .when_some(mode_error, |el, err| {
                el.child(div().text_xs().text_color(cx.theme().danger).child(err))
            })
    }

    fn render_onboarding_step_routes(&self, door_port: u16, cx: &mut Context<Self>) -> Div {
        let hidden = self.settings_hidden_spheres(cx);
        let mut visible: Vec<(usize, &TourRouteSpec)> = TOUR_ROUTES
            .iter()
            .enumerate()
            .filter(|(_, r)| r.sphere == CloakSphere::Chat || !hidden.contains(r.sphere.id()))
            .collect();
        if visible.is_empty() {
            visible = TOUR_ROUTES.iter().enumerate().collect();
        }
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .children(visible.into_iter().map(|(idx, route)| {
                let shortcut = route.shortcut_label();
                let example_text = route.example_for_port(door_port);
                h_flex()
                    .w_full()
                    .min_w_0()
                    .p_2p5()
                    .gap_2()
                    .items_start()
                    .justify_between()
                    .flex_wrap()
                    .rounded(px(10.))
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(160.))
                            .max_w_full()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(cx.theme().foreground)
                                            .child(format!("{} · {}", route.name, route.headline)),
                                    )
                                    .child(quiet_value(shortcut, cx)),
                            )
                            .child(quiet_value(example_text, cx)),
                    )
                    .child(
                        h_flex()
                            .min_w_0()
                            .max_w_full()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .when(route.sphere == CloakSphere::Regents, |el| {
                                el.child(
                                    Button::new("onboarding-pair-phone-step2")
                                        .xsmall()
                                        .ghost()
                                        .label("Pair Phone")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.finish_onboarding(
                                                true,
                                                None,
                                                Some(CloakDestination::regents(
                                                    RegentsSubRoute::Companion,
                                                )),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .child(
                                Button::new(format!("onboarding-go-{}", route.id))
                                    .xsmall()
                                    .ghost()
                                    .label(format!("Go to {}", route.name))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.finish_onboarding(false, Some(idx), None, window, cx);
                                    })),
                            ),
                    )
            }))
    }

    fn render_onboarding_step_shortcuts(&self, cx: &mut Context<Self>) -> Div {
        let db_path = self.service.db_path();
        let popout_key = crate::spheres::settings::shortcut_display_for(
            &self.window_id,
            &db_path,
            "pop_out_chat",
            cx,
        );
        let quick_bar_key = crate::spheres::settings::shortcut_display_for(
            &self.window_id,
            &db_path,
            "quick_bar",
            cx,
        );
        let wheel_key = crate::spheres::settings::shortcut_display_for(
            &self.window_id,
            &db_path,
            "command_wheel",
            cx,
        );
        let (spheres_key, nav_key) = if cfg!(target_os = "macos") {
            ("⌘⌥1–7", "⌘[ · ⌘, · Esc")
        } else {
            ("Ctrl+Alt+1–7", "Ctrl+[ · Ctrl+, · Esc")
        };
        let rows = [
            (
                spheres_key.to_owned(),
                "Switch spheres",
                "Jump between Chat, Local, Cloud, Apps, Private Funds, Work, and Regents.",
            ),
            (
                "F1".to_owned(),
                "Offline Help",
                "Open the bundled Cloak Guide offline anytime with instant search.",
            ),
            (
                popout_key,
                "Pop-Out Chat",
                "Open the active conversation in a separate window, or dock it back.",
            ),
            (
                format!("{quick_bar_key} · {wheel_key}"),
                "Quick Bar & Command Wheel",
                "Launch quick actions or the 6-sector wheel (customize in Settings → Shortcuts).",
            ),
            (
                nav_key.to_owned(),
                "Back, Settings & Dismiss",
                "Follow return links, open Settings, or close open popovers and modals.",
            ),
        ];
        let live_profile = self.session.read(cx).security_profile;
        let pending_note = self
            .onboarding
            .selected_profile
            .filter(|&p| p != live_profile)
            .map(|p| {
                format!(
                    concat!(
                        "Finishing applies {} (locking Cloak once to refresh session security). ",
                        "Skip keeps {}."
                    ),
                    mode_title(p),
                    mode_title(live_profile)
                )
            });
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .children(rows.into_iter().map(|(keys, title, desc)| {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .gap_3()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .rounded(px(10.))
                    .bg(cx.theme().secondary)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(160.))
                            .max_w_full()
                            .gap_0p5()
                            .child(div().text_xs().font_semibold().child(title))
                            .child(quiet_value(desc, cx)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(cx.theme().background)
                            .border_1()
                            .border_color(cx.theme().border)
                            .text_xs()
                            .font_medium()
                            .child(keys),
                    )
            }))
            .when_some(pending_note, |el, note| el.child(quiet_value(note, cx)))
    }
}
