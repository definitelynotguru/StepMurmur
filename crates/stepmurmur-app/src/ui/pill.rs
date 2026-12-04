//! The floating dictation pill: an Ink Black capsule that springs open while listening and
//! into a result card for Voice Edit. Only the pill itself takes input (`.hit()`), so the
//! overlay's transparent margins stay click-through.

use rune::{Color, Cx, El, Icon, Shadow, Spring, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};

use super::model::{PillAction, PillPhase, PillState};
use super::parts::{Paint, anim, blue_tag, dot, eyebrow, glyph, pulse_dot, yellow_tag};
use crate::theme::{StepPalette, icons, ty};

/// The idle capsule's size.
pub const IDLE_SIZE: (f32, f32) = (168.0, 36.0);
/// The widest the pill gets: the Voice Edit result card.
pub const CARD_WIDTH: f32 = 420.0;

/// Level meters follow the audio closely; a layout spring would lag a syllable behind.
const METER: Spring = Spring::new(0.12, 0.0);

pub fn view_pill(s: &PillState, cx: &mut Cx<PillState>) -> El {
    if s.reduce_motion {
        cx.reduced_motion(true);
    }
    // The pill is Ink Black over any desktop, so it always paints with the night tokens.
    let paint = Paint::new(true);
    let pill = match &s.phase {
        PillPhase::Idle => idle(&paint.p, s),
        PillPhase::Listening { hands_free, voice_edit, elapsed_secs, model_label } => {
            listening(&paint, s, *hands_free, *voice_edit, *elapsed_secs, model_label)
        }
        PillPhase::Transcribing { label } | PillPhase::Formatting { label } => working(&paint.p, label),
        PillPhase::Done { word_count, pasted } => done(&paint.p, *word_count, *pasted),
        PillPhase::ResultCard { title, instruction, output, has_selection } => {
            result_card(&paint, title, instruction, output, *has_selection)
        }
        PillPhase::Error { message } => error(&paint.p, message),
    };
    // Bottom-align inside the overlay so the pill rests near the bottom edge and grows upward.
    col().key("pill-root").w_full().h_full().items_center().justify_end().pb(6.0).child(pill)
}

/// The pill's ground. Keyed the same in every phase, so its size springs between them.
fn capsule(p: &StepPalette, height: f32) -> El {
    shell(p, row(), height / 2.0).h(height).center_y()
}

fn shell(p: &StepPalette, base: El, radius: f32) -> El {
    base.key("pill")
        .hit()
        .fill(p.pill_fill)
        .border(1.0, p.pill_border)
        .box_shadow(Shadow { y: 6.0, blur: 24.0, color: Color::BLACK.alpha(0.32), ..Shadow::default() })
        .radius(radius)
        .motion(anim::PILL_MORPH)
}

/// Subtle six-dot visual anchor on the left edge of the capsule.
///
/// Wayland `zwlr_layer_surface_v1` surfaces are edge-anchored rather than compositor-draggable,
/// so the grip intentionally does not invoke `window_drag()`.
fn grip(p: &StepPalette) -> El {
    let dots = || row().gap(2.0).child(dot(p.ink_tertiary, 2.0)).child(dot(p.ink_tertiary, 2.0));
    col()
        .key("grip")
        .w(12.0)
        .h(24.0)
        .center()
        .gap(2.0)
        .opacity(0.8)
        .child(dots())
        .child(dots())
        .child(dots())
        .a11y_hidden()
}

fn pill_button(p: &StepPalette, key: &str, icon: &'static Icon, label: &str, action: PillAction) -> El {
    anim::tactile(
        el().key(key)
            .hit()
            .role("button")
            .label(label)
            .help(label)
            .focusable(true)
            .size(26.0, 26.0)
            .radius(13.0)
            .center()
            .hover(Color::WHITE.alpha(0.10))
            .press(Color::WHITE.alpha(0.16))
            .on_press(move |s: &mut PillState| s.emit(action.clone()))
            .child(glyph(icon, 14.0, p.ink_secondary)),
    )
}

fn keycap(p: &StepPalette, label: &str) -> El {
    row()
        .h(18.0)
        .px(6.0)
        .center()
        .radius(4.0)
        .fill(Color::WHITE.alpha(0.06))
        .border(1.0, p.pill_border)
        .child(text(label).font(ty::MONO_SMALL).color(p.ink_secondary))
}

