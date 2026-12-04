//! Dictionary: the hotwords StepFun biases recognition towards, and spoken shortcuts.

use rune::{El, col, el, row, text};
use rune_kit::{Button, ControlSize, IconButton, IconButtonVariant, TextInput};

use super::super::model::{DashboardState, HOTWORDS_MAX, HOTWORDS_REALTIME, HotwordProblem, HotwordRow, ShortcutRow};
use super::super::parts::{Paint, anim, blue_tag, card, card_header, hairline, yellow_tag};
use super::page;
use crate::theme::{StepPalette, icons, ty};

pub(super) fn view(s: &DashboardState, paint: &Paint) -> El {
    page(
        &paint.p,
        "dictionary",
        "Dictionary",
        "Teach StepAudio your names and jargon, and give long phrases a short spoken trigger.",
        None,
        vec![hotwords(s, paint), shortcuts(s, paint)],
    )
}

fn hotwords(s: &DashboardState, paint: &Paint) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let n = s.hotwords.len();
    let count = if n <= HOTWORDS_REALTIME {
        blue_tag(p, &format!("{n} / {HOTWORDS_REALTIME} real-time"))
    } else {
        yellow_tag(p, &format!(">{HOTWORDS_REALTIME} commit-rerun · {n} / {HOTWORDS_MAX}"))
    };
    let problem = s.hotword_problem();
    let mut c = card(p)
        .key("hotwords")
        .child(
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .child(card_header(
                    p,
                    "StepFun hotwords",
                    Some("The first 30 bias recognition as you speak. Past 30, StepMurmur re-runs each commit with the full list, up to 1000."),
                ))
                .child(count.key("hotword-count")),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    TextInput::new(&s.drafts.hotword)
                        .on_edit(|s: &mut DashboardState| &mut s.drafts.hotword)
                        .placeholder("Add a name, product or acronym")
                        .label("New hotword")
                        .width(None)
                        .invalid(matches!(problem, Some(HotwordProblem::Duplicate | HotwordProblem::Full)))
                        .on_submit(|s: &mut DashboardState, _| s.submit_hotword())
                        .build(k)
                        .key("hotword-input")
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(
                    Button::new("Add")
                        .icon(&icons::PLUS)
                        .disabled(problem.is_some())
                        .on_press(|s: &mut DashboardState| s.submit_hotword())
                        .build(k)
                        .key("add-hotword"),
                ),
        );
    if let Some(problem @ (HotwordProblem::Duplicate | HotwordProblem::Full)) = problem {
        c = c.child(anim::reveal_up(
            text(problem.message()).key("hotword-problem").role("alert").font(ty::CAPTION).color(p.danger),
        ));
    }
    if s.hotwords.is_empty() {
        c.child(text("No hotwords yet. Add the names you say that StepAudio gets wrong.").font(ty::BODY).color(p.ink_tertiary))
    } else {
        c.child(
            row()
                .key("hotword-list")
                .role("list")
                .w_full()
                .gap(6.0)
                .flex_wrap()
                .children(s.hotwords.iter().enumerate().map(|(i, h)| hotword_pill(p, i, h))),
        )
    }
}

fn hotword_pill(p: &StepPalette, i: usize, h: &HotwordRow) -> El {
    let word = h.word.clone();
    anim::pop_subtle(
        row()
            .key(format!("hotword-{i}"))
            .role("listitem")
            .h(26.0)
            .pl(10.0)
            .pr(3.0)
            .gap(2.0)
            .center_y()
            .radius(13.0)
            .fill(p.cloud_mist)
            .border(1.0, p.border)
            .child(text(&h.word).font(ty::CAPTION).color(p.ink))
            .child(anim::tactile(
                el().key("remove")
                    .role("button")
                    .label(format!("Remove {}", h.word))
                    .focusable(true)
                    .size(20.0, 20.0)
                    .radius(10.0)
                    .center()
                    .hover(p.hover())
                    .press(p.pressed())
                    .on_press(move |s: &mut DashboardState| s.remove_hotword(&word))
                    .child(rune::icon(&icons::X, 11.0).color(p.ink_tertiary).a11y_hidden()),
            )),
    )
}

fn shortcuts(s: &DashboardState, paint: &Paint) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let field = |edit, on_edit: fn(&mut DashboardState) -> &mut rune::TextEdit, placeholder: &str, label: &str, key: &str| {
        TextInput::new(edit)
            .on_edit(on_edit)
            .placeholder(placeholder)
            .label(label)
            .width(None)
            .on_submit(|s: &mut DashboardState, _| s.submit_shortcut())
            .build(k)
            .key(key)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
    };
    let mut c = card(p)
        .key("shortcuts")
        .child(card_header(p, "Spoken shortcuts", Some("Say the trigger and StepMurmur types the replacement.")))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(field(&s.drafts.shortcut_trigger, |s| &mut s.drafts.shortcut_trigger, "Trigger, like my email", "Trigger", "shortcut-trigger"))
                .child(field(
                    &s.drafts.shortcut_replacement,
                    |s| &mut s.drafts.shortcut_replacement,
                    "Replacement",
                    "Replacement",
                    "shortcut-replacement",
                ))
                .child(
                    Button::new("Add")
                        .icon(&icons::PLUS)
                        .disabled(!s.can_add_shortcut())
                        .on_press(|s: &mut DashboardState| s.submit_shortcut())
                        .build(k)
                        .key("add-shortcut"),
                ),
        );
    if s.shortcuts.is_empty() {
        return c.child(text("No shortcuts yet.").font(ty::BODY).color(p.ink_tertiary));
    }
    let mut list = col().key("shortcut-list").role("list").w_full();
    for (i, row) in s.shortcuts.iter().enumerate() {
        if i > 0 {
            list = list.child(hairline(p));
        }
        list = list.child(shortcut_row(paint, row));
    }
    c = c.child(list);
    c
}

fn shortcut_row(paint: &Paint, sc: &ShortcutRow) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let id = sc.id.clone();
    anim::reveal_up(
        row()
            .key(format!("shortcut-{}", sc.id))
        .role("listitem")
        .w_full()
        .gap(12.0)
        .py(8.0)
        .center_y()
        .child(
            row()
                .h(22.0)
                .px(8.0)
                .center_y()
                .radius(4.0)
                .fill(p.cloud_mist)
                .child(text(&sc.trigger).font(ty::MONO).color(p.ink)),
        )
        .child(text(&sc.replacement).font(ty::BODY).color(p.ink_secondary).grow(1.0).shrink().min_w(0.0).truncate())
        .child(
            IconButton::new(&icons::TRASH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(format!("Delete {}", sc.trigger))
                .on_press(move |s: &mut DashboardState| s.remove_shortcut(&id))
                .build(k)
                .key("delete"),
        ),
    )
}
