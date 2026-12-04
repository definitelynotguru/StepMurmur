//! The dashboard window: a Paper White sidebar of tabs beside the page the tab shows.

mod dictionary;
mod history;
mod presets;
mod settings;
mod sidebar;
mod voice_edit;

use rune::{Cx, El, ScrollSpec, Transition, col, row, text};

use super::model::{DashboardState, NavTab, ThemeMode};
use super::parts::Paint;
use crate::theme::{StepPalette, ty};

pub const SIDEBAR_WIDTH: f32 = 220.0;

pub fn view_dashboard(s: &DashboardState, cx: &mut Cx<DashboardState>) -> El {
    // Only ever turn it on: `false` would override a host that already asks for reduced motion.
    if s.settings.reduce_motion {
        cx.reduced_motion(true);
    }
    let dark = match s.settings.theme {
        ThemeMode::System => cx.system_dark(),
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
    };
    let paint = Paint::new(dark);
    let mut layer = Vec::new();
    let page = match s.tab {
        NavTab::History => history::view(s, &paint),
        NavTab::VoiceEdit => voice_edit::view(s, &paint),
        NavTab::Dictionary => dictionary::view(s, &paint),
        NavTab::Presets => presets::view(s, &paint),
        NavTab::Settings => settings::view(s, &paint, &mut layer),
    };
    let body = row()
        .key("dashboard")
        .fill(paint.p.canvas)
        .child(sidebar::view(s, &paint))
        .child(col().key("main").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).child(page));
    rune_kit::root(body, layer)
}

/// A tab's page: an editorial header over a scrolling column of cards.
fn page(p: &StepPalette, key: &str, title: &str, detail: &str, aside: Option<El>, cards: Vec<El>) -> El {
    let mut header = row().key("header").w_full().gap(16.0).center_y().px(40.0).pt(32.0).pb(20.0).child(
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(4.0)
            .child(text(title).role("heading").font(ty::DISPLAY).color(p.ink))
            .child(text(detail).font(ty::BODY).color(p.ink_secondary).wrap().w_full()),
    );
    if let Some(aside) = aside {
        header = header.child(aside);
    }
    col().key(key).transition(Transition::none()).w_full().h_full().min_h(0.0).child(header).child(
        col()
            .key("scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .px(40.0)
            .pb(40.0)
            .gap(16.0)
            .children(cards),
    )
}
