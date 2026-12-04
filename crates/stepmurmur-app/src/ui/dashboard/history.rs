//! History: the usage strip and every take, newest first.

use rune::{Align, El, Transition, col, el, row, text};
use rune_kit::{Badge, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, TextInput};

use super::super::model::{Choice, DashboardState, TakeRow, UiAction, UsageSummary};
use super::super::parts::{Paint, anim, card, chip, eyebrow, glyph};
use super::page;
use crate::theme::{StepPalette, icons, ty};

pub(super) fn view(s: &DashboardState, paint: &Paint) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let search = TextInput::new(&s.drafts.search)
        .on_edit(|s: &mut DashboardState| &mut s.drafts.search)
        .leading_icon(&icons::SEARCH)
        .placeholder("Search takes")
        .label("Search takes")
        .width(Some(240.0))
        .build(k)
        .key("search");
    let query = s.drafts.search.text.trim().to_lowercase();
    let takes: Vec<&TakeRow> = s.takes.iter().filter(|t| query.is_empty() || matches(t, &query)).collect();
    let mut cards = vec![metrics(p, &s.usage)];
    if takes.is_empty() {
        cards.push(empty(p, s.takes.is_empty(), s.drafts.search.text.trim(), s.settings.dictate_hotkey.label()));
    } else {
        cards.extend(takes.into_iter().map(|t| take_card(s, paint, t)));
    }
    page(p, "history", "History", "Every take, newest first. Paste one again, or check what StepAudio heard.", Some(search), cards)
}

fn matches(t: &TakeRow, query: &str) -> bool {
    [&t.text, &t.app, &t.preset].iter().any(|f| f.to_lowercase().contains(query))
}

/// `9412` as `9,412`.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn metrics(p: &StepPalette, u: &UsageSummary) -> El {
    let cell = |key: &str, label: &str, value: String, first: bool| {
        col()
            .key(key)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(4.0)
            .px(20.0)
            .py(16.0)
            .border_sides([0.0, 0.0, 0.0, if first { 0.0 } else { 1.0 }], p.border)
            .child(eyebrow(label, p.ink_tertiary))
            .child(text(value).font(ty::METRIC).color(p.ink))
    };
    row()
        .key("metrics")
        .role("group")
        .label("Usage")
        .w_full()
        .fill(p.surface)
        .border(1.0, p.border)
        .radius(8.0)
        .child(cell("takes", "Takes", grouped(u.takes), true))
        .child(cell("words", "Words", grouped(u.words), false))
        .child(cell("latency", "Avg latency", format!("{} ms", u.avg_latency_ms), false))
}

fn empty(p: &StepPalette, no_takes: bool, query: &str, hotkey: &str) -> El {
    let (title, detail) = if no_takes {
        ("No takes yet".to_owned(), format!("Hold {hotkey} and speak. Each take lands here with the text StepMurmur pasted."))
    } else {
        (format!("No takes match \u{201C}{query}\u{201D}"), "Search the text, the app, or the preset.".to_owned())
    };
    card(p)
        .key("empty")
        .py(40.0)
        .center()
        .gap(10.0)
        .child(el().size(40.0, 40.0).radius(20.0).center().fill(p.cloud_mist).child(glyph(&icons::MIC, 18.0, p.ink_secondary)))
        .child(text(title).font(ty::HEADING).color(p.ink))
        .child(text(detail).font(ty::BODY).color(p.ink_secondary).wrap().max_w(360.0).align(Align::Center))
}

fn take_card(s: &DashboardState, paint: &Paint, t: &TakeRow) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let head = row()
        .key("meta")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(Badge::new(&t.app).build(k))
        .child(chip(p, &t.model))
        .child(chip(p, &t.preset))
        .child(el().grow(1.0))
        .child(text(&t.when).font(ty::MONO).color(p.ink_tertiary));
    let mut c = card(p)
        .key(format!("take-{}", t.id))
        .transition(Transition::scale(0.98).combined(Transition::opacity()))
        .transition_motion(anim::ENTER, anim::EXIT)
        .role("article")
        .label(format!("{} take at {}", t.app, t.when))
        .child(head)
        .child(text(&t.text).key("text").font(ty::BODY_LARGE).color(p.ink).wrap().w_full().selectable(true));
    let raw_shown = s.raw_visible.contains(&t.id);
    if let (Some(raw), true) = (&t.raw_text, raw_shown) {
        c = c.child(anim::reveal_up(
            col()
                .key("raw-text")
                .w_full()
                .gap(4.0)
                .padding(12.0)
                .radius(6.0)
                .fill(p.cloud_mist)
                .child(eyebrow("Heard", p.ink_tertiary))
                .child(text(raw).font(ty::BODY).color(p.ink_secondary).wrap().w_full().selectable(true)),
        ));
    }
    let small = |label: &str, icon| Button::new(label).icon(icon).control_size(ControlSize::Small);
    let mut footer = row()
        .key("actions")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            text(format!("{} words · {} ms", t.word_count, t.latency_ms))
                .font(ty::MONO)
                .color(p.ink_tertiary)
                .grow(1.0)
                .shrink()
                .truncate(),
        );
    if t.raw_text.is_some() {
        let id = t.id.clone();
        footer = footer.child(
            Button::new(if raw_shown { "Hide raw" } else { "Show raw" })
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .expanded(raw_shown)
                .on_press(move |s: &mut DashboardState| s.toggle_raw(&id))
                .build(k)
                .key("raw"),
        );
    }
    let (copy, paste, delete) = (t.id.clone(), t.id.clone(), t.id.clone());
    footer = footer
        .child(
            small("Copy", &icons::COPY)
                .on_press(move |s: &mut DashboardState| s.emit(UiAction::CopyTake { id: copy.clone() }))
                .build(k)
                .key("copy"),
        )
        .child(
            small("Paste", &icons::PASTE)
                .on_press(move |s: &mut DashboardState| s.emit(UiAction::PasteTake { id: paste.clone() }))
                .build(k)
                .key("paste"),
        )
        .child(
            IconButton::new(&icons::TRASH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label("Delete take")
                .on_press(move |s: &mut DashboardState| s.delete_take(&delete))
                .build(k)
                .key("delete"),
        );
    c.child(footer)
}

#[cfg(test)]
mod tests {
    use super::grouped;

    #[test]
    fn groups_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(9_412), "9,412");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }
}
