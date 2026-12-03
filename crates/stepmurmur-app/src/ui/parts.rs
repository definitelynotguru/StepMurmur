//! Small Rainbrand building blocks the pill and dashboard share.

use rune::{Color, El, Icon, col, el, icon, row, text};
use rune_kit::Kit;

use crate::theme::{StepPalette, step_kit, ty};

/// The palette and kit one view paints with.
pub(crate) struct Paint {
    pub p: StepPalette,
    pub k: Kit,
}

impl Paint {
    pub fn new(dark: bool) -> Paint {
        Paint { p: StepPalette::for_mode(dark), k: step_kit(dark) }
    }
}

/// A white (or Night Surface) card with a 1 px hairline.
pub(crate) fn card(p: &StepPalette) -> El {
    col().w_full().fill(p.surface).border(1.0, p.border).radius(8.0).padding(20.0).gap(14.0)
}

/// A card's title, with an optional explanation under it.
pub(crate) fn card_header(p: &StepPalette, title: &str, detail: Option<&str>) -> El {
    let mut c = col().gap(2.0).grow(1.0).shrink().min_w(0.0).child(text(title).font(ty::HEADING).color(p.ink));
    if let Some(d) = detail {
        c = c.child(text(d).font(ty::CAPTION).color(p.ink_secondary).wrap().w_full());
    }
    c
}

/// An uppercase monospace eyebrow.
pub(crate) fn eyebrow(label: &str, color: Color) -> El {
    text(label.to_uppercase()).font(ty::EYEBROW).color(color)
}

/// A small badge: `ink` text on `fill`.
pub(crate) fn tag(label: &str, ink: Color, fill: Color) -> El {
    row()
        .role("status")
        .label(label)
        .h(18.0)
        .px(6.0)
        .center()
        .radius(4.0)
        .fill(fill)
        .child(text(label).font(ty::TAG).color(ink).a11y_hidden())
}

/// The Maker Yellow marker badge.
pub(crate) fn yellow_tag(p: &StepPalette, label: &str) -> El {
    tag(label, p.ink_black, p.maker_yellow)
}

/// The Signal Blue state badge.
pub(crate) fn blue_tag(p: &StepPalette, label: &str) -> El {
    tag(label, p.link(), p.signal_blue.alpha(0.14))
}

/// A quiet metadata chip.
pub(crate) fn chip(p: &StepPalette, label: &str) -> El {
    row()
        .h(22.0)
        .px(8.0)
        .center()
        .radius(5.0)
        .fill(p.cloud_mist)
        .border(1.0, p.border)
        .child(text(label).font(ty::CAPTION).color(p.ink_secondary))
}

/// A round status dot.
pub(crate) fn dot(color: Color, size: f32) -> El {
    el().size(size, size).radius(size / 2.0).fill(color).a11y_hidden()
}

pub(crate) fn glyph(i: &'static Icon, size: f32, color: Color) -> El {
    icon(i, size).color(color).a11y_hidden()
}

/// A settings row: title and explanation on the left, the control on the right.
pub(crate) fn setting_row(p: &StepPalette, key: &str, title: &str, detail: &str, control: El) -> El {
    row()
        .key(key)
        .w_full()
        .gap(16.0)
        .center_y()
        .py(12.0)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text(title).font(ty::LABEL).color(p.ink))
                .child(text(detail).font(ty::CAPTION).color(p.ink_secondary).wrap().w_full()),
        )
        .child(control)
}

/// A 1 px hairline across its column.
pub(crate) fn hairline(p: &StepPalette) -> El {
    el().h(1.0).w_full().fill(p.border).a11y_hidden()
}
