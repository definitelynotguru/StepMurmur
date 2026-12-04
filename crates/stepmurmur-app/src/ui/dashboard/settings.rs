//! Settings: the StepFun account, speech recognition, the LLM, and the desktop.

use rune::{El, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, SegmentedControl, Select, Switch, TextInput};

use super::super::model::{
    AsrMode, Channel, Choice, ConnectionStatus, DashboardSettings, DashboardState, Hotkey, Language, LlmModel, Picker,
    ThemeMode,
};
use super::super::parts::{Paint, anim, blue_tag, card, card_header, chip, hairline, setting_row, tag};
use super::page;
use crate::theme::{StepPalette, icons, ty};

const SYSTEM_INPUT: &str = "System default";

pub(super) fn view(s: &DashboardState, paint: &Paint, layer: &mut Vec<El>) -> El {
    let cards = vec![api(s, paint), speech(s, paint, layer), intelligence(s, paint, layer), desktop(s, paint, layer)];
    page(&paint.p, "settings", "Settings", "StepFun account, recognition, rewriting and the desktop.", None, cards)
}

/// A card of setting rows under a header, hairlines between the rows.
fn section(p: &StepPalette, key: &str, title: &str, detail: Option<&str>, rows: Vec<El>) -> El {
    let mut c = card(p).key(key).gap(0.0).child(card_header(p, title, detail).pb(8.0));
    for row in rows {
        c = c.child(hairline(p)).child(row);
    }
    c
}

/// A setting whose control is too wide to sit beside its title, so it goes under it.
fn setting_block(p: &StepPalette, key: &str, title: &str, detail: &str, control: El) -> El {
    col()
        .key(key)
        .w_full()
        .gap(10.0)
        .py(12.0)
        .child(
            col()
                .gap(2.0)
                .child(text(title).font(ty::LABEL).color(p.ink))
                .child(text(detail).font(ty::CAPTION).color(p.ink_secondary).wrap().w_full()),
        )
        .child(control)
}

fn switch(paint: &Paint, title: &str, on: bool, flip: fn(&mut DashboardSettings)) -> El {
    Switch::new(on)
        .label(title)
        .hide_label()
        .on_toggle(move |s: &mut DashboardState| s.update_settings(flip))
        .build(&paint.k)
        .key("switch")
}

fn segmented<C: Choice>(paint: &Paint, label: &str, current: C, set: fn(&mut DashboardSettings, C)) -> El {
    SegmentedControl::new(&C::labels(), Some(current.index()))
        .label(label)
        .width(None)
        .on_pick(move |s: &mut DashboardState, i: usize, _: &mut Tx| {
            let choice = C::ALL[i];
            s.update_settings(|c| set(c, choice));
        })
        .build(&paint.k)
        .key("control")
}

/// A select over `options` that opens as `picker`; one picker is open at a time.
fn picker(s: &DashboardState, key: &str, picker: Picker, label: &str, options: &[&str], current: &str) -> Select {
    Select::new(key, options)
        .label(label)
        .current(Some(current))
        .open(s.open_picker == Some(picker))
        .on_toggle(move |s: &mut DashboardState| {
            s.open_picker = if s.open_picker == Some(picker) { None } else { Some(picker) };
        })
        .on_close(|s: &mut DashboardState| s.open_picker = None)
}

/// A [`picker`] over a [`Choice`], writing the pick with `set`.
fn choice_picker<C: Choice>(
    s: &DashboardState,
    key: &str,
    which: Picker,
    label: &str,
    current: C,
    set: fn(&mut DashboardSettings, C),
) -> Select {
    picker(s, key, which, label, &C::labels(), current.label()).on_choose(move |s: &mut DashboardState, v: &str, _: &mut Tx| {
        s.open_picker = None;
        if let Some(choice) = C::from_label(v) {
            s.update_settings(|c| set(c, choice));
        }
    })
}

