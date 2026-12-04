//! Headless checks: every pill phase and every dashboard tab, in light and dark, laid out and
//! driven by pointer through `rune::Runtime`.

use std::sync::{Arc, Mutex};

use rune::{Env, Runtime, TextEdit};

use super::dashboard::view_dashboard;
use super::model::*;
use super::pill::view_pill;

fn click<S: 'static>(rt: &mut Runtime<S>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key:?}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
}

/// The drawn rect of `key`, asserting it has area.
fn bounds<S: 'static>(rt: &Runtime<S>, key: &str) -> [f32; 4] {
    let (r, _) = rt.presented(key).unwrap_or_else(|| panic!("{key:?} is not presented"));
    assert!(r[2] > 0.0 && r[3] > 0.0, "{key:?} has no area: {r:?}");
    r
}

// ── Pill ───────────────────────────────────────────────────────────────────────────────────

fn pill(phase: PillPhase) -> Runtime<PillState> {
    let s = PillState { phase, ..PillState::default() };
    let mut rt = Runtime::new(s, view_pill, (480.0, 260.0), Env::new(false, 1.0));
    rt.frame(0.0);
    rt
}

fn listening(hands_free: bool, voice_edit: bool) -> PillPhase {
    PillPhase::Listening { hands_free, voice_edit, elapsed_secs: 75, model_label: "StepAudio 3 ASR".into() }
}

fn result_card() -> PillPhase {
    PillPhase::ResultCard {
        title: "Tighten".into(),
        instruction: "Tighten and make it professional".into(),
        output: "Let's move the launch to next week.".into(),
        has_selection: true,
    }
}

fn every_phase() -> Vec<PillPhase> {
    vec![
        PillPhase::Idle,
        listening(false, false),
        listening(true, false),
        listening(false, true),
        PillPhase::Transcribing { label: "Transcribing · StepAudio 3 ASR".into() },
        PillPhase::Formatting { label: "Formatting · Step 3.5 Flash".into() },
        PillPhase::Done { word_count: 14, pasted: true },
        PillPhase::Done { word_count: 1, pasted: false },
        result_card(),
        PillPhase::Error { message: "StepFun rejected the API key".into() },
    ]
}

#[test]
fn every_pill_phase_lays_out_inside_the_overlay() {
    for phase in every_phase() {
        let rt = pill(phase.clone());
        let r = bounds(&rt, "pill");
        assert!(r[2] <= super::pill::CARD_WIDTH, "{phase:?} is wider than the result card: {r:?}");
        assert!(r[0] >= 0.0 && r[1] >= 0.0 && r[0] + r[2] <= 480.0 && r[1] + r[3] <= 260.0, "{phase:?} overflows: {r:?}");
        for key in ["hands-free", "voice-edit", "status", "message", "elapsed", "stop", "cancel", "dismiss"] {
            if let Some((child, _)) = rt.presented(key) {
                assert!(child[0] >= r[0] - 0.5 && child[0] + child[2] <= r[0] + r[2] + 0.5, "{key:?} spills out of {phase:?}: {child:?} in {r:?}");
            }
        }
        bounds(&rt, "grip");
    }
}

#[test]
fn pill_grows_from_idle_to_listening_to_the_card() {
    let width = |phase| bounds(&pill(phase), "pill")[2];
    let idle = width(PillPhase::Idle);
    assert_eq!(idle, super::pill::IDLE_SIZE.0);
    assert_eq!(width(listening(false, false)), super::pill::CARD_WIDTH);
    assert_eq!(width(result_card()), super::pill::CARD_WIDTH);
}

#[test]
fn pill_buttons_fire_their_actions() {
    let cases: Vec<(PillPhase, &str, PillAction)> = vec![
        (PillPhase::Idle, "dictate", PillAction::ToggleDictation),
        (PillPhase::Idle, "dashboard", PillAction::OpenDashboard),
        (listening(true, false), "stop", PillAction::StopDictation),
        (listening(false, true), "cancel", PillAction::Cancel),
        (PillPhase::Transcribing { label: "Transcribing".into() }, "cancel", PillAction::Cancel),
        (PillPhase::Formatting { label: "Formatting".into() }, "cancel", PillAction::Cancel),
        (result_card(), "copy", PillAction::CopyText("Let's move the launch to next week.".into())),
        (result_card(), "paste", PillAction::PasteText("Let's move the launch to next week.".into())),
        (result_card(), "dismiss", PillAction::DismissCard),
        (PillPhase::Error { message: "Offline".into() }, "dismiss", PillAction::DismissCard),
    ];
    for (phase, key, action) in cases {
        let mut rt = pill(phase.clone());
        click(&mut rt, key);
        assert_eq!(rt.state.take_actions(), vec![action], "{key:?} in {phase:?}");
    }
}