fn idle(p: &StepPalette, s: &PillState) -> El {
    let body = anim::tactile(
        row()
            .key("dictate")
            .hit()
            .role("button")
            .label("Start dictation")
            .help(format!("Start dictation  {}", s.hotkey_hint))
            .focusable(true)
            .grow(1.0)
            .h(28.0)
            .pl(4.0)
            .pr(6.0)
            .center_y()
            .justify_between()
            .radius(14.0)
            .hover(Color::WHITE.alpha(0.07))
            .press(Color::WHITE.alpha(0.12))
            .on_press(|s: &mut PillState| s.emit(PillAction::ToggleDictation))
            .child(glyph(&icons::STEP_MARK, 18.0, Color::WHITE))
            .child(keycap(p, &s.hotkey_hint)),
    );
    capsule(p, IDLE_SIZE.1)
        .w(IDLE_SIZE.0)
        .pl(4.0)
        .pr(5.0)
        .gap(4.0)
        .child(grip(p))
        .child(body)
        .child(pill_button(p, "dashboard", &icons::ARROW_UP_RIGHT, "Open dashboard", PillAction::OpenDashboard))
}

fn clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn listening(paint: &Paint, s: &PillState, hands_free: bool, voice_edit: bool, elapsed: u32, model: &str) -> El {
    let p = &paint.p;
    let blue = p.signal_blue;
    // The halo swells with the input level; the dot under it stays put.
    let meter = el()
        .key("level")
        .size(20.0, 20.0)
        .child(el().size(20.0, 20.0).absolute(0.0, 0.0).radius(10.0).fill(blue.alpha(0.28)).live_scale(s.level.smooth(METER)))
        .child(el().size(8.0, 8.0).absolute(6.0, 6.0).radius(4.0).fill(blue))
        .a11y_hidden();
    let bars = s.bar_levels.iter().enumerate().map(|(i, level)| {
        el().key(format!("bar{i}")).size(3.0, 22.0).radius(1.5).fill(blue).live_h_frac(level.smooth(METER))
    });
    let waveform = row().key("waveform").h(24.0).gap(2.5).center_y().children(bars).a11y_hidden();
    let mode = if voice_edit { "Voice edit" } else { "Listening" };
    // A badge already names the mode, so the eyebrow beside it names only the model.
    let heading = if hands_free || voice_edit { model.to_owned() } else { format!("{mode} · {model}") };
    let mut status = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(eyebrow(&heading, p.ink_tertiary).grow(1.0).shrink().min_w(0.0).truncate());
    if hands_free {
        status = status.child(anim::pop_subtle(yellow_tag(p, "HANDS-FREE").key("hands-free")));
    }
    if voice_edit {
        status = status.child(anim::pop_subtle(blue_tag(p, "VOICE EDIT").key("voice-edit")));
    }
    let live = col()
        .key("transcript")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(status)
        .child(
            row()
                .w_full()
                .h(18.0)
                .gap(4.0)
                .center_y()
                .child(text("").key("partial").font(ty::BODY).color(p.ink).grow(1.0).shrink().min_w(0.0).truncate_head().live_text(&s.partial_text))
                // Live text paints inside the box layout gave it, so the unstable tail gets a fixed one.
                .child(text("").key("stash").font(ty::BODY).color(p.ink_tertiary).w(80.0).truncate().live_text(&s.stash_text)),
        );
    // As wide as the result card, so the pill only grows in height between the two.
    capsule(p, 52.0)
        .role("group")
        .label(format!("{mode} with {model}, {}", clock(elapsed)))
        .w(CARD_WIDTH)
        .pl(6.0)
        .pr(9.0)
        .gap(8.0)
        .child(grip(p))
        .child(meter)
        .child(waveform)
        .child(live)
        .child(text(clock(elapsed)).key("elapsed").font(ty::MONO).color(p.ink_secondary))
        .child(
            IconButton::new(&icons::STOP)
                .variant(IconButtonVariant::Contrast)
                .control_size(ControlSize::Large)
                .label("Stop and transcribe")
                .on_press(|s: &mut PillState| s.emit(PillAction::StopDictation))
                .build(&paint.k)
                .key("stop")
                .hit()
                .radius(17.0),
        )
        .child(anim::tactile(
            el().key("cancel")
                .hit()
                .role("button")
                .label("Cancel")
                .help("Cancel  Esc")
                .focusable(true)
                .h(26.0)
                .px(8.0)
                .center()
                .radius(6.0)
                .border(1.0, p.pill_border)
                .hover(Color::WHITE.alpha(0.08))
                .press(Color::WHITE.alpha(0.14))
                .on_press(|s: &mut PillState| s.emit(PillAction::Cancel))
                .child(text("Esc").font(ty::MONO_SMALL).color(p.ink_secondary).a11y_hidden()),
        ))
}