fn api(s: &DashboardState, paint: &Paint) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let has_draft = !s.drafts.api_key.text.trim().is_empty();
    let testing = s.connection == ConnectionStatus::Testing;
    let key_row = row()
        .key("api-key-row")
        .w_full()
        .gap(8.0)
        .py(12.0)
        .center_y()
        .child(
            TextInput::new(&s.drafts.api_key)
                .secure()
                .on_edit(|s: &mut DashboardState| &mut s.drafts.api_key)
                .leading_icon(&icons::KEY)
                .placeholder(if s.api_key_saved { "Key saved. Paste a new one to replace it" } else { "Paste your StepFun API key" })
                .label("API key")
                .width(None)
                .on_submit(|s: &mut DashboardState, _| s.save_api_key())
                .build(k)
                .key("api-key")
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(
            Button::new("Save Key")
                .disabled(!has_draft)
                .on_press(|s: &mut DashboardState| s.save_api_key())
                .build(k)
                .key("save-key"),
        )
        .child(
            Button::new("Test Connection")
                .variant(ButtonVariant::Outline)
                .disabled(!s.api_key_saved || testing)
                .on_press(|s: &mut DashboardState| s.test_connection())
                .build(k)
                .key("test-connection"),
        );
    let status = match &s.connection {
        ConnectionStatus::Untested if s.api_key_saved => row().child(anim::soft_swap(chip(p, "Not tested").key("badge-untested"))),
        ConnectionStatus::Untested => row().child(anim::soft_swap(chip(p, "No key saved").key("badge-no-key"))),
        ConnectionStatus::Testing => row().child(anim::soft_swap(blue_tag(p, "TESTING").key("badge-testing"))),
        ConnectionStatus::Connected { balance } => {
            let mut r = row()
                .gap(8.0)
                .center_y()
                .child(anim::soft_swap(tag("CONNECTED", p.success, p.success.alpha(0.14)).key("badge-connected")));
            if let Some(balance) = balance {
                r = r.child(anim::soft_swap(
                    text(format!("Balance {balance}")).key("balance").font(ty::MONO).color(p.ink_secondary),
                ));
            }
            r
        }
        ConnectionStatus::Failed { message } => row()
            .gap(8.0)
            .center_y()
            .child(anim::soft_swap(tag("FAILED", p.danger, p.danger.alpha(0.14)).key("badge-failed")))
            .child(anim::soft_swap(
                text(message).key("error-detail").role("alert").font(ty::CAPTION).color(p.ink_secondary).shrink().truncate(),
            )),
    };
    section(
        p,
        "api",
        "StepFun API",
        Some("Create a key on the StepFun open platform for the channel you use."),
        vec![
            key_row,
            setting_row(p, "connection", "Connection", "Checks the key against the channel's endpoint.", status.key("connection-status")),
            setting_block(
                p,
                "channel",
                "Channel",
                "Step Plan bills your plan's quota. API bills per token. Pick .ai or .com to match where the key was made.",
                segmented(paint, "Channel", s.settings.channel, |c, v: Channel| c.channel = v),
            ),
        ],
    )
}

fn speech(s: &DashboardState, paint: &Paint, layer: &mut Vec<El>) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let settings = &s.settings;
    let language = choice_picker(s, "language", Picker::Language, "Language", settings.language, |c, v: Language| c.language = v)
        .build(k, layer);
    let mut rows = vec![
        setting_block(
            p,
            "asr-mode",
            "Mode",
            "StepAudio 2.5 works on Step Plan and API. StepAudio 3 Max and live WS streaming require a Pay-as-you-go API channel.",
            segmented(paint, "Recognition mode", settings.asr_mode, |c, v: AsrMode| c.asr_mode = v),
        ),
        setting_row(p, "language", "Language", "Auto detects it per take.", language),
        setting_row(
            p,
            "itn",
            "Enable ITN",
            "Write numbers, dates and units as digits, so twenty five percent becomes 25%.",
            switch(paint, "Enable ITN", settings.itn, |c| c.itn = !c.itn),
        ),
    ];
    if settings.asr_mode == AsrMode::Ws {
        rows.push(anim::reveal_up(setting_row(
            p,
            "second-pass",
            "Second-pass rerun on commit",
            "Re-recognise each finished sentence in full for a cleaner final text.",
            switch(paint, "Second-pass rerun on commit", settings.second_pass, |c| c.second_pass = !c.second_pass),
        )));
    }
    section(p, "speech", "Speech recognition", None, rows)
}