#[test]
fn done_pill_has_nothing_to_press() {
    let mut rt = pill(PillPhase::Done { word_count: 3, pasted: true });
    let (x, y) = rt.find("status").expect("status label");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.0);
    assert!(rt.state.take_actions().is_empty());
}

#[test]
fn listening_shows_the_mode_badges_and_every_bar() {
    let rt = pill(listening(true, false));
    bounds(&rt, "hands-free");
    assert!(rt.find("voice-edit").is_none());
    for i in 0..BAR_COUNT {
        bounds(&rt, &format!("bar{i}"));
    }
    let rt = pill(listening(false, true));
    bounds(&rt, "voice-edit");
    assert!(rt.find("hands-free").is_none());
}

#[test]
fn pill_actions_go_to_the_sink_when_one_is_set() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut rt = pill(PillPhase::Idle);
    let sink = seen.clone();
    rt.state.on_action = Some(Arc::new(move |a| sink.lock().unwrap().push(a)));
    click(&mut rt, "dictate");
    assert_eq!(*seen.lock().unwrap(), vec![PillAction::ToggleDictation]);
    assert!(rt.state.take_actions().is_empty());
}

// ── Dashboard ──────────────────────────────────────────────────────────────────────────────

/// Tall enough that every card of the longest page is on screen without scrolling.
const TALL: (f32, f32) = (1280.0, 2600.0);

fn dashboard(s: DashboardState, dark: bool, size: (f32, f32)) -> Runtime<DashboardState> {
    let mut rt = Runtime::new(s, view_dashboard, size, Env::new(dark, 1.0));
    rt.frame(0.0);
    rt
}

fn demo_on(tab: NavTab) -> Runtime<DashboardState> {
    let mut s = DashboardState::demo();
    s.tab = tab;
    dashboard(s, false, TALL)
}

fn page_key(tab: NavTab) -> &'static str {
    match tab {
        NavTab::History => "history",
        NavTab::VoiceEdit => "voice-edit",
        NavTab::Dictionary => "dictionary",
        NavTab::Presets => "presets",
        NavTab::Settings => "settings",
    }
}

fn nav_key(tab: NavTab) -> String {
    format!("nav-{}", tab.label().to_lowercase().replace(' ', "-"))
}

fn set(rt: &mut Runtime<DashboardState>, f: impl FnOnce(&mut DashboardState)) {
    rt.update(|s, _| f(s));
    rt.frame(0.0);
}

#[test]
fn every_tab_renders_in_light_and_dark() {
    for dark in [false, true] {
        for &tab in NavTab::ALL {
            let mut s = DashboardState::demo();
            s.tab = tab;
            let rt = dashboard(s, dark, (1100.0, 720.0));
            let sidebar = bounds(&rt, "sidebar");
            assert_eq!(sidebar[2], super::dashboard::SIDEBAR_WIDTH, "{tab:?} dark={dark}");
            let main = bounds(&rt, "main");
            assert!((sidebar[2] + main[2] - 1100.0).abs() < 0.5, "{tab:?} dark={dark}: main is {main:?}");
            let page = bounds(&rt, page_key(tab));
            assert!(page[3] <= 720.5, "{tab:?} dark={dark}: the page must scroll, not grow: {page:?}");
            bounds(&rt, &format!("{}/scroll", page_key(tab)));
            bounds(&rt, "status-card");
            for &other in NavTab::ALL {
                bounds(&rt, &nav_key(other));
            }
        }
    }
}

