//! View models: the plain data the pill and dashboard draw, and the actions they emit. The app
//! maps `stepmurmur-core` state into these and handles the actions; the UI never calls into
//! the core itself.

use std::collections::BTreeSet;
use std::sync::Arc;

use rune::{Live, LiveText, TextEdit};

/// Where an action goes: the sink when one is set, else the state's `pending_actions` queue for
/// the app to drain.
pub type ActionSink<A> = Arc<dyn Fn(A) + Send + Sync>;

fn dispatch<A>(sink: &Option<ActionSink<A>>, pending: &mut Vec<A>, action: A) {
    match sink {
        Some(sink) => sink(action),
        None => pending.push(action),
    }
}

// ── Pill ───────────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub enum PillPhase {
    Idle,
    Listening { hands_free: bool, voice_edit: bool, elapsed_secs: u32, model_label: String },
    Transcribing { label: String },
    Formatting { label: String },
    Done { word_count: usize, pasted: bool },
    ResultCard { title: String, instruction: String, output: String, has_selection: bool },
    Error { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PillAction {
    ToggleDictation,
    StopDictation,
    Cancel,
    OpenDashboard,
    CopyText(String),
    PasteText(String),
    /// Closes the result card or the error the pill shows.
    DismissCard,
}

/// The resting waveform bar scale: a short tick, so a silent bar still reads as a bar.
pub const BAR_REST: f32 = 0.18;
pub const BAR_COUNT: usize = 9;

pub struct PillState {
    pub phase: PillPhase,
    /// The dictation hotkey as the pill's keycap shows it, e.g. `"R-Alt"`.
    pub hotkey_hint: String,
    /// Mirrors the user's Reduce Motion preference into the floating pill overlay.
    pub reduce_motion: bool,
    /// Smoothed input RMS, 0 to 1, published at audio rate without rebuilding the view.
    pub level: Live<f32>,
    /// The waveform's bar scales, 0 to 1, staggered by the producer.
    pub bar_levels: [Live<f32>; BAR_COUNT],
    /// Committed streaming text.
    pub partial_text: LiveText,
    /// The unstable tail the recogniser may still revise.
    pub stash_text: LiveText,
    pub pending_actions: Vec<PillAction>,
    pub on_action: Option<ActionSink<PillAction>>,
}

impl PillState {
    pub fn new(hotkey_hint: impl Into<String>) -> PillState {
        PillState {
            phase: PillPhase::Idle,
            hotkey_hint: hotkey_hint.into(),
            reduce_motion: false,
            level: Live::new(0.0),
            bar_levels: std::array::from_fn(|_| Live::new(BAR_REST)),
            partial_text: LiveText::new(""),
            stash_text: LiveText::new(""),
            pending_actions: Vec::new(),
            on_action: None,
        }
    }

    pub fn emit(&mut self, action: PillAction) {
        dispatch(&self.on_action, &mut self.pending_actions, action);
    }

    pub fn take_actions(&mut self) -> Vec<PillAction> {
        std::mem::take(&mut self.pending_actions)
    }
}

impl Default for PillState {
    fn default() -> Self {
        PillState::new("R-Alt")
    }
}

// ── Dashboard ──────────────────────────────────────────────────────────────────────────────

/// A closed set of options a segmented control or select picks from, each with its label.
pub trait Choice: Copy + PartialEq + 'static {
    const ALL: &'static [Self];
    fn label(self) -> &'static str;

    fn index(self) -> usize {
        Self::ALL.iter().position(|v| *v == self).unwrap_or(0)
    }
    fn labels() -> Vec<&'static str> {
        Self::ALL.iter().map(|v| v.label()).collect()
    }
    fn from_label(label: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.label() == label)
    }
}

macro_rules! choice {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $label:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            #[default]
            $($variant),+
        }
        impl Choice for $name {
            const ALL: &'static [$name] = &[$($name::$variant),+];
            fn label(self) -> &'static str {
                match self { $($name::$variant => $label),+ }
            }
        }
    };
}

choice!(NavTab {
    History => "History",
    VoiceEdit => "Voice Edit",
    Dictionary => "Dictionary",
    Presets => "Presets",
    Settings => "Settings",
});

choice!(
    /// Which StepFun endpoint and billing plan requests go to.
    Channel {
        StepPlanAi => "Step Plan .ai",
        ApiAi => "API .ai",
        StepPlanCom => "Step Plan .com",
        ApiCom => "API .com",
        Custom => "Custom",
    }
);

