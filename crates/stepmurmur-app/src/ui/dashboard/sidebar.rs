//! The sidebar: the Step mark, the five tabs, and a status card with the Dictate button.

use rune::{Current, El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Keybind};

use super::super::model::{Choice, ConnectionStatus, DashboardState, NavTab, UiAction};
use super::super::parts::{Paint, anim, dot, eyebrow, glyph, pulse_dot};
use super::SIDEBAR_WIDTH;
use crate::theme::{StepPalette, icons, ty};

pub(super) fn view(s: &DashboardState, paint: &Paint) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let brand = row()
        .key("brand")
        .gap(10.0)
        .center_y()
        .px(6.0)
        .pb(20.0)
        .child(glyph(&icons::STEP_MARK, 28.0, p.ink))
        .child(
            col()
                .child(text("StepMurmur").font(ty::BRAND).color(p.ink))
                .child(text("for StepFun AI").font(ty::CAPTION).color(p.ink_tertiary)),
        );
    let nav = col()
        .key("nav")
        .role("navigation")
        .label("Sections")
        .w_full()
        .gap(2.0)
        .children(NavTab::ALL.iter().map(|&tab| nav_item(p, tab, s.tab == tab)));
    let settings = &s.settings;
    let (status_color, status) = match &s.connection {
        ConnectionStatus::Connected { .. } => (p.success, "Connected"),
        ConnectionStatus::Testing => (p.signal_blue, "Testing"),
        ConnectionStatus::Failed { .. } => (p.danger, "Offline"),
        ConnectionStatus::Untested if s.api_key_saved => (p.ink_tertiary, "Not tested"),
        ConnectionStatus::Untested => (p.danger, "No API key"),
    };
    let card = col()
        .key("status-card")
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(8.0)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(eyebrow("Speech model", p.ink_tertiary))
        .child(text(settings.asr_mode.model()).key("asr-model").font(ty::TITLE).color(p.ink))
        .child(
            row()
                .key("channel")
                .w_full()
                .gap(6.0)
                .center_y()
                .child(if matches!(s.connection, ConnectionStatus::Testing) {
                    pulse_dot(status_color, 6.0).key("status-dot")
                } else {
                    dot(status_color, 6.0).key("status-dot")
                })
                .child(text(settings.channel.plan()).font(ty::CAPTION).color(p.ink_secondary))
                .child(text("·").font(ty::CAPTION).color(p.ink_tertiary))
                .child(text(status).font(ty::CAPTION).color(p.ink_secondary).grow(1.0).shrink().truncate()),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    Button::new("Dictate")
                        .variant(ButtonVariant::Submit)
                        .icon(&icons::MIC)
                        .help(format!("Start dictation  {}", settings.dictate_hotkey.label()))
                        .on_press(|s: &mut DashboardState| s.emit(UiAction::StartDictation))
                        .build(k)
                        .key("dictate")
                        .grow(1.0),
                )
                .child(Keybind::new(&[settings.dictate_hotkey.keycap()]).build(k)),
        );
    col()
        .key("sidebar")
        .w(SIDEBAR_WIDTH)
        .h_full()
        .min_h(0.0)
        .px(12.0)
        .pt(20.0)
        .pb(12.0)
        .fill(if p.dark { p.surface } else { p.paper })
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border)
        .child(brand)
        .child(nav)
        .child(el().grow(1.0))
        .child(card)
}

fn nav_icon(tab: NavTab) -> &'static rune::Icon {
    match tab {
        NavTab::History => &icons::CLOCK,
        NavTab::VoiceEdit => &icons::SPARKLES,
        NavTab::Dictionary => &icons::BOOK,
        NavTab::Presets => &icons::SLIDERS,
        NavTab::Settings => &icons::SETTINGS,
    }
}

/// The key a tab's sidebar item and page share a stem with, e.g. `nav-voice-edit`.
fn nav_key(tab: NavTab) -> String {
    format!("nav-{}", tab.label().to_lowercase().replace(' ', "-"))
}

fn nav_item(p: &StepPalette, tab: NavTab, active: bool) -> El {
    let ink = if active { p.ink } else { p.ink_secondary };
    let mut item = anim::tactile_card(
        row()
            .key(nav_key(tab))
            .role("button")
            .label(tab.label())
            .focusable(true)
            .w_full()
            .h(34.0)
            .pl(10.0)
            .pr(8.0)
            .gap(10.0)
            .center_y()
            .radius(6.0)
            .hover(p.hover())
            .press(p.pressed())
            .on_press(move |s: &mut DashboardState| s.tab = tab)
            .child(glyph(nav_icon(tab), 16.0, if active { p.signal_blue } else { p.ink_tertiary }))
            .child(text(tab.label()).font(ty::LABEL).color(ink).grow(1.0).shrink().truncate().a11y_hidden()),
    );
    if active {
        let fill = if p.dark { p.surface_raised } else { p.surface };
        item = item.current(Current::Page).fill(fill).border(1.0, p.border).child(
            dot(p.signal_blue, 6.0)
                .key("nav-active-dot")
                .matched("nav-active-dot")
                .matched_in_place()
                .matched_motion(anim::GLIDE),
        );
    }
    item
}