#[test]
fn sidebar_navigates_between_every_tab() {
    let mut rt = dashboard(DashboardState::demo(), true, TALL);
    for &tab in NavTab::ALL.iter().rev() {
        click(&mut rt, &nav_key(tab));
        assert_eq!(rt.state.tab, tab);
        bounds(&rt, page_key(tab));
        for &other in NavTab::ALL {
            if other != tab {
                assert!(rt.find(page_key(other)).is_none(), "{other:?} still shows on {tab:?}");
            }
        }
    }
    assert!(rt.state.take_actions().is_empty(), "navigation is local");
}

#[test]
fn sidebar_dictate_starts_dictation() {
    let mut rt = demo_on(NavTab::Settings);
    click(&mut rt, "dictate");
    assert_eq!(rt.state.take_actions(), vec![UiAction::StartDictation]);
}

#[test]
fn history_take_buttons() {
    let mut rt = demo_on(NavTab::History);
    bounds(&rt, "metrics");
    click(&mut rt, "take-t3/actions/copy");
    click(&mut rt, "take-t3/actions/paste");
    assert_eq!(rt.state.take_actions(), vec![UiAction::CopyTake { id: "t3".into() }, UiAction::PasteTake { id: "t3".into() }]);

    assert!(rt.find("take-t3/raw-text").is_none());
    click(&mut rt, "take-t3/actions/raw");
    bounds(&rt, "take-t3/raw-text");
    click(&mut rt, "take-t3/actions/raw");
    assert!(rt.find("take-t3/raw-text").is_none());
    assert!(rt.find("take-t1/actions/raw").is_none(), "a take formatting left alone has no raw toggle");

    click(&mut rt, "take-t3/actions/delete");
    assert_eq!(rt.state.take_actions(), vec![UiAction::DeleteTake { id: "t3".into() }]);
    assert!(rt.find("take-t3").is_none());
    assert_eq!(rt.state.takes.len(), 2);
}

#[test]
fn history_search_and_empty_states() {
    let mut rt = demo_on(NavTab::History);
    set(&mut rt, |s| s.drafts.search = TextEdit::new("CARGO"));
    bounds(&rt, "take-t2");
    assert!(rt.find("take-t3").is_none() && rt.find("take-t1").is_none());
    set(&mut rt, |s| s.drafts.search = TextEdit::new("nothing like this"));
    bounds(&rt, "empty");
    set(&mut rt, |s| {
        s.drafts.search = TextEdit::default();
        s.takes.clear();
    });
    bounds(&rt, "empty");
}

#[test]
fn voice_edit_runs_and_offers_the_result() {
    let mut rt = demo_on(NavTab::VoiceEdit);
    click(&mut rt, "prompt-1");
    assert!(rt.state.drafts.edit_instruction.text.starts_with("Fix grammar"));
    click(&mut rt, "run");
    let actions = rt.state.take_actions();
    assert!(
        matches!(&actions[..], [UiAction::RunVoiceEdit { instruction, model: LlmModel::Step35Flash, .. }] if instruction.starts_with("Fix grammar")),
        "{actions:?}"
    );
    assert_eq!(rt.state.voice_edit, VoiceEditStatus::Running);
    bounds(&rt, "result/running");
    click(&mut rt, "run");
    assert!(rt.state.take_actions().is_empty(), "a running edit can't start twice");

    set(&mut rt, |s| s.voice_edit = VoiceEditStatus::Done { output: "Done text.".into() });
    click(&mut rt, "result/copy");
    click(&mut rt, "result/paste");
    assert_eq!(rt.state.take_actions(), vec![UiAction::CopyText("Done text.".into()), UiAction::PasteText("Done text.".into())]);

    set(&mut rt, |s| s.voice_edit = VoiceEditStatus::Failed { message: "Step 3.5 Flash timed out".into() });
    click(&mut rt, "result/failed/retry");
    assert!(matches!(&rt.state.take_actions()[..], [UiAction::RunVoiceEdit { .. }]));
}