choice!(AsrMode {
    Sse25 => "StepAudio 2.5 (SSE)",
    Sse3Max => "StepAudio 3 Max (SSE)",
    Ws => "StepAudio 2.5 (WS)",
});

choice!(Language {
    Auto => "Auto",
    En => "en",
    Zh => "zh",
    Ja => "ja",
    Ko => "ko",
    Fr => "fr",
    Es => "es",
});

choice!(LlmModel {
    Step35Flash => "step-3.5-flash",
    Step37Flash => "step-3.7-flash",
    Step5 => "step-5",
});

choice!(Hotkey {
    RightAlt => "Right Alt",
    RightCtrl => "Right Ctrl",
    RightSuper => "Right Super",
    CapsLock => "Caps Lock",
    F13 => "F13",
    Pause => "Pause",
});

choice!(ThemeMode {
    System => "System",
    Light => "Light",
    Dark => "Dark",
});

impl Channel {
    /// The plan name the sidebar shows.
    pub fn plan(self) -> &'static str {
        match self {
            Channel::StepPlanAi | Channel::StepPlanCom => "Step Plan",
            Channel::ApiAi | Channel::ApiCom => "API",
            Channel::Custom => "Custom endpoint",
        }
    }
}

impl AsrMode {
    /// The model name, as the sidebar and the pill show it.
    pub fn model(self) -> &'static str {
        match self {
            AsrMode::Sse25 => "StepAudio 2.5 ASR",
            AsrMode::Sse3Max => "StepAudio 3 ASR",
            AsrMode::Ws => "StepAudio 2.5 Stream",
        }
    }
}

impl LlmModel {
    pub fn display(self) -> &'static str {
        match self {
            LlmModel::Step35Flash => "Step 3.5 Flash",
            LlmModel::Step37Flash => "Step 3.7 Flash",
            LlmModel::Step5 => "Step 5",
        }
    }
}

impl Hotkey {
    /// The short keycap form, e.g. `R-Alt`.
    pub fn keycap(self) -> &'static str {
        match self {
            Hotkey::RightAlt => "R-Alt",
            Hotkey::RightCtrl => "R-Ctrl",
            Hotkey::RightSuper => "R-Super",
            Hotkey::CapsLock => "Caps",
            Hotkey::F13 => "F13",
            Hotkey::Pause => "Pause",
        }
    }
}