fn intelligence(s: &DashboardState, paint: &Paint, layer: &mut Vec<El>) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let settings = &s.settings;
    let names: Vec<Option<&str>> = LlmModel::ALL.iter().map(|m| Some(m.display())).collect();
    let model = choice_picker(s, "llm-model", Picker::LlmModel, "Model", settings.llm_model, |c, v: LlmModel| c.llm_model = v)
        .details(&names)
        .build(k, layer);
    section(
        p,
        "intelligence",
        "Intelligence and Voice Edit",
        None,
        vec![
            setting_row(p, "llm-model", "Model", "Formats each take with the active preset and runs Hey Step edits.", model),
            setting_row(
                p,
                "hey-step",
                "\u{201C}Hey Step\u{201D} spoken prefix",
                "Start a take with Hey Step to give an instruction instead of dictating.",
                switch(paint, "Hey Step spoken prefix", settings.hey_step_prefix, |c| c.hey_step_prefix = !c.hey_step_prefix),
            ),
        ],
    )
}

fn desktop(s: &DashboardState, paint: &Paint, layer: &mut Vec<El>) -> El {
    let (p, k) = (&paint.p, &paint.k);
    let settings = &s.settings;
    let clash = settings.dictate_hotkey == settings.voice_edit_hotkey;
    let dictate = choice_picker(s, "dictate-hotkey", Picker::DictateHotkey, "Dictate hotkey", settings.dictate_hotkey, |c, v: Hotkey| {
        c.dictate_hotkey = v
    })
    .invalid(clash)
    .build(k, layer);
    let voice_edit =
        choice_picker(s, "voice-edit-hotkey", Picker::VoiceEditHotkey, "Voice Edit hotkey", settings.voice_edit_hotkey, |c, v: Hotkey| {
            c.voice_edit_hotkey = v
        })
        .invalid(clash)
        .build(k, layer);
    let devices: Vec<&str> = std::iter::once(SYSTEM_INPUT).chain(s.audio_devices.iter().map(String::as_str)).collect();
    let input = picker(s, "input-device", Picker::InputDevice, "Input device", &devices, settings.input_device.as_deref().unwrap_or(SYSTEM_INPUT))
        .on_choose(|s: &mut DashboardState, v: &str, _: &mut Tx| {
            s.open_picker = None;
            let device = (v != SYSTEM_INPUT).then(|| v.to_owned());
            if s.settings.input_device != device {
                s.update_settings(|c| c.input_device = device);
            }
        })
        .build(k, layer);
    let voice_edit_detail = if clash { "Same key as Dictate. Pick another." } else { "Hold it with text selected to edit that text." };
    section(
        p,
        "desktop",
        "Desktop and hotkeys",
        None,
        vec![
            setting_row(p, "dictate-hotkey", "Dictate hotkey", "Starts and stops dictation from any app.", dictate),
            setting_row(p, "voice-edit-hotkey", "Voice Edit hotkey", voice_edit_detail, voice_edit),
            setting_row(p, "input-device", "Input device", "The microphone StepMurmur records from.", input),
            setting_row(
                p,
                "auto-paste",
                "Auto-paste into active app",
                "Types the text where your cursor is. Off copies it instead.",
                switch(paint, "Auto-paste into active app", settings.auto_paste, |c| c.auto_paste = !c.auto_paste),
            ),
            setting_row(
                p,
                "restore-clipboard",
                "Restore clipboard after paste",
                "Puts back what you had copied before the take.",
                switch(paint, "Restore clipboard after paste", settings.restore_clipboard, |c| {
                    c.restore_clipboard = !c.restore_clipboard
                }),
            ),
            setting_row(
                p,
                "earcons",
                "Acoustic earcons",
                "Soft tones when recording starts and stops.",
                switch(paint, "Acoustic earcons", settings.earcons, |c| c.earcons = !c.earcons),
            ),
            setting_row(
                p,
                "reduce-motion",
                "Reduce motion",
                "Fades instead of springs.",
                switch(paint, "Reduce motion", settings.reduce_motion, |c| c.reduce_motion = !c.reduce_motion),
            ),
            setting_row(
                p,
                "theme",
                "Theme",
                "System follows your desktop.",
                SegmentedControl::new(&ThemeMode::labels(), Some(settings.theme.index()))
                    .label("Theme")
                    .fit()
                    .on_pick(|s: &mut DashboardState, i: usize, _: &mut Tx| {
                        let theme = ThemeMode::ALL[i];
                        s.update_settings(|c| c.theme = theme);
                    })
                    .build(k)
                    .key("control"),
            ),
        ],
    )
}