#[test]
fn hotwords_add_validate_and_remove() {
    let mut rt = demo_on(NavTab::Dictionary);
    let before = rt.state.hotwords.len();

    click(&mut rt, "add-hotword");
    assert!(rt.state.take_actions().is_empty(), "an empty draft adds nothing");

    set(&mut rt, |s| s.drafts.hotword = TextEdit::new("  stepfun "));
    bounds(&rt, "hotword-problem");
    click(&mut rt, "add-hotword");
    assert!(rt.state.take_actions().is_empty(), "duplicates are refused, ignoring case");

    set(&mut rt, |s| s.drafts.hotword = TextEdit::new(" Lora "));
    assert!(rt.find("hotword-problem").is_none());
    click(&mut rt, "add-hotword");
    assert_eq!(rt.state.take_actions(), vec![UiAction::AddHotword("Lora".into())]);
    assert_eq!(rt.state.hotwords.len(), before + 1);
    assert!(rt.state.drafts.hotword.text.is_empty());
    bounds(&rt, &format!("hotword-{before}"));

    click(&mut rt, "hotword-0/remove");
    assert_eq!(rt.state.take_actions(), vec![UiAction::RemoveHotword("StepFun".into())]);

    set(&mut rt, |s| {
        s.hotwords = (0..HOTWORDS_MAX).map(|i| HotwordRow { word: format!("w{i}") }).collect();
        s.drafts.hotword = TextEdit::new("one more");
    });
    assert_eq!(rt.state.hotword_problem(), Some(HotwordProblem::Full));
    bounds(&rt, "hotword-problem");
    bounds(&rt, "hotword-count");
    click(&mut rt, "add-hotword");
    assert!(rt.state.take_actions().is_empty());
}

#[test]
fn shortcuts_add_and_remove() {
    let mut rt = demo_on(NavTab::Dictionary);
    set(&mut rt, |s| {
        s.drafts.shortcut_trigger = TextEdit::new("addr");
        s.drafts.shortcut_replacement = TextEdit::new("1 Infinite Loop");
    });
    click(&mut rt, "add-shortcut");
    let actions = rt.state.take_actions();
    let [UiAction::AddShortcut(row)] = &actions[..] else { panic!("{actions:?}") };
    assert_eq!((row.trigger.as_str(), row.replacement.as_str()), ("addr", "1 Infinite Loop"));
    bounds(&rt, &format!("shortcut-{}", row.id));

    click(&mut rt, "shortcut-s1/delete");
    assert_eq!(rt.state.take_actions(), vec![UiAction::RemoveShortcut { id: "s1".into() }]);
    assert!(rt.find("shortcut-s1").is_none());
}

#[test]
fn presets_select_create_and_delete() {
    let mut rt = demo_on(NavTab::Presets);
    for id in ["raw", "clean", "casual", "professional", "code"] {
        bounds(&rt, &format!("preset-{id}"));
        assert!(rt.find(&format!("preset-{id}/delete")).is_none(), "built-ins can't be deleted");
    }
    click(&mut rt, "preset-casual/prompt");
    assert_eq!(rt.state.settings.active_preset, "casual");
    assert!(matches!(&rt.state.take_actions()[..], [UiAction::SettingsChanged(s)] if s.active_preset == "casual"));

    click(&mut rt, "create-preset");
    assert!(rt.state.take_actions().is_empty(), "a preset needs a name and a prompt");
    set(&mut rt, |s| {
        s.drafts.preset_name = TextEdit::new("Release notes");
        s.drafts.preset_prompt = TextEdit::new("One line per change.");
    });
    click(&mut rt, "create-preset");
    let actions = rt.state.take_actions();
    let [UiAction::CreatePreset(preset)] = &actions[..] else { panic!("{actions:?}") };
    assert!(!preset.builtin);

    let tile = format!("preset-{}", preset.id);
    click(&mut rt, &tile);
    rt.state.take_actions();
    click(&mut rt, &format!("{tile}/delete"));
    let actions = rt.state.take_actions();
    assert_eq!(actions[0], UiAction::DeletePreset { id: preset.id.clone() });
    assert!(matches!(&actions[1..], [UiAction::SettingsChanged(s)] if s.active_preset == "clean"), "{actions:?}");
    assert!(rt.find(&tile).is_none());
}

