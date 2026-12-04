//! Voice Edit: Hey Step's studio for rewriting text with an instruction.

use rune::{El, col, row, text};
use rune_kit::{Button, ButtonVariant, TextArea, TextInput};

use super::super::model::{Choice, DashboardState, UiAction, VoiceEditStatus};
use super::super::parts::{Paint, anim, card, card_header, eyebrow, glyph, pulse_dot};
use super::page;
use crate::theme::{StepPalette, icons, ty};

/// Quick instructions: the chip's label and the instruction it fills in.
const QUICK_PROMPTS: [(&str, &str); 4] = [
    ("Tighten", "Tighten it. Keep every fact."),
    ("Fix grammar", "Fix grammar, spelling and punctuation. Change nothing else."),
    ("Bullet points", "Turn it into short bullet points."),
    ("Translate EN/ZH", "Translate English to Chinese, or Chinese to English."),
];

pub(super) fn view(s: &DashboardState, paint: &Paint) -> El {
    let p = &paint.p;
    let detail = format!(
        "Select text in any app, hold {} and say what to change. Or work on it here.",
        s.settings.voice_edit_hotkey.label()
    );
    page(p, "voice-edit", "Hey Step", &detail, None, vec![studio(s, paint), output(s, paint)])
}

fn studio(s: &DashboardState, paint: &Paint) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let model = s.settings.llm_model.display();
    let running = s.voice_edit == VoiceEditStatus::Running;
    let chips = row().key("prompts").w_full().gap(6.0).flex_wrap().children(QUICK_PROMPTS.iter().enumerate().map(|(i, &(label, prompt))| {
        prompt_chip(p, i, label, prompt, s.drafts.edit_instruction.text == prompt)
    }));
    let run = Button::new(if running { format!("Running with {model}") } else { format!("Run with {model}") })
        .variant(if running { ButtonVariant::Loading } else { ButtonVariant::Submit })
        .icon(&icons::SPARKLES)
        .disabled(!s.can_run_voice_edit())
        .on_press(|s: &mut DashboardState| s.run_voice_edit())
        .build(k)
        .key("run");
    card(p)
        .key("studio")
        .child(card_header(p, "Text and instruction", None))
        .child(eyebrow("Text", p.ink_tertiary))
        .child(
            TextArea::new(&s.drafts.edit_input)
                .on_edit(|s: &mut DashboardState| &mut s.drafts.edit_input)
                .placeholder("Paste or type the text to edit")
                .label("Text to edit")
                .width(None)
                .auto_grow(4, 12)
                .build(k)
                .key("edit-input"),
        )
        .child(eyebrow("Instruction", p.ink_tertiary))
        .child(
            TextInput::new(&s.drafts.edit_instruction)
                .on_edit(|s: &mut DashboardState| &mut s.drafts.edit_instruction)
                .placeholder("Say or type what to change")
                .label("Instruction")
                .width(None)
                .on_submit(|s: &mut DashboardState, _| s.run_voice_edit())
                .build(k)
                .key("edit-instruction"),
        )
        .child(chips)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .center_y()
                .child(
                    text("Runs on the text above. Nothing is pasted until you choose.")
                        .font(ty::CAPTION)
                        .color(p.ink_tertiary)
                        .grow(1.0)
                        .shrink()
                        .wrap(),
                )
                .child(run),
        )
}

fn prompt_chip(p: &StepPalette, i: usize, label: &'static str, prompt: &'static str, chosen: bool) -> El {
    anim::tactile(
        row()
            .key(format!("prompt-{i}"))
            .role("button")
            .label(label)
            .help(prompt)
            .focusable(true)
            .checked(chosen)
            .h(26.0)
            .px(10.0)
            .center()
            .radius(13.0)
            .border(1.0, if chosen { p.signal_blue } else { p.border })
            .hover(p.hover())
            .press(p.pressed())
            .on_press(move |s: &mut DashboardState| s.drafts.edit_instruction.replace_text(prompt))
            .child(text(label).font(ty::CAPTION).color(if chosen { p.link() } else { p.ink_secondary }).a11y_hidden()),
    )
}

fn output(s: &DashboardState, paint: &Paint) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let c = card(p).key("result");
    match &s.voice_edit {
        VoiceEditStatus::Idle => c
            .child(card_header(p, "Result", None))
            .child(text("The rewritten text lands here.").font(ty::BODY).color(p.ink_tertiary)),
        VoiceEditStatus::Running => c.child(card_header(p, "Result", None)).child(anim::soft_swap(
            row()
                .key("running")
                .role("status")
                .gap(8.0)
                .center_y()
                .child(pulse_dot(p.signal_blue, 8.0).key("running-dot"))
                .child(text(format!("{} is rewriting", s.settings.llm_model.display())).font(ty::BODY).color(p.ink_secondary)),
        )),
        VoiceEditStatus::Done { output } => {
            let (copy, paste) = (output.clone(), output.clone());
            c.child(
                row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(card_header(p, "Result", None))
                    .child(
                        Button::new("Copy")
                            .icon(&icons::COPY)
                            .on_press(move |s: &mut DashboardState| s.emit(UiAction::CopyText(copy.clone())))
                            .build(k)
                            .key("copy"),
                    )
                    .child(
                        Button::new("Paste")
                            .variant(ButtonVariant::Submit)
                            .icon(&icons::PASTE)
                            .on_press(move |s: &mut DashboardState| s.emit(UiAction::PasteText(paste.clone())))
                            .build(k)
                            .key("paste"),
                    ),
            )
            .child(anim::reveal_up(
                col()
                    .key("output")
                    .w_full()
                    .padding(14.0)
                    .radius(6.0)
                    .fill(p.cloud_mist)
                    .child(text(output).font(ty::BODY_LARGE).color(p.ink).wrap().w_full().selectable(true)),
            ))
        }
        VoiceEditStatus::Failed { message } => c.child(card_header(p, "Result", None)).child(anim::reveal_up(
            row()
                .key("failed")
                .role("alert")
                .w_full()
                .gap(10.0)
                .center_y()
                .child(glyph(&icons::ALERT, 16.0, p.danger))
                .child(text(message).font(ty::BODY).color(p.ink).grow(1.0).shrink().wrap())
                .child(
                    Button::new("Try again")
                        .disabled(!s.can_run_voice_edit())
                        .on_press(|s: &mut DashboardState| s.run_voice_edit())
                        .build(k)
                        .key("retry"),
                ),
        )),
    }
}
