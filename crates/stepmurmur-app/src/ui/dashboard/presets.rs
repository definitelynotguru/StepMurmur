//! Presets: how the LLM rewrites a transcript before it is pasted.

use rune::{El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, TextArea, TextInput};

use super::super::model::{DashboardState, PresetRow};
use super::super::parts::{Paint, anim, blue_tag, card, card_header, chip, eyebrow};
use super::page;
use crate::theme::{StepPalette, icons, ty};

pub(super) fn view(s: &DashboardState, paint: &Paint) -> El {
    let list = col()
        .key("preset-list")
        .role("radiogroup")
        .label("Active preset")
        .w_full()
        .gap(10.0)
        .children(s.presets.iter().map(|preset| tile(paint, preset, s.settings.active_preset == preset.id)));
    let detail = format!("{} rewrites each take with the active preset before StepMurmur pastes it.", s.settings.llm_model.display());
    page(&paint.p, "presets", "Presets", &detail, None, vec![list, create(s, paint)])
}

fn radio(p: &StepPalette, on: bool) -> El {
    let ring = el().size(16.0, 16.0).radius(8.0).center().border(1.5, if on { p.signal_blue } else { p.border_strong });
    if on {
        ring.child(
            el().key("preset-radio-dot")
                .matched("preset-radio-dot")
                .matched_in_place()
                .matched_motion(anim::GLIDE)
                .size(8.0, 8.0)
                .radius(4.0)
                .fill(p.signal_blue),
        )
    } else {
        ring
    }
    .a11y_hidden()
}

fn tile(paint: &Paint, preset: &PresetRow, active: bool) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let select = preset.id.clone();
    let mut head = row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(radio(p, active))
        .child(text(&preset.name).font(ty::HEADING).color(p.ink).grow(1.0).shrink().min_w(0.0).truncate());
    if active {
        head = head.child(anim::pop_subtle(blue_tag(p, "ACTIVE").key("active-tag")));
    }
    head = if preset.builtin {
        head.child(chip(p, "Built-in"))
    } else {
        let id = preset.id.clone();
        head.child(
            IconButton::new(&icons::TRASH)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label(format!("Delete {}", preset.name))
                .on_press(move |s: &mut DashboardState| s.delete_preset(&id))
                .build(k)
                .key("delete"),
        )
    };
    anim::tactile_card(
        col()
            .key(format!("preset-{}", preset.id))
            .role("radio")
            .label(&preset.name)
            .checked(active)
            .focusable(true)
            .w_full()
            .padding(16.0)
            .gap(6.0)
            .radius(8.0)
            .fill(p.surface)
            .border(1.0, if active { p.signal_blue } else { p.border })
            .on_press(move |s: &mut DashboardState| s.select_preset(&select))
            .child(head)
            .child(text(&preset.prompt).key("prompt").font(ty::CAPTION).color(p.ink_secondary).wrap().w_full().max_lines(2).pl(26.0)),
    )
}

fn create(s: &DashboardState, paint: &Paint) -> El {
    let (p, k) = (&paint.p, &paint.k);
    card(p)
        .key("new-preset")
        .child(card_header(p, "New preset", Some("Name it, then write the system prompt the model follows.")))
        .child(eyebrow("Name", p.ink_tertiary))
        .child(
            TextInput::new(&s.drafts.preset_name)
                .on_edit(|s: &mut DashboardState| &mut s.drafts.preset_name)
                .placeholder("Release notes")
                .label("Preset name")
                .width(None)
                .build(k)
                .key("preset-name"),
        )
        .child(eyebrow("System prompt", p.ink_tertiary))
        .child(
            TextArea::new(&s.drafts.preset_prompt)
                .on_edit(|s: &mut DashboardState| &mut s.drafts.preset_prompt)
                .placeholder("Rewrite as release notes: one line per change, past tense, no marketing.")
                .label("System prompt")
                .width(None)
                .auto_grow(3, 8)
                .build(k)
                .key("preset-prompt"),
        )
        .child(
            row().w_full().justify_end().child(
                Button::new("Create preset")
                    .variant(ButtonVariant::Submit)
                    .icon(&icons::PLUS)
                    .disabled(!s.can_create_preset())
                    .on_press(|s: &mut DashboardState| s.submit_preset())
                    .build(k)
                    .key("create-preset"),
            ),
        )
}