#[test]
fn settings_api_key_and_connection() {
    let mut s = DashboardState::demo();
    s.tab = NavTab::Settings;
    s.api_key_saved = false;
    s.connection = ConnectionStatus::Untested;
    let mut rt = dashboard(s, true, TALL);
    click(&mut rt, "save-key");
    click(&mut rt, "test-connection");
    assert!(rt.state.take_actions().is_empty(), "nothing to save or test yet");

    set(&mut rt, |s| s.drafts.api_key = TextEdit::new("sk-step-123"));
    click(&mut rt, "save-key");
    assert_eq!(rt.state.take_actions(), vec![UiAction::SaveApiKey("sk-step-123".into())]);
    assert!(rt.state.api_key_saved && rt.state.drafts.api_key.text.is_empty());

    click(&mut rt, "test-connection");
    assert_eq!(rt.state.take_actions(), vec![UiAction::TestConnection]);
    assert_eq!(rt.state.connection, ConnectionStatus::Testing);
    click(&mut rt, "test-connection");
    assert!(rt.state.take_actions().is_empty(), "one test at a time");

    set(&mut rt, |s| s.connection = ConnectionStatus::Connected { balance: Some("¥ 12.00".into()) });
    bounds(&rt, "connection-status/balance");
}

fn changed(rt: &mut Runtime<DashboardState>) -> DashboardSettings {
    let actions = rt.state.take_actions();
    match &actions[..] {
        [UiAction::SettingsChanged(s)] => s.clone(),
        other => panic!("expected one SettingsChanged, got {other:?}"),
    }
}

#[test]
fn settings_controls_change_settings() {
    let mut rt = demo_on(NavTab::Settings);

    click(&mut rt, "channel/control/segment1");
    assert_eq!(changed(&mut rt).channel, Channel::ApiAi);

    assert!(rt.find("second-pass").is_none(), "second pass is a streaming setting");
    click(&mut rt, "asr-mode/control/segment1");
    assert_eq!(changed(&mut rt).asr_mode, AsrMode::Sse3Max);
    click(&mut rt, "asr-mode/control/segment2");
    assert_eq!(changed(&mut rt).asr_mode, AsrMode::Ws);
    click(&mut rt, "second-pass/switch");
    assert!(changed(&mut rt).second_pass);

    click(&mut rt, "itn/switch");
    assert!(!changed(&mut rt).itn);
    click(&mut rt, "hey-step/switch");
    assert!(!changed(&mut rt).hey_step_prefix);
    for key in ["auto-paste", "restore-clipboard", "earcons", "reduce-motion"] {
        click(&mut rt, &format!("{key}/switch"));
        changed(&mut rt);
    }
    let s = &rt.state.settings;
    assert!(!s.auto_paste && !s.restore_clipboard && !s.earcons && s.reduce_motion);

    click(&mut rt, "theme/control/segment2");
    assert_eq!(changed(&mut rt).theme, ThemeMode::Dark);
}

#[test]
fn settings_selects_open_one_at_a_time_and_choose() {
    let mut rt = demo_on(NavTab::Settings);
    let cases: [(&str, Picker, usize); 5] = [
        ("language", Picker::Language, 2),
        ("llm-model", Picker::LlmModel, 2),
        ("dictate-hotkey", Picker::DictateHotkey, 3),
        ("voice-edit-hotkey", Picker::VoiceEditHotkey, 4),
        ("input-device", Picker::InputDevice, 2),
    ];
    for (key, picker, option) in cases {
        click(&mut rt, &format!("{key}-trigger"));
        assert_eq!(rt.state.open_picker, Some(picker));
        bounds(&rt, &format!("{key}-content"));
        // Options sit under the listbox's own keyed wrappers; one select is open at a time.
        click(&mut rt, &format!("rows/option{option}"));
        assert_eq!(rt.state.open_picker, None, "{key}");
        changed(&mut rt);
    }
    let s = &rt.state.settings;
    assert_eq!(s.language, Language::Zh);
    assert_eq!(s.llm_model, LlmModel::Step5);
    assert_eq!(s.dictate_hotkey, Hotkey::CapsLock);
    assert_eq!(s.voice_edit_hotkey, Hotkey::F13);
    assert_eq!(s.input_device.as_deref(), Some("Shure MV7"));

    click(&mut rt, "language-trigger");
    click(&mut rt, "language-trigger");
    assert_eq!(rt.state.open_picker, None, "the trigger closes what it opened");
}