/// Hotwords StepFun biases recognition towards in real time; beyond this the commit is re-run.
pub const HOTWORDS_REALTIME: usize = 30;
pub const HOTWORDS_MAX: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub struct TakeRow {
    pub id: String,
    /// When it was taken, as the card shows it (`"14:32"`, `"Yesterday 09:10"`).
    pub when: String,
    /// The app the text went into.
    pub app: String,
    pub model: String,
    pub preset: String,
    pub text: String,
    /// The transcript before formatting; `None` when formatting left it as it was.
    pub raw_text: Option<String>,
    pub word_count: usize,
    pub latency_ms: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotwordRow {
    pub word: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutRow {
    pub id: String,
    pub trigger: String,
    pub replacement: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetRow {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub builtin: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashboardSettings {
    pub channel: Channel,
    pub asr_mode: AsrMode,
    pub language: Language,
    pub itn: bool,
    /// Re-run the whole utterance on commit (streaming mode only).
    pub second_pass: bool,
    pub llm_model: LlmModel,
    pub hey_step_prefix: bool,
    pub dictate_hotkey: Hotkey,
    pub voice_edit_hotkey: Hotkey,
    /// `None` is the system default input.
    pub input_device: Option<String>,
    pub auto_paste: bool,
    pub restore_clipboard: bool,
    pub earcons: bool,
    pub reduce_motion: bool,
    pub theme: ThemeMode,
    pub active_preset: String,
}

impl Default for DashboardSettings {
    fn default() -> Self {
        DashboardSettings {
            channel: Channel::StepPlanAi,
            asr_mode: AsrMode::Sse25,
            language: Language::Auto,
            itn: true,
            second_pass: false,
            llm_model: LlmModel::Step35Flash,
            hey_step_prefix: true,
            dictate_hotkey: Hotkey::RightAlt,
            voice_edit_hotkey: Hotkey::RightCtrl,
            input_device: None,
            auto_paste: true,
            restore_clipboard: true,
            earcons: true,
            reduce_motion: false,
            theme: ThemeMode::System,
            active_preset: "clean".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsageSummary {
    pub takes: usize,
    pub words: usize,
    pub avg_latency_ms: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ConnectionStatus {
    #[default]
    Untested,
    Testing,
    Connected { balance: Option<String> },
    Failed { message: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum VoiceEditStatus {
    #[default]
    Idle,
    Running,
    Done { output: String },
    Failed { message: String },
}

/// A select the dashboard has open; one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    Language,
    LlmModel,
    DictateHotkey,
    VoiceEditHotkey,
    InputDevice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    StartDictation,
    CopyTake { id: String },
    PasteTake { id: String },
    DeleteTake { id: String },
    RunVoiceEdit { input: String, instruction: String, model: LlmModel },
    CopyText(String),
    PasteText(String),
    AddHotword(String),
    RemoveHotword(String),
    AddShortcut(ShortcutRow),
    RemoveShortcut { id: String },
    CreatePreset(PresetRow),
    DeletePreset { id: String },
    SaveApiKey(String),
    TestConnection,
    /// Any setting changed; carries the whole new set.
    SettingsChanged(DashboardSettings),
}

/// The text the dashboard's fields hold while the user types.
#[derive(Clone, Debug, Default)]
pub struct Drafts {
    pub search: TextEdit,
    pub edit_input: TextEdit,
    pub edit_instruction: TextEdit,
    pub hotword: TextEdit,
    pub shortcut_trigger: TextEdit,
    pub shortcut_replacement: TextEdit,
    pub preset_name: TextEdit,
    pub preset_prompt: TextEdit,
    pub api_key: TextEdit,
}

pub struct DashboardState {
    pub tab: NavTab,
    pub takes: Vec<TakeRow>,
    pub usage: UsageSummary,
    pub hotwords: Vec<HotwordRow>,
    pub shortcuts: Vec<ShortcutRow>,
    pub presets: Vec<PresetRow>,
    pub settings: DashboardSettings,
    pub connection: ConnectionStatus,
    pub voice_edit: VoiceEditStatus,
    /// Whether a key is stored, so the field can say so without holding it.
    pub api_key_saved: bool,
    pub audio_devices: Vec<String>,
    pub drafts: Drafts,
    /// Takes whose raw transcript is shown.
    pub raw_visible: BTreeSet<String>,
    pub open_picker: Option<Picker>,
    pub pending_actions: Vec<UiAction>,
    pub on_action: Option<ActionSink<UiAction>>,
}

impl DashboardState {
    pub fn new(settings: DashboardSettings, presets: Vec<PresetRow>) -> DashboardState {
        DashboardState {
            tab: NavTab::History,
            takes: Vec::new(),
            usage: UsageSummary::default(),
            hotwords: Vec::new(),
            shortcuts: Vec::new(),
            presets,
            settings,
            connection: ConnectionStatus::default(),
            voice_edit: VoiceEditStatus::default(),
            api_key_saved: false,
            audio_devices: Vec::new(),
            drafts: Drafts::default(),
            raw_visible: BTreeSet::new(),
            open_picker: None,
            pending_actions: Vec::new(),
            on_action: None,
        }
    }

    pub fn emit(&mut self, action: UiAction) {
        dispatch(&self.on_action, &mut self.pending_actions, action);
    }

    pub fn take_actions(&mut self) -> Vec<UiAction> {
        std::mem::take(&mut self.pending_actions)
    }

    /// Applies `change` to the settings and reports the new set.
    pub fn update_settings(&mut self, change: impl FnOnce(&mut DashboardSettings)) {
        change(&mut self.settings);
        self.emit(UiAction::SettingsChanged(self.settings.clone()));
    }

    /// The built-in presets, as StepMurmur ships them.
    pub fn builtin_presets() -> Vec<PresetRow> {
        let preset = |id: &str, name: &str, prompt: &str| PresetRow {
            id: id.into(),
            name: name.into(),
            prompt: prompt.into(),
            builtin: true,
        };
        vec![
            preset("raw", "Raw", "Insert the transcript exactly as recognised. No rewriting."),
            preset("clean", "Clean", "Remove fillers and false starts, fix punctuation and casing. Keep the speaker's words."),
            preset("casual", "Casual", "Rewrite as a relaxed chat message. Short sentences, contractions, no sign-off."),
            preset("professional", "Professional", "Rewrite as clear, courteous workplace prose. Keep every fact and commitment."),
            preset("code", "Code", "Format as developer text: identifiers in backticks, shell commands verbatim, terse imperative tone."),
        ]
    }

    /// A populated dashboard for headless scenes and tests.
    pub fn demo() -> DashboardState {
        let mut s = DashboardState::new(DashboardSettings::default(), Self::builtin_presets());
        let take = |id: &str, when: &str, app: &str, preset: &str, text: &str, raw: Option<&str>, latency_ms| TakeRow {
            id: id.into(),
            when: when.into(),
            app: app.into(),
            model: "StepAudio 2.5 ASR".into(),
            preset: preset.into(),
            text: text.into(),
            raw_text: raw.map(Into::into),
            word_count: text.split_whitespace().count(),
            latency_ms,
        };
        s.takes = vec![
            take(
                "t3",
                "14:32",
                "Slack",
                "Casual",
                "Pushed the ASR fix. Can you rerun the eval on the staging bucket before lunch?",
                Some("um so I pushed the the ASR fix uh can you rerun the eval on the staging bucket before lunch"),
                412,
            ),
            take(
                "t2",
                "11:05",
                "VS Code",
                "Code",
                "Rename `session_id` to `take_id` in `store.rs` and run `cargo test -p stepmurmur-core`.",
                Some("rename session id to take id in store dot rs and run cargo test dash p stepmurmur core"),
                538,
            ),
            take(
                "t1",
                "Yesterday 18:47",
                "Firefox",
                "Professional",
                "Thanks for the walkthrough. I will send the latency numbers for Step 3.5 Flash by Friday.",
                None,
                366,
            ),
        ];
        s.usage = UsageSummary {
            takes: 128,
            words: 9_412,
            avg_latency_ms: s.takes.iter().map(|t| t.latency_ms).sum::<u32>() / s.takes.len() as u32,
        };
        s.hotwords = ["StepFun", "StepAudio", "Rune", "Taffy", "wgpu", "Wayland", "rusqlite"]
            .into_iter()
            .map(|w| HotwordRow { word: w.into() })
            .collect();
        s.shortcuts = vec![
            ShortcutRow { id: "s1".into(), trigger: "my email".into(), replacement: "parth@example.com".into() },
            ShortcutRow { id: "s2".into(), trigger: "sig".into(), replacement: "Best, Parth".into() },
        ];
        s.connection = ConnectionStatus::Connected { balance: Some("¥ 128.40".into()) };
        s.api_key_saved = true;
        s.audio_devices = vec!["Built-in Microphone".into(), "Shure MV7".into(), "Jabra Evolve2 65".into()];
        s.drafts.edit_input = TextEdit::new("we should probably like move the launch to next week because the asr eval isnt done yet");
        s.drafts.edit_instruction = TextEdit::new("Tighten and make it professional");
        s.voice_edit = VoiceEditStatus::Done {
            output: "Let's move the launch to next week. The ASR evaluation is not finished yet.".into(),
        };
        s
    }
}

/// What stops the hotword draft from being added; `None` when it can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotwordProblem {
    Empty,
    Duplicate,
    Full,
}

impl HotwordProblem {
    pub fn message(self) -> &'static str {
        match self {
            HotwordProblem::Empty => "Type a word or phrase to add",
            HotwordProblem::Duplicate => "Already in your hotwords",
            HotwordProblem::Full => "StepFun takes up to 1000 hotwords",
        }
    }
}

/// The edits the dashboard makes. Each applies to this state, so the window answers at once,
/// then reports to the app as a [`UiAction`].
impl DashboardState {
    pub fn delete_take(&mut self, id: &str) {
        self.takes.retain(|t| t.id != id);
        self.raw_visible.remove(id);
        self.emit(UiAction::DeleteTake { id: id.into() });
    }

    pub fn toggle_raw(&mut self, id: &str) {
        if !self.raw_visible.remove(id) {
            self.raw_visible.insert(id.into());
        }
    }

    pub fn hotword_problem(&self) -> Option<HotwordProblem> {
        let word = self.drafts.hotword.text.trim();
        if word.is_empty() {
            Some(HotwordProblem::Empty)
        } else if self.hotwords.iter().any(|h| h.word.eq_ignore_ascii_case(word)) {
            Some(HotwordProblem::Duplicate)
        } else if self.hotwords.len() >= HOTWORDS_MAX {
            Some(HotwordProblem::Full)
        } else {
            None
        }
    }

    pub fn submit_hotword(&mut self) {
        if self.hotword_problem().is_some() {
            return;
        }
        let word = self.drafts.hotword.text.trim().to_owned();
        self.drafts.hotword.clear();
        self.hotwords.push(HotwordRow { word: word.clone() });
        self.emit(UiAction::AddHotword(word));
    }

    pub fn remove_hotword(&mut self, word: &str) {
        self.hotwords.retain(|h| h.word != word);
        self.emit(UiAction::RemoveHotword(word.into()));
    }

    pub fn can_add_shortcut(&self) -> bool {
        let trigger = self.drafts.shortcut_trigger.text.trim();
        !trigger.is_empty()
            && !self.drafts.shortcut_replacement.text.trim().is_empty()
            && !self.shortcuts.iter().any(|s| s.trigger.eq_ignore_ascii_case(trigger))
    }

    pub fn submit_shortcut(&mut self) {
        if !self.can_add_shortcut() {
            return;
        }
        let row = ShortcutRow {
            id: uuid::Uuid::new_v4().to_string(),
            trigger: self.drafts.shortcut_trigger.text.trim().to_owned(),
            replacement: self.drafts.shortcut_replacement.text.trim().to_owned(),
        };
        self.drafts.shortcut_trigger.clear();
        self.drafts.shortcut_replacement.clear();
        self.shortcuts.push(row.clone());
        self.emit(UiAction::AddShortcut(row));
    }

    pub fn remove_shortcut(&mut self, id: &str) {
        self.shortcuts.retain(|s| s.id != id);
        self.emit(UiAction::RemoveShortcut { id: id.into() });
    }

    pub fn select_preset(&mut self, id: &str) {
        if self.settings.active_preset != id {
            self.update_settings(|s| s.active_preset = id.into());
        }
    }

    pub fn can_create_preset(&self) -> bool {
        let name = self.drafts.preset_name.text.trim();
        !name.is_empty()
            && !self.drafts.preset_prompt.text.trim().is_empty()
            && !self.presets.iter().any(|p| p.name.eq_ignore_ascii_case(name))
    }

    pub fn submit_preset(&mut self) {
        if !self.can_create_preset() {
            return;
        }
        let row = PresetRow {
            id: uuid::Uuid::new_v4().to_string(),
            name: self.drafts.preset_name.text.trim().to_owned(),
            prompt: self.drafts.preset_prompt.text.trim().to_owned(),
            builtin: false,
        };
        self.drafts.preset_name.clear();
        self.drafts.preset_prompt.clear();
        self.presets.push(row.clone());
        self.emit(UiAction::CreatePreset(row));
    }

    /// Deletes a custom preset; the built-ins stay. Deleting the active one falls back to Clean.
    pub fn delete_preset(&mut self, id: &str) {
        if !self.presets.iter().any(|p| p.id == id && !p.builtin) {
            return;
        }
        self.presets.retain(|p| p.id != id);
        self.emit(UiAction::DeletePreset { id: id.into() });
        if self.settings.active_preset == id {
            self.select_preset("clean");
        }
    }

    pub fn can_run_voice_edit(&self) -> bool {
        self.voice_edit != VoiceEditStatus::Running
            && !self.drafts.edit_input.text.trim().is_empty()
            && !self.drafts.edit_instruction.text.trim().is_empty()
    }

    pub fn run_voice_edit(&mut self) {
        if !self.can_run_voice_edit() {
            return;
        }
        self.voice_edit = VoiceEditStatus::Running;
        self.emit(UiAction::RunVoiceEdit {
            input: self.drafts.edit_input.text.clone(),
            instruction: self.drafts.edit_instruction.text.trim().to_owned(),
            model: self.settings.llm_model,
        });
    }

    pub fn save_api_key(&mut self) {
        let key = self.drafts.api_key.text.trim().to_owned();
        if key.is_empty() {
            return;
        }
        self.drafts.api_key.clear();
        self.api_key_saved = true;
        self.connection = ConnectionStatus::Untested;
        self.emit(UiAction::SaveApiKey(key));
    }

    pub fn test_connection(&mut self) {
        if self.connection == ConnectionStatus::Testing {
            return;
        }
        self.connection = ConnectionStatus::Testing;
        self.emit(UiAction::TestConnection);
    }
}