fn working(p: &StepPalette, label: &str) -> El {
    capsule(p, 36.0)
        .role("status")
        .label(label)
        .pl(4.0)
        .pr(5.0)
        .gap(8.0)
        .child(grip(p))
        .child(pulse_dot(p.signal_blue, 8.0).key("working-dot"))
        .child(anim::soft_swap(text(label).key("status").font(ty::LABEL).color(p.ink).max_w(280.0).truncate()))
        .child(pill_button(p, "cancel", &icons::X, "Cancel", PillAction::Cancel))
}

fn done(p: &StepPalette, words: usize, pasted: bool) -> El {
    let unit = if words == 1 { "word" } else { "words" };
    let label = format!("{words} {unit} · {}", if pasted { "Pasted" } else { "Copied" });
    capsule(p, 36.0)
        .role("status")
        .label(label.clone())
        .pl(4.0)
        .pr(14.0)
        .gap(8.0)
        .child(grip(p))
        .child(anim::pop_subtle(
            el().key("done-badge")
                .size(18.0, 18.0)
                .radius(9.0)
                .center()
                .fill(p.success)
                .child(glyph(&icons::CHECK, 12.0, Color::WHITE)),
        ))
        .child(anim::soft_swap(text(label).key("status").font(ty::LABEL).color(p.ink)))
}

fn error(p: &StepPalette, message: &str) -> El {
    capsule(p, 36.0)
        .role("alert")
        .label(message)
        .pl(4.0)
        .pr(5.0)
        .gap(8.0)
        .child(grip(p))
        .child(anim::pop_subtle(glyph(&icons::ALERT, 16.0, p.danger).key("error-icon")))
        .child(anim::soft_swap(text(message).key("message").font(ty::LABEL).color(p.ink).max_w(300.0).truncate()))
        .child(pill_button(p, "dismiss", &icons::X, "Dismiss", PillAction::DismissCard))
}

fn result_card(paint: &Paint, title: &str, instruction: &str, output: &str, has_selection: bool) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let header = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(grip(p))
        .child(glyph(&icons::SPARKLES, 14.0, p.signal_blue))
        .child(eyebrow("Hey Step", p.signal_blue))
        .child(text(title).key("title").font(ty::LABEL).color(p.ink).grow(1.0).shrink().min_w(0.0).truncate())
        .child(pill_button(p, "dismiss", &icons::X, "Dismiss", PillAction::DismissCard));
    let body = anim::reveal_up(
        col()
            .key("output")
            .w_full()
            .max_h(180.0)
            .scroll(Default::default())
            .padding(12.0)
            .radius(8.0)
            .fill(Color::WHITE.alpha(0.04))
            .border(1.0, p.pill_border)
            .child(text(output).font(ty::BODY_LARGE).color(p.ink).wrap().w_full().selectable(true)),
    );
    let (copy, paste) = (output.to_owned(), output.to_owned());
    let footer = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(if has_selection { "Replaces your selection" } else { "Inserts at the cursor" })
                .font(ty::CAPTION)
                .color(p.ink_tertiary)
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(
            Button::new("Copy")
                .icon(&icons::COPY)
                .on_press(move |s: &mut PillState| s.emit(PillAction::CopyText(copy.clone())))
                .build(k)
                .key("copy")
                .hit(),
        )
        .child(
            Button::new(if has_selection { "Replace" } else { "Paste" })
                .variant(ButtonVariant::Submit)
                .icon(&icons::PASTE)
                .on_press(move |s: &mut PillState| s.emit(PillAction::PasteText(paste.clone())))
                .build(k)
                .key("paste")
                .hit(),
        );
    shell(p, col(), 14.0)
        .role("dialog")
        .label(format!("Hey Step: {title}"))
        .w(CARD_WIDTH)
        .padding(14.0)
        .gap(10.0)
        .child(header)
        .child(text(format!("\u{201C}{instruction}\u{201D}")).key("instruction").font(ty::CAPTION).color(p.ink_secondary).wrap().w_full())
        .child(body)
        .child(footer)
}