#[test]
fn embedded_stepfun_app_icon_is_accepted_by_rune() {
    rune::set_app_icon(crate::theme::brand::APP_ICON_PNG).expect("embedded StepFun desktop icon must decode");
}

#[test]
fn explicit_theme_overrides_the_system() {
    for (theme, system_dark) in [(ThemeMode::Light, true), (ThemeMode::Dark, false)] {
        let mut s = DashboardState::demo();
        s.settings.theme = theme;
        s.tab = NavTab::Settings;
        let rt = dashboard(s, system_dark, (1100.0, 720.0));
        bounds(&rt, "settings");
    }
}

#[test]
fn pill_phase_morph_animates_smoothly_and_respects_reduce_motion() {
    // Animated phase change springs from IDLE_SIZE.0 (168) to CARD_WIDTH (420) without snapping,
    // and settles cleanly within the sub-300 ms budget.
    let mut rt = pill(PillPhase::Idle);
    rt.update(|s, tx| {
        tx.animated();
        s.phase = listening(false, false);
    });
    rt.frame(0.0);
    rt.frame(0.06);
    let mid_w = bounds(&rt, "pill")[2];
    assert!(
        mid_w > super::pill::IDLE_SIZE.0 + 5.0 && mid_w < super::pill::CARD_WIDTH - 5.0,
        "pill should be mid-spring at 60 ms, got width {mid_w}"
    );
    // Interrupt mid-flight back to Idle; critically damped spring retargets cleanly.
    rt.update(|s, tx| {
        tx.animated();
        s.phase = PillPhase::Idle;
    });
    rt.frame(0.08);
    rt.frame(0.60);
    let settled_w = bounds(&rt, "pill")[2];
    assert!(
        (settled_w - super::pill::IDLE_SIZE.0).abs() < 1.0,
        "interrupted pill did not settle to idle width: {settled_w}"
    );

    // With reduce_motion enabled, the pill lands at target geometry on the very next frame.
    let mut reduced = pill(PillPhase::Idle);
    reduced.update(|s, tx| {
        s.reduce_motion = true;
        tx.animated();
        s.phase = listening(false, false);
    });
    reduced.frame(0.0);
    let immediate_w = bounds(&reduced, "pill")[2];
    assert!(
        (immediate_w - super::pill::CARD_WIDTH).abs() < 1.0,
        "reduce_motion pill should land immediately, got {immediate_w}"
    );
}

#[test]
fn tab_switch_swaps_page_instantly_while_gliding_active_dot() {
    let mut rt = demo_on(NavTab::History);
    let start_y = bounds(&rt, "nav-active-dot")[1];

    click(&mut rt, &nav_key(NavTab::Settings));
    // Old page unmounts immediately (no 300 ms ghost overlap on tab switches).
    assert!(rt.presented("history").is_none(), "previous tab page must not linger on tab switch");
    bounds(&rt, "settings");

    // Active dot is mid-flight at 90 ms and settled by 260 ms.
    rt.frame(0.09);
    let mid_y = bounds(&rt, "nav-active-dot")[1];
    rt.frame(0.26);
    let end_y = bounds(&rt, "nav-active-dot")[1];
    assert!(end_y > start_y + 40.0, "settings nav dot should sit below history: {start_y} -> {end_y}");
    assert!(mid_y > start_y + 2.0 && mid_y < end_y - 2.0, "nav dot should glide at 90 ms: start={start_y} mid={mid_y} end={end_y}");
}

#[test]
fn preset_selection_glides_radio_dot_and_settles() {
    let mut rt = demo_on(NavTab::Presets);
    let start_y = bounds(&rt, "preset-radio-dot")[1];

    click(&mut rt, "preset-code/prompt");
    rt.frame(0.09);
    let mid_y = bounds(&rt, "preset-radio-dot")[1];
    rt.frame(0.26);
    let end_y = bounds(&rt, "preset-radio-dot")[1];
    assert!(end_y > start_y + 40.0, "code preset radio dot should sit below clean: {start_y} -> {end_y}");
    assert!(mid_y > start_y + 2.0 && mid_y < end_y - 2.0, "radio dot should glide at 90 ms: start={start_y} mid={mid_y} end={end_y}");
}
