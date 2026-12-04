//! Coordinates `stepmurmur-core`, the Rune dashboard and floating pill, and Linux platform
//! services (audio capture, evdev hotkeys, Wayland paste, tray icon, and single-instance IPC).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{AppHandle, ColorScheme, Live, LiveText, OverlayHandle, Tray, TrayEvent, TrayItem, TraySpec};
use stepmurmur_core::config::{
    AppConfig, AsrMode as CoreAsrMode, AsrSseModel, DEFAULT_STREAM_ASR_MODEL, EndpointChannel, GLOBAL_WS,
    STEP_PLAN_GLOBAL_HTTP, ThemePreference,
};
use stepmurmur_core::machine::{
    CaptureKind, DictationEffect, DictationEvent, DictationMachine, DictationPhase, FocusedContext,
};
use stepmurmur_core::presets::{
    PolishPreset, all_presets, build_polish_messages, build_voice_edit_messages, resolve_preset,
};
use stepmurmur_core::shortcuts::{ShortcutRule, apply_shortcuts};
use stepmurmur_core::stepfun::{
    AccountInfo, ConnectionCheck, StepFunClient, StreamAsrEvent, TranscribeOptions,
};
use stepmurmur_core::store::{Hotword, NewTake, Store, TakeRecord, UsageStats};
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::{mpsc, oneshot};

use crate::platform::audio::{AudioCapture, EarconPlayer, InputDevice, list_input_devices};
use crate::platform::hotkeys::{GlobalHotkeyListener, HotkeyEvent};
use crate::platform::injector::{
    capture_focused_context, capture_window_context, paste_into_focused_window, set_clipboard_text,
};
use crate::platform::ipc::{IpcCommand, SingleInstanceServer, socket_path};
use crate::theme;
use crate::ui::model::{
    AsrMode as UiAsrMode, BAR_COUNT, BAR_REST, Channel, Choice, ConnectionStatus, DashboardSettings,
    DashboardState, HOTWORDS_REALTIME, Hotkey, HotwordRow, Language, LlmModel, PillAction, PillPhase,
    PillState, PresetRow, ShortcutRow, TakeRow, ThemeMode, UiAction, UsageSummary, VoiceEditStatus,
};

const TAKES_LIMIT: usize = 200;
const PASTE_FOCUS_SETTLE: Duration = Duration::from_millis(120);
const TRAY_APP_ID: &str = "ai.stepmurmur.app";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// ── Config & Store <-> UI Model Conversions ────────────────────────────────────────────────

pub fn channel_to_ui(channel: &EndpointChannel) -> Channel {
    match channel {
        EndpointChannel::StepPlanGlobal => Channel::StepPlanAi,
        EndpointChannel::PayAsYouGoGlobal => Channel::ApiAi,
        EndpointChannel::StepPlanChina => Channel::StepPlanCom,
        EndpointChannel::PayAsYouGoChina => Channel::ApiCom,
        EndpointChannel::Custom { .. } => Channel::Custom,
    }
}

pub fn channel_from_ui(channel: Channel, existing: &EndpointChannel) -> EndpointChannel {
    match channel {
        Channel::StepPlanAi => EndpointChannel::StepPlanGlobal,
        Channel::ApiAi => EndpointChannel::PayAsYouGoGlobal,
        Channel::StepPlanCom => EndpointChannel::StepPlanChina,
        Channel::ApiCom => EndpointChannel::PayAsYouGoChina,
        Channel::Custom => match existing {
            EndpointChannel::Custom { http_base_url, ws_url } => EndpointChannel::Custom {
                http_base_url: http_base_url.clone(),
                ws_url: ws_url.clone(),
            },
            _ => EndpointChannel::Custom {
                http_base_url: STEP_PLAN_GLOBAL_HTTP.to_string(),
                ws_url: GLOBAL_WS.to_string(),
            },
        },
    }
}

pub fn asr_mode_to_ui(mode: &CoreAsrMode) -> UiAsrMode {
    match mode {
        CoreAsrMode::Sse {
            model: AsrSseModel::StepAudio25,
        } => UiAsrMode::Sse25,
        CoreAsrMode::Sse {
            model: AsrSseModel::StepAudio3Max,
        } => UiAsrMode::Sse3Max,
        CoreAsrMode::Stream { .. } => UiAsrMode::Ws,
    }
}

pub fn asr_mode_from_ui(mode: UiAsrMode, second_pass: bool, existing: &CoreAsrMode) -> CoreAsrMode {
    match mode {
        UiAsrMode::Sse25 => CoreAsrMode::Sse {
            model: AsrSseModel::StepAudio25,
        },
        UiAsrMode::Sse3Max => CoreAsrMode::Sse {
            model: AsrSseModel::StepAudio3Max,
        },
        UiAsrMode::Ws => {
            let model = match existing {
                CoreAsrMode::Stream { model, .. } if !model.trim().is_empty() => model.clone(),
                _ => DEFAULT_STREAM_ASR_MODEL.to_string(),
            };
            CoreAsrMode::Stream {
                model,
                full_rerun_on_commit: second_pass,
            }
        }
    }
}

pub fn language_to_ui(lang: &str) -> Language {
    match lang.trim().to_ascii_lowercase().as_str() {
        "en" => Language::En,
        "zh" => Language::Zh,
        "ja" => Language::Ja,
        "ko" => Language::Ko,
        "fr" => Language::Fr,
        "es" => Language::Es,
        _ => Language::Auto,
    }
}

pub fn language_from_ui(lang: Language) -> String {
    match lang {
        Language::Auto => String::new(),
        Language::En => "en".to_string(),
        Language::Zh => "zh".to_string(),
        Language::Ja => "ja".to_string(),
        Language::Ko => "ko".to_string(),
        Language::Fr => "fr".to_string(),
        Language::Es => "es".to_string(),
    }
}

pub fn llm_model_to_ui(model: &str) -> LlmModel {
    match model.trim() {
        "step-3.7-flash" => LlmModel::Step37Flash,
        "step-5" => LlmModel::Step5,
        _ => LlmModel::Step35Flash,
    }
}

pub fn llm_model_from_ui(model: LlmModel) -> String {
    model.label().to_string()
}

pub fn code_to_hotkey(code: u16, fallback: Hotkey) -> Hotkey {
    match code {
        100 => Hotkey::RightAlt,
        97 => Hotkey::RightCtrl,
        126 => Hotkey::RightSuper,
        58 => Hotkey::CapsLock,
        183 => Hotkey::F13,
        119 => Hotkey::Pause,
        _ => fallback,
    }
}

pub fn hotkey_to_code(hotkey: Hotkey) -> u16 {
    match hotkey {
        Hotkey::RightAlt => 100,
        Hotkey::RightCtrl => 97,
        Hotkey::RightSuper => 126,
        Hotkey::CapsLock => 58,
        Hotkey::F13 => 183,
        Hotkey::Pause => 119,
    }
}

pub fn theme_to_ui(theme: ThemePreference) -> ThemeMode {
    match theme {
        ThemePreference::System => ThemeMode::System,
        ThemePreference::Light => ThemeMode::Light,
        ThemePreference::Dark => ThemeMode::Dark,
    }
}

pub fn theme_from_ui(theme: ThemeMode) -> ThemePreference {
    match theme {
        ThemeMode::System => ThemePreference::System,
        ThemeMode::Light => ThemePreference::Light,
        ThemeMode::Dark => ThemePreference::Dark,
    }
}

pub fn theme_to_color_scheme(theme: ThemePreference) -> ColorScheme {
    match theme {
        ThemePreference::System => ColorScheme::System,
        ThemePreference::Light => ColorScheme::Light,
        ThemePreference::Dark => ColorScheme::Dark,
    }
}

pub fn config_to_dashboard_settings(config: &AppConfig) -> DashboardSettings {
    DashboardSettings {
        channel: channel_to_ui(&config.channel),
        asr_mode: asr_mode_to_ui(&config.asr_mode),
        language: language_to_ui(&config.language),
        itn: config.enable_itn,
        second_pass: config.asr_mode.full_rerun_on_commit(),
        llm_model: llm_model_to_ui(&config.llm_model),
        hey_step_prefix: config.hotkeys.hey_step_prefix_enabled,
        dictate_hotkey: code_to_hotkey(config.hotkeys.dictate_key, Hotkey::RightAlt),
        voice_edit_hotkey: code_to_hotkey(config.hotkeys.voice_edit_key, Hotkey::RightCtrl),
        input_device: (!config.audio_device.trim().is_empty()).then(|| config.audio_device.clone()),
        auto_paste: config.auto_paste,
        restore_clipboard: config.restore_clipboard,
        earcons: config.earcons_enabled,
        reduce_motion: config.reduce_motion,
        theme: theme_to_ui(config.theme),
        active_preset: config.active_preset_id.clone(),
    }
}

pub fn apply_dashboard_settings(config: &mut AppConfig, settings: &DashboardSettings) {
    config.channel = channel_from_ui(settings.channel, &config.channel);
    config.asr_mode = asr_mode_from_ui(settings.asr_mode, settings.second_pass, &config.asr_mode);
    config.language = language_from_ui(settings.language);
    config.enable_itn = settings.itn;
    config.llm_model = llm_model_from_ui(settings.llm_model);
    config.hotkeys.hey_step_prefix_enabled = settings.hey_step_prefix;
    config.hotkeys.dictate_key = hotkey_to_code(settings.dictate_hotkey);
    config.hotkeys.voice_edit_key = hotkey_to_code(settings.voice_edit_hotkey);
    config.audio_device = settings.input_device.clone().unwrap_or_default();
    config.auto_paste = settings.auto_paste;
    config.restore_clipboard = settings.restore_clipboard;
    config.earcons_enabled = settings.earcons;
    config.reduce_motion = settings.reduce_motion;
    config.theme = theme_from_ui(settings.theme);
    config.active_preset_id = settings.active_preset.clone();
}

pub fn friendly_model_name(model: &str) -> String {
    match model.trim() {
        "stepaudio-3-asr-max" => "StepAudio 3 ASR".to_string(),
        "stepaudio-2.5-asr" => "StepAudio 2.5 ASR".to_string(),
        "stepaudio-2.5-asr-stream" => "StepAudio 2.5 Stream".to_string(),
        "step-3.5-flash" => "Step 3.5 Flash".to_string(),
        "step-3.7-flash" => "Step 3.7 Flash".to_string(),
        "step-5" => "Step 5".to_string(),
        other => other.to_string(),
    }
}

/// Formats a Unix-millisecond timestamp into `"HH:MM"`, `"Yesterday HH:MM"`, or `"YYYY-MM-DD HH:MM"` (UTC).
pub fn format_timestamp(epoch_ms: i64, now_ms: i64) -> String {
    let secs = epoch_ms.div_euclid(1_000);
    let now_secs = now_ms.div_euclid(1_000);
    let day = secs.div_euclid(86_400);
    let now_day = now_secs.div_euclid(86_400);
    let sec_of_day = secs.rem_euclid(86_400);
    let hour = sec_of_day / 3_600;
    let minute = (sec_of_day % 3_600) / 60;

    if day == now_day {
        format!("{hour:02}:{minute:02}")
    } else if day + 1 == now_day {
        format!("Yesterday {hour:02}:{minute:02}")
    } else {
        let (year, month, dom) = civil_from_days(day);
        format!("{year:04}-{month:02}-{dom:02} {hour:02}:{minute:02}")
    }
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01 -> `(year, month, day)`).
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

pub fn take_to_row(record: &TakeRecord, presets: &[PolishPreset], now_ms: i64) -> TakeRow {
    let app = if !record.app_name.trim().is_empty() {
        record.app_name.clone()
    } else if record.kind == "voice_edit" {
        "Hey Step".to_string()
    } else {
        "Desktop".to_string()
    };
    let preset = if record.preset_id == "voice_edit" {
        "Voice Edit".to_string()
    } else {
        presets
            .iter()
            .find(|p| p.id == record.preset_id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| record.preset_id.clone())
    };
    let raw_text = (!record.raw_text.trim().is_empty() && record.raw_text != record.final_text)
        .then(|| record.raw_text.clone());

    TakeRow {
        id: record.id.clone(),
        when: format_timestamp(record.created_at, now_ms),
        app,
        model: friendly_model_name(&record.model),
        preset,
        text: record.final_text.clone(),
        raw_text,
        word_count: record.word_count,
        latency_ms: record.duration_ms.min(u64::from(u32::MAX)) as u32,
    }
}

pub fn hotword_to_row(hotword: &Hotword) -> HotwordRow {
    HotwordRow { word: hotword.word.clone() }
}

pub fn shortcut_to_row(rule: &ShortcutRule) -> ShortcutRow {
    ShortcutRow {
        id: rule.id.clone(),
        trigger: rule.trigger.clone(),
        replacement: rule.replacement.clone(),
    }
}

pub fn preset_to_row(preset: &PolishPreset) -> PresetRow {
    let prompt = if preset.system_prompt.trim().is_empty() {
        preset.description.clone()
    } else {
        preset.system_prompt.clone()
    };
    PresetRow {
        id: preset.id.clone(),
        name: preset.name.clone(),
        prompt,
        builtin: preset.builtin,
    }
}

pub fn usage_to_summary(stats: &UsageStats) -> UsageSummary {
    UsageSummary {
        takes: stats.total_takes as usize,
        words: stats.total_words as usize,
        avg_latency_ms: stats.avg_duration_ms.min(u64::from(u32::MAX)) as u32,
    }
}

/// Turns a raw `/models` + `/accounts` connection check into the UI status, failing fast
/// when the active channel does not expose the ASR model StepMurmur needs (for example an
/// expired Step Plan whose `/step_plan/v1/models` still returns HTTP 200 with only chat models).
pub fn evaluate_connection_check(check: &ConnectionCheck, config: &AppConfig) -> ConnectionStatus {
    let required_asr = config.effective_asr_model();
    let missing_asr = if config.channel.is_step_plan() {
        !check.has_model(required_asr)
    } else {
        !check.models.is_empty() && !check.has_model(required_asr)
    };
    if missing_asr {
        let message = if config.channel.is_step_plan() {
            format!("Step Plan inactive or missing {required_asr}")
        } else {
            format!("Channel lacks access to {required_asr}")
        };
        return ConnectionStatus::Failed { message };
    }
    let balance = check
        .account
        .as_ref()
        .map(|acc| format_account_balance(acc, &config.channel));
    ConnectionStatus::Connected { balance }
}

pub fn format_account_balance(account: &AccountInfo, channel: &EndpointChannel) -> String {
    let symbol = match channel {
        EndpointChannel::StepPlanChina | EndpointChannel::PayAsYouGoChina => "¥",
        _ => "$",
    };
    let amount = if account.balance > 0.0 {
        account.balance
    } else {
        account.total_cash_balance + account.total_voucher_balance
    };
    format!("{symbol} {amount:.2}")
}

/// Hydrates a [`DashboardState`] from persisted config and SQLite store before frame 1.
pub fn build_initial_dashboard_state(config: &AppConfig, store: &Store) -> DashboardState {
    let custom_presets = store.list_custom_presets().unwrap_or_default();
    let presets = all_presets(&custom_presets);
    let settings = config_to_dashboard_settings(config);
    let mut state = DashboardState::new(settings, presets.iter().map(preset_to_row).collect());

    let now = now_unix_ms() as i64;
    if let Ok(takes) = store.list_takes(TAKES_LIMIT, None) {
        state.takes = takes.iter().map(|t| take_to_row(t, &presets, now)).collect();
    }
    if let Ok(stats) = store.stats() {
        state.usage = usage_to_summary(&stats);
    }
    if let Ok(hotwords) = store.list_hotwords() {
        state.hotwords = hotwords.iter().map(hotword_to_row).collect();
    }
    if let Ok(shortcuts) = store.list_shortcuts() {
        state.shortcuts = shortcuts.iter().map(shortcut_to_row).collect();
    }
    state.api_key_saved = config.effective_api_key().is_some();
    state
}

pub fn phase_to_pill_phase(phase: &DictationPhase, config: &AppConfig, presets: &[PolishPreset]) -> PillPhase {
    match phase {
        DictationPhase::Idle => PillPhase::Idle,
        DictationPhase::Listening { kind, .. } => PillPhase::Listening {
            hands_free: matches!(kind, CaptureKind::Dictation { hands_free: true }),
            voice_edit: matches!(kind, CaptureKind::VoiceEdit { .. }),
            elapsed_secs: 0,
            model_label: friendly_model_name(config.effective_asr_model()),
        },
        DictationPhase::Transcribing { .. } => PillPhase::Transcribing {
            label: format!("Transcribing · {}", friendly_model_name(config.effective_asr_model())),
        },
        DictationPhase::Formatting { kind, .. } => {
            let label = match kind {
                CaptureKind::VoiceEdit { .. } => {
                    format!("Editing · {}", llm_model_to_ui(&config.llm_model).display())
                }
                CaptureKind::Dictation { .. } => {
                    let preset = resolve_preset(&config.active_preset_id, presets);
                    format!("Polishing · {}", preset.name)
                }
            };
            PillPhase::Formatting { label }
        }
        DictationPhase::Done { word_count, pasted, .. } => PillPhase::Done {
            word_count: *word_count,
            pasted: config.auto_paste && *pasted,
        },
        DictationPhase::ResultCard {
            title,
            instruction,
            output,
            has_selection,
            ..
        } => PillPhase::ResultCard {
            title: title.clone(),
            instruction: instruction.clone(),
            output: output.clone(),
            has_selection: *has_selection,
        },
        DictationPhase::Error { message, .. } => PillPhase::Error {
            message: message.clone(),
        },
    }
}

// ── Live Pill Handles & Streaming Control ──────────────────────────────────────────────────

/// Lock-free live handles cloned from [`PillState`] so audio callbacks update the waveform and
/// streaming transcript without rebuilding the view.
#[derive(Clone)]
pub struct PillLiveHandles {
    pub level: Live<f32>,
    pub bars: [Live<f32>; BAR_COUNT],
    pub partial: LiveText,
    pub stash: LiveText,
}

impl PillLiveHandles {
    pub fn from_state(pill: &PillState) -> Self {
        Self {
            level: pill.level.clone(),
            bars: pill.bar_levels.clone(),
            partial: pill.partial_text.clone(),
            stash: pill.stash_text.clone(),
        }
    }
}

struct ActiveStreamControl {
    attempt: u64,
    commit_tx: Option<oneshot::Sender<()>>,
    cancel_tx: Option<oneshot::Sender<()>>,
    ws_connected: Arc<AtomicBool>,
}

impl ActiveStreamControl {
    fn cancel(mut self) {
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(());
        }
    }
}

/// Ordered dictation/pill commands drained sequentially on a single worker so rapid
/// push-to-talk presses, double-taps, and Escape cancels never reorder or race.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LifecycleCommand {
    DictatePttDown,
    DictatePttUp,
    DictateHandsFreeToggle,
    VoiceEditPttDown,
    VoiceEditPttUp,
    ToggleHandsFree,
    ToggleVoiceEdit,
    StopDictation,
    Cancel,
    DismissCard,
}

struct ControllerState {
    config: AppConfig,
    store: Store,
    machine: DictationMachine,
    earcons: EarconPlayer,
    active_audio: Option<AudioCapture>,
    pending_pcm: Option<(u64, Vec<u8>)>,
    active_stream: Option<ActiveStreamControl>,
    input_devices: Vec<InputDevice>,
    pill_visible: bool,
    dark_tray: bool,
    hotkeys: Option<GlobalHotkeyListener>,
    ipc: Option<SingleInstanceServer>,
}

// ── Controller ─────────────────────────────────────────────────────────────────────────────

pub struct Controller {
    rt: Runtime,
    state: Mutex<ControllerState>,
    waveform: Mutex<[f32; BAR_COUNT]>,
    app_handle: AppHandle<DashboardState>,
    pill_handle: OverlayHandle<PillState>,
    pill_live: PillLiveHandles,
    tray: Mutex<Option<Tray>>,
    lifecycle_tx: Mutex<Option<std::sync::mpsc::Sender<LifecycleCommand>>>,
    services_started: AtomicBool,
    quitting: AtomicBool,
}

impl Controller {
    pub fn new(
        config: AppConfig,
        store: Store,
        app_handle: AppHandle<DashboardState>,
        pill_handle: OverlayHandle<PillState>,
        pill_live: PillLiveHandles,
    ) -> Self {
        let rt = RuntimeBuilder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .thread_name("stepmurmur-io")
            .build()
            .expect("failed to build StepMurmur Tokio runtime");

        let earcons = EarconPlayer::new(config.earcons_enabled);
        let pill_visible = config.pill_visible;
        let dark_tray = config.theme != ThemePreference::Light;

        Self {
            rt,
            state: Mutex::new(ControllerState {
                config,
                store,
                machine: DictationMachine::new(),
                earcons,
                active_audio: None,
                pending_pcm: None,
                active_stream: None,
                input_devices: Vec::new(),
                pill_visible,
                dark_tray,
                hotkeys: None,
                ipc: None,
            }),
            waveform: Mutex::new([BAR_REST; BAR_COUNT]),
            app_handle,
            pill_handle,
            pill_live,
            tray: Mutex::new(None),
            lifecycle_tx: Mutex::new(None),
            services_started: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
        }
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::Acquire)
    }

    /// Starts global hotkeys, single-instance IPC, system tray, audio device enumeration, and a
    /// silent connection check. Safe to call more than once (idempotent).
    pub fn start_background_services(self: &Arc<Self>) {
        if self.services_started.swap(true, Ordering::AcqRel) {
            return;
        }

        let (dictate_key, voice_edit_key, pill_visible, dark_tray, has_api_key) = {
            let st = lock(&self.state);
            (
                st.config.hotkeys.dictate_key,
                st.config.hotkeys.voice_edit_key,
                st.pill_visible,
                st.config.theme != ThemePreference::Light,
                st.config.effective_api_key().is_some(),
            )
        };

        // Global evdev hotkey listener
        let ctrl_hk = Arc::clone(self);
        let listener = GlobalHotkeyListener::start(
            dictate_key,
            voice_edit_key,
            Arc::new(move |ev| ctrl_hk.handle_hotkey(ev)),
        );

        // Single-instance Unix socket server
        let ctrl_ipc = Arc::clone(self);
        let ipc = match SingleInstanceServer::bind(
            socket_path(),
            Arc::new(move |cmd| ctrl_ipc.handle_ipc(cmd)),
        ) {
            Ok(server) => Some(server),
            Err(err) => {
                tracing::warn!("single-instance IPC bind skipped: {err}");
                None
            }
        };

        {
            let mut st = lock(&self.state);
            st.hotkeys = Some(listener);
            st.ipc = ipc;
        }

        // System tray icon & menu
        let ctrl_tray = Arc::clone(self);
        let tray_spec = TraySpec::new(TRAY_APP_ID, "StepMurmur", theme::tray_icon(32, dark_tray))
            .tooltip("StepMurmur — Voice Dictation for StepFun AI")
            .menu(build_tray_menu(pill_visible));
        match Tray::new(tray_spec, move |ev| ctrl_tray.handle_tray(ev)) {
            Ok(tray) => {
                *lock(&self.tray) = Some(tray);
            }
            Err(err) => {
                tracing::warn!("system tray unavailable: {err}");
            }
        }

        // Enumerate microphones off the UI thread
        let ctrl_dev = Arc::clone(self);
        self.rt.spawn_blocking(move || {
            let devices = list_input_devices();
            let labels: Vec<String> = devices
                .iter()
                .filter(|d| !d.id.is_empty())
                .map(|d| d.label.clone())
                .collect();
            let configured_label = {
                let mut st = lock(&ctrl_dev.state);
                let configured = st.config.audio_device.clone();
                let resolved = devices
                    .iter()
                    .find(|d| !d.id.is_empty() && (d.id == configured || d.label == configured))
                    .map(|d| d.label.clone());
                st.input_devices = devices;
                resolved
            };
            ctrl_dev.app_handle.update(move |ui, _| {
                ui.audio_devices = labels;
                if let Some(label) = configured_label {
                    ui.settings.input_device = Some(label);
                }
            });
        });

        // Silent background connection check when an API key is already configured
        if has_api_key {
            self.run_connection_check();
        }
    }

    /// Cleanly tears down platform services on app exit.
    pub fn shutdown(&self) {
        self.quitting.store(true, Ordering::Release);
        lock(&self.lifecycle_tx).take();
        let (audio, stream, hotkeys, ipc) = {
            let mut st = lock(&self.state);
            (
                st.active_audio.take(),
                st.active_stream.take(),
                st.hotkeys.take(),
                st.ipc.take(),
            )
        };
        drop(audio);
        if let Some(stream) = stream {
            stream.cancel();
        }
        drop(hotkeys);
        drop(ipc);
        lock(&self.tray).take();
    }

    pub fn quit(&self) {
        self.shutdown();
        self.app_handle.quit();
    }

    // ── Platform Event Handlers ────────────────────────────────────────────────────────────

    fn enqueue_lifecycle(self: &Arc<Self>, command: LifecycleCommand) {
        if self.is_quitting() {
            return;
        }
        let sender = {
            let mut slot = lock(&self.lifecycle_tx);
            if let Some(tx) = slot.as_ref() {
                tx.clone()
            } else {
                let (tx, rx) = std::sync::mpsc::channel::<LifecycleCommand>();
                let weak: Weak<Controller> = Arc::downgrade(self);
                let spawned = std::thread::Builder::new()
                    .name("stepmurmur-lifecycle".to_owned())
                    .spawn(move || {
                        while let Ok(cmd) = rx.recv() {
                            let Some(ctrl) = weak.upgrade() else { break };
                            if ctrl.is_quitting() {
                                break;
                            }
                            ctrl.run_lifecycle_command(cmd);
                        }
                    });
                if let Err(err) = spawned {
                    tracing::warn!("failed to start lifecycle worker thread: {err}");
                    return;
                }
                *slot = Some(tx.clone());
                tx
            }
        };
        let _ = sender.send(command);
    }

    fn run_lifecycle_command(self: &Arc<Self>, command: LifecycleCommand) {
        match command {
            LifecycleCommand::DictatePttDown => self.start_dictation(false),
            LifecycleCommand::DictatePttUp => {
                let is_ptt = matches!(
                    lock(&self.state).machine.phase,
                    DictationPhase::Listening {
                        kind: CaptureKind::Dictation { hands_free: false },
                        ..
                    }
                );
                if is_ptt {
                    self.stop_dictation();
                }
            }
            LifecycleCommand::DictateHandsFreeToggle => {
                let phase = lock(&self.state).machine.phase.clone();
                match phase {
                    DictationPhase::Listening {
                        kind: CaptureKind::Dictation { hands_free: false },
                        ..
                    } => {
                        self.dispatch_machine(DictationEvent::UpgradeHandsFree);
                    }
                    DictationPhase::Listening {
                        kind: CaptureKind::Dictation { hands_free: true },
                        ..
                    } => {
                        self.stop_dictation();
                    }
                    _ => {
                        self.start_dictation(true);
                    }
                }
            }
            LifecycleCommand::VoiceEditPttDown => self.start_voice_edit(),
            LifecycleCommand::VoiceEditPttUp => {
                let is_ve = matches!(
                    lock(&self.state).machine.phase,
                    DictationPhase::Listening {
                        kind: CaptureKind::VoiceEdit { .. },
                        ..
                    }
                );
                if is_ve {
                    self.stop_dictation();
                }
            }
            LifecycleCommand::ToggleHandsFree => {
                let is_listening = matches!(lock(&self.state).machine.phase, DictationPhase::Listening { .. });
                if is_listening {
                    self.stop_dictation();
                } else {
                    self.start_dictation(true);
                }
            }
            LifecycleCommand::ToggleVoiceEdit => {
                let is_listening = matches!(lock(&self.state).machine.phase, DictationPhase::Listening { .. });
                if is_listening {
                    self.stop_dictation();
                } else {
                    self.start_voice_edit();
                }
            }
            LifecycleCommand::StopDictation => self.stop_dictation(),
            LifecycleCommand::Cancel => {
                self.dispatch_machine(DictationEvent::Cancel);
            }
            LifecycleCommand::DismissCard => {
                let is_error = matches!(lock(&self.state).machine.phase, DictationPhase::Error { .. });
                if is_error {
                    self.dispatch_machine(DictationEvent::Cancel);
                } else {
                    self.dispatch_machine(DictationEvent::DismissCard);
                }
            }
        }
    }

    pub fn handle_hotkey(self: &Arc<Self>, event: HotkeyEvent) {
        match event {
            HotkeyEvent::DictatePttDown => self.enqueue_lifecycle(LifecycleCommand::DictatePttDown),
            HotkeyEvent::DictatePttUp => self.enqueue_lifecycle(LifecycleCommand::DictatePttUp),
            HotkeyEvent::DictateHandsFreeToggle => {
                self.enqueue_lifecycle(LifecycleCommand::DictateHandsFreeToggle)
            }
            HotkeyEvent::VoiceEditPttDown => {
                self.enqueue_lifecycle(LifecycleCommand::VoiceEditPttDown)
            }
            HotkeyEvent::VoiceEditPttUp => self.enqueue_lifecycle(LifecycleCommand::VoiceEditPttUp),
            HotkeyEvent::Cancel => self.enqueue_lifecycle(LifecycleCommand::Cancel),
            HotkeyEvent::Status(msg) => {
                tracing::info!(target: "stepmurmur::hotkeys", "{msg}");
            }
        }
    }

    pub fn handle_ipc(self: &Arc<Self>, command: IpcCommand) {
        match command {
            IpcCommand::Activate => self.app_handle.open(),
            IpcCommand::ToggleDictation => self.toggle_hands_free_dictation(),
            IpcCommand::StartVoiceEdit => self.toggle_voice_edit(),
            IpcCommand::ShowPill => self.set_pill_visible(true),
            IpcCommand::HidePill => self.set_pill_visible(false),
        }
    }

    pub fn handle_tray(self: &Arc<Self>, event: TrayEvent) {
        match event {
            TrayEvent::Activate { token } => match token {
                Some(tok) => self.app_handle.activate(tok),
                None => self.app_handle.open(),
            },
            TrayEvent::Menu(id) => match id.as_str() {
                "toggle" => self.toggle_hands_free_dictation(),
                "voice_edit" => self.toggle_voice_edit(),
                "open" => self.app_handle.open(),
                "pill" => {
                    let next = !lock(&self.state).pill_visible;
                    self.set_pill_visible(next);
                }
                "quit" => self.quit(),
                _ => {}
            },
            _ => {}
        }
    }

    // ── UI & Pill Action Handlers ──────────────────────────────────────────────────────────

    pub fn handle_ui_action(self: &Arc<Self>, action: UiAction) {
        match action {
            UiAction::StartDictation => self.toggle_hands_free_dictation(),
            UiAction::CopyTake { id } => {
                let text = lock(&self.state)
                    .store
                    .get_take(&id)
                    .ok()
                    .flatten()
                    .map(|t| t.final_text);
                if let Some(text) = text {
                    self.rt.spawn_blocking(move || {
                        set_clipboard_text(&text);
                    });
                }
            }
            UiAction::PasteTake { id } => {
                let (text, restore) = {
                    let st = lock(&self.state);
                    let text = st.store.get_take(&id).ok().flatten().map(|t| t.final_text);
                    (text, st.config.restore_clipboard)
                };
                if let Some(text) = text {
                    self.hide_dashboard_and_paste(text, restore);
                }
            }
            UiAction::DeleteTake { id } => {
                let usage = {
                    let st = lock(&self.state);
                    if let Err(err) = st.store.delete_take(&id) {
                        tracing::warn!("failed to delete take {id}: {err}");
                    }
                    st.store.stats().ok().map(|u| usage_to_summary(&u))
                };
                if let Some(usage) = usage {
                    self.app_handle.update(move |ui, _| ui.usage = usage);
                }
            }
            UiAction::RunVoiceEdit {
                input,
                instruction,
                model,
            } => {
                self.run_dashboard_voice_edit(input, instruction, model);
            }
            UiAction::CopyText(text) => {
                self.rt.spawn_blocking(move || {
                    set_clipboard_text(&text);
                });
            }
            UiAction::PasteText(text) => {
                let restore = lock(&self.state).config.restore_clipboard;
                self.hide_dashboard_and_paste(text, restore);
            }
            UiAction::AddHotword(word) => {
                let st = lock(&self.state);
                if let Err(err) = st.store.upsert_hotword(&word) {
                    tracing::warn!("failed to save hotword '{word}': {err}");
                }
            }
            UiAction::RemoveHotword(word) => {
                let st = lock(&self.state);
                if let Ok(hotwords) = st.store.list_hotwords() {
                    for hw in hotwords.into_iter().filter(|h| h.word.eq_ignore_ascii_case(&word)) {
                        let _ = st.store.delete_hotword(&hw.id);
                    }
                }
            }
            UiAction::AddShortcut(row) => {
                let st = lock(&self.state);
                if let Err(err) = st
                    .store
                    .upsert_shortcut(Some(&row.id), &row.trigger, &row.replacement, "")
                {
                    tracing::warn!("failed to save shortcut '{}': {err}", row.trigger);
                }
            }
            UiAction::RemoveShortcut { id } => {
                let st = lock(&self.state);
                if let Err(err) = st.store.delete_shortcut(&id) {
                    tracing::warn!("failed to delete shortcut '{id}': {err}");
                }
            }
            UiAction::CreatePreset(row) => {
                let st = lock(&self.state);
                if let Err(err) = st
                    .store
                    .upsert_custom_preset(Some(&row.id), &row.name, "", &row.prompt)
                {
                    tracing::warn!("failed to save preset '{}': {err}", row.name);
                }
            }
            UiAction::DeletePreset { id } => {
                let st = lock(&self.state);
                if let Err(err) = st.store.delete_custom_preset(&id) {
                    tracing::warn!("failed to delete preset '{id}': {err}");
                }
            }
            UiAction::SaveApiKey(key) => {
                let snapshot = {
                    let mut st = lock(&self.state);
                    st.config.api_key = key;
                    st.config.clone()
                };
                self.rt.spawn_blocking(move || {
                    if let Err(err) = snapshot.save() {
                        tracing::warn!("failed to save API key to config: {err}");
                    }
                });
            }
            UiAction::TestConnection => {
                self.run_connection_check();
            }
            UiAction::SettingsChanged(new_settings) => {
                self.apply_settings_change(new_settings);
            }
        }
    }

    pub fn handle_pill_action(self: &Arc<Self>, action: PillAction) {
        match action {
            PillAction::ToggleDictation => self.toggle_hands_free_dictation(),
            PillAction::StopDictation => self.enqueue_lifecycle(LifecycleCommand::StopDictation),
            PillAction::Cancel => self.enqueue_lifecycle(LifecycleCommand::Cancel),
            PillAction::OpenDashboard => {
                self.app_handle.open();
            }
            PillAction::CopyText(text) => {
                self.rt.spawn_blocking(move || {
                    set_clipboard_text(&text);
                });
            }
            PillAction::PasteText(text) => {
                let restore = lock(&self.state).config.restore_clipboard;
                self.enqueue_lifecycle(LifecycleCommand::DismissCard);
                self.rt.spawn_blocking(move || {
                    let ctx = capture_window_context(false);
                    paste_into_focused_window(&text, ctx.is_terminal, restore);
                });
            }
            PillAction::DismissCard => self.enqueue_lifecycle(LifecycleCommand::DismissCard),
        }
    }

    // ── Dictation Lifecycle ────────────────────────────────────────────────────────────────

    fn toggle_hands_free_dictation(self: &Arc<Self>) {
        self.enqueue_lifecycle(LifecycleCommand::ToggleHandsFree);
    }

    fn toggle_voice_edit(self: &Arc<Self>) {
        self.enqueue_lifecycle(LifecycleCommand::ToggleVoiceEdit);
    }

    fn start_dictation(self: &Arc<Self>, hands_free: bool) {
        let context = capture_window_context(false);
        let has_api_key = lock(&self.state).config.effective_api_key().is_some();
        self.dispatch_machine(DictationEvent::StartDictation {
            hands_free,
            context,
            now_ms: now_unix_ms(),
            has_api_key,
        });
    }

    fn start_voice_edit(self: &Arc<Self>) {
        let context = capture_focused_context();
        let has_api_key = lock(&self.state).config.effective_api_key().is_some();
        self.dispatch_machine(DictationEvent::StartVoiceEdit {
            context,
            now_ms: now_unix_ms(),
            has_api_key,
        });
    }

    fn stop_dictation(self: &Arc<Self>) {
        let (attempt, active_audio) = {
            let mut st = lock(&self.state);
            let DictationPhase::Listening { attempt, .. } = st.machine.phase else {
                return;
            };
            (attempt, st.active_audio.take())
        };

        let pcm = active_audio.map(AudioCapture::stop).unwrap_or_default();
        self.reset_waveform();
        let audio_bytes = pcm.len();
        {
            let mut st = lock(&self.state);
            st.pending_pcm = Some((attempt, pcm));
        }

        self.dispatch_machine(DictationEvent::StopCapture {
            now_ms: now_unix_ms(),
            audio_bytes,
        });
    }

    pub fn dispatch_machine(self: &Arc<Self>, event: DictationEvent) {
        let (effects, pill_phase, pill_visible, is_idle, is_hands_free) = {
            let mut st = lock(&self.state);
            let streaming_mode = st.config.effective_streaming();
            let effects = st.machine.step(event, streaming_mode);
            let custom_presets = st.store.list_custom_presets().unwrap_or_default();
            let presets = all_presets(&custom_presets);
            let pill_phase = phase_to_pill_phase(&st.machine.phase, &st.config, &presets);
            let is_idle = matches!(st.machine.phase, DictationPhase::Idle);
            let is_hands_free = matches!(
                st.machine.phase,
                DictationPhase::Listening {
                    kind: CaptureKind::Dictation { hands_free: true },
                    ..
                }
            );
            if let Some(hotkeys) = &st.hotkeys
                && hotkeys.is_hands_free() != is_hands_free
            {
                hotkeys.set_hands_free_active(is_hands_free);
            }
            (effects, pill_phase, st.pill_visible, is_idle, is_hands_free)
        };
        let _ = is_hands_free;

        self.pill_handle.update(move |pill, tx| {
            if pill.phase != pill_phase {
                tx.animated();
                pill.phase = pill_phase;
            }
        });
        if !pill_visible {
            if is_idle {
                self.pill_handle.hide();
            } else {
                self.pill_handle.show();
            }
        }

        for effect in effects {
            self.execute_effect(effect);
        }
    }

    fn execute_effect(self: &Arc<Self>, effect: DictationEffect) {
        match effect {
            DictationEffect::PlayEarcon(name) => {
                lock(&self.state).earcons.play(name);
            }
            DictationEffect::StartAudioCapture { attempt, streaming } => {
                self.handle_start_audio_capture(attempt, streaming);
            }
            DictationEffect::StopAudioAndTranscribe { attempt, streaming } => {
                self.handle_stop_audio_and_transcribe(attempt, streaming);
            }
            DictationEffect::CancelAudioAndNetwork { attempt } => {
                self.handle_cancel_audio_and_network(attempt);
            }
            DictationEffect::RunLlmPolish {
                attempt,
                raw_text,
                context,
            } => {
                self.handle_run_llm_polish(attempt, raw_text, context);
            }
            DictationEffect::RunVoiceEditLlm {
                attempt,
                instruction,
                selected_text,
                context,
            } => {
                self.handle_run_voice_edit_llm(attempt, instruction, selected_text, context);
            }
            DictationEffect::CommitDictationResult {
                raw_text,
                final_text,
                context,
                duration_ms,
                kind,
                tokens,
            } => {
                self.handle_commit_dictation_result(raw_text, final_text, context, duration_ms, kind, tokens);
            }
            DictationEffect::SaveVoiceEditTake {
                instruction,
                output,
                context,
                duration_ms,
                tokens,
            } => {
                self.handle_save_voice_edit_take(instruction, output, context, duration_ms, tokens);
            }
            DictationEffect::ScheduleIdleReset { attempt, after_ms } => {
                let ctrl = Arc::clone(self);
                self.rt.spawn(async move {
                    tokio::time::sleep(Duration::from_millis(after_ms)).await;
                    ctrl.dispatch_machine(DictationEvent::TimeoutClear { attempt });
                });
            }
        }
    }

    fn handle_start_audio_capture(self: &Arc<Self>, attempt: u64, streaming: bool) {
        self.pill_live.partial.set("");
        self.pill_live.stash.set("");
        self.reset_waveform();

        let (device_id, client_res, stream_opts) = {
            let mut st = lock(&self.state);
            if let Some(old) = st.active_stream.take() {
                old.cancel();
            }
            st.pending_pcm = None;
            let device_id = resolve_device_id(&st.config.audio_device, &st.input_devices);
            let hotwords = st.store.hotword_strings().unwrap_or_default();
            let opts = build_transcribe_options(&st.config, hotwords, false);
            let client_res = StepFunClient::from_config(&st.config);
            (device_id, client_res, opts)
        };

        // Optional WebSocket streaming pipeline
        let pcm_tx = if streaming {
            match client_res {
                Ok(client) => {
                    let (pcm_tx, pcm_rx) = mpsc::channel::<Vec<u8>>(512);
                    let (commit_tx, commit_rx) = oneshot::channel::<()>();
                    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
                    let ws_connected = Arc::new(AtomicBool::new(false));
                    {
                        let mut st = lock(&self.state);
                        st.active_stream = Some(ActiveStreamControl {
                            attempt,
                            commit_tx: Some(commit_tx),
                            cancel_tx: Some(cancel_tx),
                            ws_connected: Arc::clone(&ws_connected),
                        });
                    }
                    let ctrl = Arc::clone(self);
                    self.rt.spawn(async move {
                        ctrl.run_ws_stream(attempt, client, stream_opts, pcm_rx, commit_rx, cancel_rx, ws_connected)
                            .await;
                    });
                    Some(pcm_tx)
                }
                Err(err) => {
                    self.dispatch_machine(DictationEvent::Failed {
                        attempt,
                        message: err.to_string(),
                    });
                    return;
                }
            }
        } else {
            None
        };

        // Start microphone capture
        let ctrl_audio = Arc::clone(self);
        let on_chunk = Arc::new(move |chunk: Vec<u8>, level: f32| {
            ctrl_audio.push_waveform_level(level);
            if let Some(tx) = &pcm_tx {
                let _ = tx.try_send(chunk);
            }
        });

        match AudioCapture::start(&device_id, on_chunk) {
            Ok(capture) => {
                let mut st = lock(&self.state);
                let still_active =
                    matches!(st.machine.phase, DictationPhase::Listening { attempt: a, .. } if a == attempt);
                if still_active {
                    st.active_audio = Some(capture);
                } else {
                    drop(capture);
                }
            }
            Err(err) => {
                if let Some(stream) = lock(&self.state).active_stream.take() {
                    stream.cancel();
                }
                self.dispatch_machine(DictationEvent::Failed {
                    attempt,
                    message: format!("Microphone error: {err}"),
                });
                return;
            }
        }

        // 1-second elapsed timer on the pill while still listening on this attempt
        let ctrl_tick = Arc::clone(self);
        self.rt.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            interval.tick().await;
            let mut elapsed: u32 = 0;
            loop {
                interval.tick().await;
                elapsed = elapsed.saturating_add(1);
                let still_listening = matches!(
                    lock(&ctrl_tick.state).machine.phase,
                    DictationPhase::Listening { attempt: a, .. } if a == attempt
                );
                if !still_listening {
                    break;
                }
                ctrl_tick.pill_handle.update(move |pill, _| {
                    if let PillPhase::Listening { elapsed_secs, .. } = &mut pill.phase {
                        *elapsed_secs = elapsed;
                    }
                });
            }
        });
    }

    fn handle_stop_audio_and_transcribe(self: &Arc<Self>, attempt: u64, streaming: bool) {
        let (pending_pcm, leftover_audio, stream_ctl) = {
            let mut st = lock(&self.state);
            let pcm = st
                .pending_pcm
                .take()
                .and_then(|(a, bytes)| (a == attempt).then_some(bytes));
            let audio = st.active_audio.take();
            let stream = st
                .active_stream
                .take()
                .filter(|s| s.attempt == attempt);
            (pcm, audio, stream)
        };

        let pcm = pending_pcm.unwrap_or_else(|| leftover_audio.map(AudioCapture::stop).unwrap_or_default());
        self.reset_waveform();

        if streaming
            && let Some(mut stream) = stream_ctl
        {
            if stream.ws_connected.load(Ordering::Acquire)
                && let Some(commit_tx) = stream.commit_tx.take()
                && commit_tx.send(()).is_ok()
            {
                // Keep the cancel handle in case user hits Cancel while transcribing
                lock(&self.state).active_stream = Some(stream);
                return;
            }
            // WS wasn't connected yet or already dropped: cancel it and fall back cleanly to SSE.
            stream.cancel();
            tracing::info!("WS ASR stream not ready on stop; falling back to SSE transcription");
        } else if let Some(stream) = stream_ctl {
            stream.cancel();
        }

        // SSE transcription (primary in SSE mode, seamless fallback in Stream mode)
        self.spawn_sse_transcription(attempt, pcm, streaming);
    }

    fn handle_cancel_audio_and_network(&self, attempt: u64) {
        let (audio, stream) = {
            let mut st = lock(&self.state);
            if st.pending_pcm.as_ref().is_some_and(|(a, _)| *a == attempt) {
                st.pending_pcm = None;
            }
            (st.active_audio.take(), st.active_stream.take())
        };
        drop(audio);
        if let Some(stream) = stream {
            stream.cancel();
        }
        self.reset_waveform();
        self.pill_live.partial.set("");
        self.pill_live.stash.set("");
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_ws_stream(
        self: Arc<Self>,
        attempt: u64,
        client: StepFunClient,
        opts: TranscribeOptions,
        mut pcm_rx: mpsc::Receiver<Vec<u8>>,
        mut commit_rx: oneshot::Receiver<()>,
        mut cancel_rx: oneshot::Receiver<()>,
        ws_connected: Arc<AtomicBool>,
    ) {
        let connect_result = tokio::select! {
            res = client.connect_asr_stream(&opts) => res,
            _ = &mut cancel_rx => return,
        };

        let (sender, mut evt_rx) = match connect_result {
            Ok(pair) => {
                ws_connected.store(true, Ordering::Release);
                pair
            }
            Err(err) => {
                tracing::warn!("StepFun WS ASR connect failed (will fall back to SSE on commit): {err}");
                return;
            }
        };

        let mut committed = false;
        loop {
            tokio::select! {
                _ = &mut cancel_rx => {
                    let _ = sender.cancel().await;
                    ws_connected.store(false, Ordering::Release);
                    break;
                }
                chunk = pcm_rx.recv(), if !committed => {
                    if let Some(bytes) = chunk
                        && let Err(err) = sender.send_pcm(&bytes).await
                    {
                        tracing::warn!("WS ASR send_pcm failed: {err}");
                        ws_connected.store(false, Ordering::Release);
                        break;
                    }
                }
                commit_res = &mut commit_rx, if !committed => {
                    if commit_res.is_ok() {
                        committed = true;
                        while let Ok(bytes) = pcm_rx.try_recv() {
                            if sender.send_pcm(&bytes).await.is_err() {
                                break;
                            }
                        }
                        if let Err(err) = sender.commit().await {
                            self.dispatch_machine(DictationEvent::Failed {
                                attempt,
                                message: err.to_string(),
                            });
                            break;
                        }
                    } else {
                        let _ = sender.cancel().await;
                        break;
                    }
                }
                ev = evt_rx.recv() => {
                    match ev {
                        Some(StreamAsrEvent::SessionReady { session_id }) => {
                            tracing::debug!("StepFun WS ASR session ready: {session_id}");
                        }
                        Some(StreamAsrEvent::Delta { text, stash }) => {
                            self.pill_live.partial.set(text.as_str());
                            self.pill_live.stash.set(stash.as_str());
                            self.dispatch_machine(DictationEvent::StreamDelta { attempt, text, stash });
                        }
                        Some(StreamAsrEvent::Completed { transcript, usage_tokens }) => {
                            self.pill_live.partial.set(transcript.as_str());
                            self.pill_live.stash.set("");
                            let (hey_step_enabled, needs_llm_polish) = self.transcription_flags();
                            self.dispatch_machine(DictationEvent::TranscriptionReady {
                                attempt,
                                raw_text: transcript,
                                tokens: usage_tokens,
                                hey_step_enabled,
                                needs_llm_polish,
                            });
                            break;
                        }
                        Some(StreamAsrEvent::Error(msg)) => {
                            ws_connected.store(false, Ordering::Release);
                            if committed {
                                self.dispatch_machine(DictationEvent::Failed { attempt, message: msg });
                            } else {
                                tracing::warn!("WS ASR error before commit (SSE fallback ready): {msg}");
                            }
                            break;
                        }
                        None => {
                            ws_connected.store(false, Ordering::Release);
                            if committed {
                                self.dispatch_machine(DictationEvent::Failed {
                                    attempt,
                                    message: "ASR stream closed before transcript completed".to_string(),
                                });
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    fn spawn_sse_transcription(self: &Arc<Self>, attempt: u64, pcm: Vec<u8>, force_sse_model: bool) {
        let (client_res, opts, hey_step_enabled, needs_llm_polish) = {
            let st = lock(&self.state);
            let hotwords = st.store.hotword_strings().unwrap_or_default();
            let opts = build_transcribe_options(&st.config, hotwords, force_sse_model);
            let custom = st.store.list_custom_presets().unwrap_or_default();
            let preset = resolve_preset(&st.config.active_preset_id, &custom);
            (
                StepFunClient::from_config(&st.config),
                opts,
                st.config.hotkeys.hey_step_prefix_enabled,
                preset.requires_llm(),
            )
        };

        let client = match client_res {
            Ok(c) => c,
            Err(err) => {
                self.dispatch_machine(DictationEvent::Failed {
                    attempt,
                    message: err.to_string(),
                });
                return;
            }
        };

        let ctrl = Arc::clone(self);
        self.rt.spawn(async move {
            let mut accumulated = String::new();
            let live_partial = ctrl.pill_live.partial.clone();
            let result = client
                .transcribe_sse(&pcm, &opts, |delta| {
                    accumulated.push_str(delta);
                    live_partial.set(accumulated.as_str());
                })
                .await;

            match result {
                Ok(res) => {
                    ctrl.pill_live.partial.set(res.text.as_str());
                    ctrl.pill_live.stash.set("");
                    ctrl.dispatch_machine(DictationEvent::TranscriptionReady {
                        attempt,
                        raw_text: res.text,
                        tokens: res.usage_tokens,
                        hey_step_enabled,
                        needs_llm_polish,
                    });
                }
                Err(err) => {
                    ctrl.dispatch_machine(DictationEvent::Failed {
                        attempt,
                        message: err.to_string(),
                    });
                }
            }
        });
    }

    fn handle_run_llm_polish(self: &Arc<Self>, attempt: u64, raw_text: String, context: FocusedContext) {
        let (client_res, model, system_prompt, user_prompt) = {
            let st = lock(&self.state);
            let custom = st.store.list_custom_presets().unwrap_or_default();
            let preset = resolve_preset(&st.config.active_preset_id, &custom);
            let (sys, user) = build_polish_messages(&preset, &raw_text, &context.app_name);
            (
                StepFunClient::from_config(&st.config),
                st.config.llm_model.clone(),
                sys,
                user,
            )
        };

        let client = match client_res {
            Ok(c) => c,
            Err(err) => {
                self.dispatch_machine(DictationEvent::Failed {
                    attempt,
                    message: err.to_string(),
                });
                return;
            }
        };

        let ctrl = Arc::clone(self);
        self.rt.spawn(async move {
            match client.chat_complete(&model, &system_prompt, &user_prompt).await {
                Ok(res) => {
                    ctrl.dispatch_machine(DictationEvent::PolishReady {
                        attempt,
                        final_text: res.text,
                        tokens: res.usage_tokens,
                    });
                }
                Err(err) => {
                    ctrl.dispatch_machine(DictationEvent::Failed {
                        attempt,
                        message: err.to_string(),
                    });
                }
            }
        });
    }

    fn handle_run_voice_edit_llm(
        self: &Arc<Self>,
        attempt: u64,
        instruction: String,
        selected_text: String,
        context: FocusedContext,
    ) {
        let (client_res, model, system_prompt, user_prompt) = {
            let st = lock(&self.state);
            let (sys, user) = build_voice_edit_messages(&instruction, &selected_text, &context.app_name);
            (
                StepFunClient::from_config(&st.config),
                st.config.llm_model.clone(),
                sys,
                user,
            )
        };

        let client = match client_res {
            Ok(c) => c,
            Err(err) => {
                self.dispatch_machine(DictationEvent::Failed {
                    attempt,
                    message: err.to_string(),
                });
                return;
            }
        };

        let ctrl = Arc::clone(self);
        self.rt.spawn(async move {
            match client.chat_complete(&model, &system_prompt, &user_prompt).await {
                Ok(res) => {
                    ctrl.dispatch_machine(DictationEvent::PolishReady {
                        attempt,
                        final_text: res.text,
                        tokens: res.usage_tokens,
                    });
                }
                Err(err) => {
                    ctrl.dispatch_machine(DictationEvent::Failed {
                        attempt,
                        message: err.to_string(),
                    });
                }
            }
        });
    }

    fn handle_commit_dictation_result(
        &self,
        raw_text: String,
        final_text: String,
        context: FocusedContext,
        duration_ms: u64,
        kind: &'static str,
        tokens: u64,
    ) {
        let (expanded, auto_paste, restore_clipboard, is_terminal) = {
            let st = lock(&self.state);
            let shortcuts = st.store.list_shortcuts().unwrap_or_default();
            let expanded = apply_shortcuts(&final_text, &shortcuts);
            let new_take = NewTake {
                kind: kind.to_string(),
                app_name: context.app_name.clone(),
                window_title: context.window_title.clone(),
                raw_text,
                final_text: expanded.clone(),
                preset_id: st.config.active_preset_id.clone(),
                model: st.config.effective_asr_model().to_string(),
                duration_ms,
                tokens,
            };
            if let Err(err) = st.store.insert_take(&new_take) {
                tracing::warn!("failed to insert dictation take: {err}");
            }
            (
                expanded,
                st.config.auto_paste,
                st.config.restore_clipboard,
                context.is_terminal,
            )
        };

        self.refresh_dashboard_history();

        self.rt.spawn_blocking(move || {
            if auto_paste {
                paste_into_focused_window(&expanded, is_terminal, restore_clipboard);
            } else {
                set_clipboard_text(&expanded);
            }
        });
    }

    fn handle_save_voice_edit_take(
        &self,
        instruction: String,
        output: String,
        context: FocusedContext,
        duration_ms: u64,
        tokens: u64,
    ) {
        {
            let st = lock(&self.state);
            let new_take = NewTake {
                kind: "voice_edit".to_string(),
                app_name: context.app_name,
                window_title: context.window_title,
                raw_text: instruction,
                final_text: output,
                preset_id: "voice_edit".to_string(),
                model: st.config.llm_model.clone(),
                duration_ms,
                tokens,
            };
            if let Err(err) = st.store.insert_take(&new_take) {
                tracing::warn!("failed to insert voice edit take: {err}");
            }
        }
        self.refresh_dashboard_history();
    }

    // ── Dashboard Async Operations ─────────────────────────────────────────────────────────

    fn run_connection_check(self: &Arc<Self>) {
        let (client_res, config_snapshot) = {
            let st = lock(&self.state);
            (StepFunClient::from_config(&st.config), st.config.clone())
        };

        let client = match client_res {
            Ok(c) => c,
            Err(err) => {
                let message = err.to_string();
                self.app_handle.update(move |ui, tx| {
                    tx.animated();
                    ui.connection = ConnectionStatus::Failed { message };
                });
                return;
            }
        };

        let ctrl = Arc::clone(self);
        self.rt.spawn(async move {
            let status = match client.check_connection().await {
                Ok(check) => evaluate_connection_check(&check, &config_snapshot),
                Err(err) => ConnectionStatus::Failed {
                    message: err.to_string(),
                },
            };
            ctrl.app_handle.update(move |ui, tx| {
                tx.animated();
                ui.connection = status;
            });
        });
    }

    fn run_dashboard_voice_edit(self: &Arc<Self>, input: String, instruction: String, model: LlmModel) {
        let client_res = StepFunClient::from_config(&lock(&self.state).config);
        let client = match client_res {
            Ok(c) => c,
            Err(err) => {
                let message = err.to_string();
                self.app_handle.update(move |ui, tx| {
                    tx.animated();
                    ui.voice_edit = VoiceEditStatus::Failed { message };
                });
                return;
            }
        };

        let (sys, user) = build_voice_edit_messages(&instruction, &input, "StepMurmur");
        let model_name = llm_model_from_ui(model);
        let ctrl = Arc::clone(self);
        self.rt.spawn(async move {
            let started = std::time::Instant::now();
            match client.chat_complete(&model_name, &sys, &user).await {
                Ok(res) => {
                    let output = res.text.trim().to_string();
                    let duration_ms = started.elapsed().as_millis() as u64;
                    {
                        let st = lock(&ctrl.state);
                        let new_take = NewTake {
                            kind: "voice_edit".to_string(),
                            app_name: "StepMurmur".to_string(),
                            window_title: "Voice Edit Studio".to_string(),
                            raw_text: instruction,
                            final_text: output.clone(),
                            preset_id: "voice_edit".to_string(),
                            model: model_name,
                            duration_ms,
                            tokens: res.usage_tokens,
                        };
                        if let Err(err) = st.store.insert_take(&new_take) {
                            tracing::warn!("failed to save studio voice edit take: {err}");
                        }
                    }
                    ctrl.app_handle.update(move |ui, tx| {
                        tx.animated();
                        ui.voice_edit = VoiceEditStatus::Done { output };
                    });
                    ctrl.refresh_dashboard_history();
                }
                Err(err) => {
                    let message = err.to_string();
                    ctrl.app_handle.update(move |ui, tx| {
                        tx.animated();
                        ui.voice_edit = VoiceEditStatus::Failed { message };
                    });
                }
            }
        });
    }

    fn apply_settings_change(self: &Arc<Self>, new_settings: DashboardSettings) {
        let (scheme, hint, tray_theme_change, config_snapshot) = {
            let mut st = lock(&self.state);
            apply_dashboard_settings(&mut st.config, &new_settings);
            // Store the underlying device ID when the user selected a device label.
            if let Some(selected_label) = &new_settings.input_device
                && let Some(dev) = st
                    .input_devices
                    .iter()
                    .find(|d| d.label == *selected_label || d.id == *selected_label)
            {
                st.config.audio_device = dev.id.clone();
            }
            let earcons_enabled = st.config.earcons_enabled;
            st.earcons.set_enabled(earcons_enabled);
            if let Some(hotkeys) = &st.hotkeys {
                hotkeys.set_keys(st.config.hotkeys.dictate_key, st.config.hotkeys.voice_edit_key);
            }
            let dark_tray = st.config.theme != ThemePreference::Light;
            let tray_theme_change = if dark_tray != st.dark_tray {
                st.dark_tray = dark_tray;
                Some(dark_tray)
            } else {
                None
            };
            (
                theme_to_color_scheme(st.config.theme),
                new_settings.dictate_hotkey.keycap().to_string(),
                tray_theme_change,
                st.config.clone(),
            )
        };

        let reduce_motion = new_settings.reduce_motion;
        self.app_handle.set_color_scheme(scheme);
        self.pill_handle.update(move |pill, _| {
            pill.hotkey_hint = hint;
            pill.reduce_motion = reduce_motion;
        });

        let ctrl = Arc::clone(self);
        self.rt.spawn_blocking(move || {
            if let Err(err) = config_snapshot.save() {
                tracing::warn!("failed to persist config: {err}");
            }
            if let Some(dark_tray) = tray_theme_change
                && let Some(tray) = lock(&ctrl.tray).as_ref()
            {
                let _ = tray.set_icon(theme::tray_icon(32, dark_tray));
            }
        });
    }

    fn set_pill_visible(self: &Arc<Self>, visible: bool) {
        let config_snapshot = {
            let mut st = lock(&self.state);
            st.pill_visible = visible;
            st.config.pill_visible = visible;
            st.config.clone()
        };
        if visible {
            self.pill_handle.show();
        } else {
            self.pill_handle.hide();
        }
        let ctrl = Arc::clone(self);
        self.rt.spawn_blocking(move || {
            if let Err(err) = config_snapshot.save() {
                tracing::warn!("failed to save pill visibility: {err}");
            }
            if let Some(tray) = lock(&ctrl.tray).as_ref() {
                tray.set_menu(build_tray_menu(visible));
            }
        });
    }

    fn hide_dashboard_and_paste(&self, text: String, restore_clipboard: bool) {
        self.app_handle.hide();
        self.rt.spawn_blocking(move || {
            std::thread::sleep(PASTE_FOCUS_SETTLE);
            let ctx = capture_window_context(false);
            paste_into_focused_window(&text, ctx.is_terminal, restore_clipboard);
        });
    }

    // ── Helpers ────────────────────────────────────────────────────────────────────────────

    fn transcription_flags(&self) -> (bool, bool) {
        let st = lock(&self.state);
        let custom = st.store.list_custom_presets().unwrap_or_default();
        let preset = resolve_preset(&st.config.active_preset_id, &custom);
        (st.config.hotkeys.hey_step_prefix_enabled, preset.requires_llm())
    }

    fn refresh_dashboard_history(&self) {
        let (takes, usage) = {
            let st = lock(&self.state);
            let custom = st.store.list_custom_presets().unwrap_or_default();
            let presets = all_presets(&custom);
            let now = now_unix_ms() as i64;
            let takes = st
                .store
                .list_takes(TAKES_LIMIT, None)
                .unwrap_or_default()
                .iter()
                .map(|t| take_to_row(t, &presets, now))
                .collect();
            let usage = st.store.stats().map(|u| usage_to_summary(&u)).unwrap_or_default();
            (takes, usage)
        };
        self.app_handle.update(move |ui, _| {
            ui.takes = takes;
            ui.usage = usage;
        });
    }

    fn push_waveform_level(&self, level: f32) {
        let clamped = level.clamp(0.0, 1.0);
        let scaled_bar = BAR_REST + clamped * (1.0 - BAR_REST);
        let snapshot = {
            let mut bars = lock(&self.waveform);
            bars.copy_within(1.., 0);
            bars[BAR_COUNT - 1] = scaled_bar;
            *bars
        };
        self.pill_live.level.set(clamped);
        for (live, value) in self.pill_live.bars.iter().zip(snapshot) {
            live.set(value);
        }
    }

    fn reset_waveform(&self) {
        *lock(&self.waveform) = [BAR_REST; BAR_COUNT];
        self.pill_live.level.set(0.0);
        for live in &self.pill_live.bars {
            live.set(BAR_REST);
        }
    }
}

fn build_tray_menu(pill_visible: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("toggle", "Start / Stop Dictation"),
        TrayItem::action("voice_edit", "Voice Edit (Hey Step)"),
        TrayItem::action("open", "Open StepMurmur"),
        TrayItem::Separator,
        TrayItem::check("pill", "Show Floating Pill", pill_visible),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit StepMurmur"),
    ]
}

fn resolve_device_id(configured: &str, devices: &[InputDevice]) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    devices
        .iter()
        .find(|d| d.id == trimmed || d.label == trimmed)
        .map(|d| d.id.clone())
        .unwrap_or_else(|| trimmed.to_string())
}

fn build_transcribe_options(
    config: &AppConfig,
    hotwords: Vec<String>,
    force_sse_model: bool,
) -> TranscribeOptions {
    let model = if force_sse_model {
        config.effective_sse_model().as_str().to_string()
    } else {
        config.effective_asr_model().to_string()
    };
    let full_rerun_on_commit = config.asr_mode.full_rerun_on_commit() || hotwords.len() > HOTWORDS_REALTIME;
    TranscribeOptions {
        model,
        language: config.language.clone(),
        hotwords,
        prompt: String::new(),
        enable_itn: config.enable_itn,
        full_rerun_on_commit,
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use stepmurmur_core::config::HotkeyConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn config_dashboard_settings_round_trip_all_variants() {
        let channels = [
            EndpointChannel::StepPlanGlobal,
            EndpointChannel::PayAsYouGoGlobal,
            EndpointChannel::StepPlanChina,
            EndpointChannel::PayAsYouGoChina,
            EndpointChannel::Custom {
                http_base_url: "https://proxy.example.com/v1".into(),
                ws_url: "wss://proxy.example.com/ws".into(),
            },
        ];
        let asr_modes = [
            CoreAsrMode::Sse { model: AsrSseModel::StepAudio25 },
            CoreAsrMode::Sse { model: AsrSseModel::StepAudio3Max },
            CoreAsrMode::Stream {
                model: DEFAULT_STREAM_ASR_MODEL.into(),
                full_rerun_on_commit: true,
            },
            CoreAsrMode::Stream {
                model: DEFAULT_STREAM_ASR_MODEL.into(),
                full_rerun_on_commit: false,
            },
        ];
        let languages = ["", "en", "zh", "ja", "ko", "fr", "es"];
        let llm_models = ["step-3.5-flash", "step-3.7-flash", "step-5"];
        let hotkey_codes = [100u16, 97, 126, 58, 183, 119];
        let themes = [ThemePreference::System, ThemePreference::Light, ThemePreference::Dark];
        let presets = ["raw", "clean", "casual", "professional", "code", "custom-1"];

        for channel in &channels {
            let original = AppConfig {
                channel: channel.clone(),
                ..AppConfig::default()
            };
            let ui = config_to_dashboard_settings(&original);
            let mut restored = original.clone();
            apply_dashboard_settings(&mut restored, &ui);
            assert_eq!(restored, original);
            original.validate().unwrap();
        }

        for mode in &asr_modes {
            let original = AppConfig {
                asr_mode: mode.clone(),
                ..AppConfig::default()
            };
            let ui = config_to_dashboard_settings(&original);
            let mut restored = original.clone();
            apply_dashboard_settings(&mut restored, &ui);
            assert_eq!(restored, original);
        }

        for lang in languages {
            let original = AppConfig {
                language: lang.into(),
                ..AppConfig::default()
            };
            let ui = config_to_dashboard_settings(&original);
            let mut restored = AppConfig::default();
            apply_dashboard_settings(&mut restored, &ui);
            assert_eq!(restored.language, lang);
        }

        for model in llm_models {
            let original = AppConfig {
                llm_model: model.into(),
                ..AppConfig::default()
            };
            let ui = config_to_dashboard_settings(&original);
            let mut restored = AppConfig::default();
            apply_dashboard_settings(&mut restored, &ui);
            assert_eq!(restored.llm_model, model);
        }

        for (idx, &code) in hotkey_codes.iter().enumerate() {
            let ve_code = hotkey_codes[(idx + 1) % hotkey_codes.len()];
            let original = AppConfig {
                hotkeys: HotkeyConfig {
                    dictate_key: code,
                    voice_edit_key: ve_code,
                    hey_step_prefix_enabled: idx % 2 == 0,
                },
                ..AppConfig::default()
            };
            let ui = config_to_dashboard_settings(&original);
            let mut restored = AppConfig::default();
            apply_dashboard_settings(&mut restored, &ui);
            assert_eq!(restored.hotkeys, original.hotkeys);
        }

        for theme in themes {
            let original = AppConfig { theme, ..AppConfig::default() };
            let ui = config_to_dashboard_settings(&original);
            let mut restored = AppConfig::default();
            apply_dashboard_settings(&mut restored, &ui);
            assert_eq!(restored.theme, theme);
            let expected_scheme = match theme {
                ThemePreference::System => ColorScheme::System,
                ThemePreference::Light => ColorScheme::Light,
                ThemePreference::Dark => ColorScheme::Dark,
            };
            assert_eq!(theme_to_color_scheme(theme), expected_scheme);
        }

        for preset in presets {
            let original = AppConfig {
                active_preset_id: preset.into(),
                enable_itn: false,
                auto_paste: false,
                restore_clipboard: false,
                earcons_enabled: false,
                reduce_motion: true,
                audio_device: "alsa_input.usb-mic".into(),
                ..AppConfig::default()
            };
            let ui = config_to_dashboard_settings(&original);
            let mut restored = AppConfig::default();
            apply_dashboard_settings(&mut restored, &ui);
            assert_eq!(restored.active_preset_id, preset);
            assert!(!restored.enable_itn);
            assert!(!restored.auto_paste);
            assert!(!restored.restore_clipboard);
            assert!(!restored.earcons_enabled);
            assert!(restored.reduce_motion);
            assert_eq!(restored.audio_device, "alsa_input.usb-mic");
        }
    }

    #[test]
    fn step_plan_transcribe_options_never_request_payg_only_models() {
        let legacy_step_plan = AppConfig {
            channel: EndpointChannel::StepPlanGlobal,
            asr_mode: CoreAsrMode::Sse {
                model: AsrSseModel::StepAudio3Max,
            },
            ..AppConfig::default()
        };
        let opts = build_transcribe_options(&legacy_step_plan, vec![], false);
        assert_eq!(opts.model, "stepaudio-2.5-asr");

        let fallback_opts = build_transcribe_options(&legacy_step_plan, vec![], true);
        assert_eq!(fallback_opts.model, "stepaudio-2.5-asr");

        let payg_max = AppConfig {
            channel: EndpointChannel::PayAsYouGoGlobal,
            asr_mode: CoreAsrMode::Sse {
                model: AsrSseModel::StepAudio3Max,
            },
            ..AppConfig::default()
        };
        assert_eq!(
            build_transcribe_options(&payg_max, vec![], false).model,
            "stepaudio-3-asr-max"
        );
        assert_eq!(
            build_transcribe_options(&payg_max, vec![], true).model,
            "stepaudio-3-asr-max"
        );
    }

    #[test]
    fn connection_check_flags_expired_step_plan_missing_asr_model() {
        let cfg = AppConfig {
            channel: EndpointChannel::StepPlanGlobal,
            ..AppConfig::default()
        };
        let expired = ConnectionCheck {
            latency_ms: 120,
            model_count: 2,
            models: vec!["step-3.5-flash-2603".into(), "step-3.5-flash".into()],
            account: Some(AccountInfo {
                account_type: "prepaid".into(),
                balance: 0.0,
                total_cash_balance: 0.0,
                total_voucher_balance: 0.0,
            }),
        };
        assert_eq!(
            evaluate_connection_check(&expired, &cfg),
            ConnectionStatus::Failed {
                message: "Step Plan inactive or missing stepaudio-2.5-asr".into(),
            }
        );

        let active = ConnectionCheck {
            latency_ms: 110,
            model_count: 3,
            models: vec![
                "step-3.5-flash".into(),
                "stepaudio-2.5-asr".into(),
                "step-5".into(),
            ],
            account: expired.account.clone(),
        };
        assert_eq!(
            evaluate_connection_check(&active, &cfg),
            ConnectionStatus::Connected {
                balance: Some("$ 0.00".into()),
            }
        );
    }

    #[test]
    fn timestamp_and_store_conversions_format_cleanly() {
        // 2026-04-10 14:32:00 UTC
        let now_ms: i64 = 1_775_831_520_000;
        assert_eq!(format_timestamp(now_ms, now_ms), "14:32");
        assert_eq!(format_timestamp(now_ms - 86_400_000, now_ms), "Yesterday 14:32");
        assert_eq!(format_timestamp(now_ms - 3 * 86_400_000, now_ms), "2026-04-07 14:32");

        let store = Store::open_in_memory().unwrap();
        let hw = store.upsert_hotword("StepFun").unwrap();
        assert_eq!(hotword_to_row(&hw), HotwordRow { word: "StepFun".into() });

        let sc = store
            .upsert_shortcut(Some("sc-1"), "my email", "dev@stepmurmur.ai", "")
            .unwrap();
        assert_eq!(
            shortcut_to_row(&sc),
            ShortcutRow {
                id: "sc-1".into(),
                trigger: "my email".into(),
                replacement: "dev@stepmurmur.ai".into(),
            }
        );

        let presets = all_presets(&[]);
        assert_eq!(preset_to_row(&presets[0]).id, "raw");
        assert!(!preset_to_row(&presets[0]).prompt.is_empty());
    }

    /// Spawns a local mock StepFun HTTP server handling `/audio/asr/sse` and `/chat/completions`.
    async fn spawn_mock_stepfun_server(
        sse_text: &'static str,
        chat_text: &'static str,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}/v1");

        let handle = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let mut req_buf = vec![0u8; 16_384];
                let n = socket.read(&mut req_buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let first_line = req.lines().next().unwrap_or_default();

                if first_line.contains("/audio/asr/sse") {
                    let body = format!(
                        "data: {{\"type\":\"transcript.text.delta\",\"delta\":\"um \",\"meta\":{{\"session_id\":\"sess-1\"}}}}\n\n\
                         data: {{\"type\":\"transcript.text.done\",\"text\":\"{sse_text}\",\"usage\":{{\"total_tokens\":24}}}}\n\n"
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                } else if first_line.contains("/chat/completions") {
                    let body = format!(
                        "{{\"choices\":[{{\"message\":{{\"content\":\"{chat_text}\"}}}}],\"usage\":{{\"total_tokens\":18}}}}"
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                }
                let _ = socket.shutdown().await;
            }
        });

        (base_url, handle)
    }

    #[tokio::test]
    async fn e2e_machine_store_shortcuts_and_mock_stepfun_sse_chat_pipeline() {
        let (base_url, server_task) = spawn_mock_stepfun_server(
            "um send this to my email right now",
            "Send this to my email right now.",
        )
        .await;

        let config = AppConfig {
            api_key: "sk-test-e2e".into(),
            channel: EndpointChannel::Custom {
                http_base_url: base_url.clone(),
                ws_url: "ws://127.0.0.1:1/unused".into(),
            },
            active_preset_id: "clean".into(),
            ..AppConfig::default()
        };
        let store = Store::open_in_memory().unwrap();
        store.upsert_hotword("StepMurmur").unwrap();
        store
            .upsert_shortcut(None, "my email", "parth@stepmurmur.ai", "Personal email")
            .unwrap();

        let client = StepFunClient::from_config(&config).unwrap();
        let mut machine = DictationMachine::new();
        let ctx = FocusedContext {
            app_name: "Slack".into(),
            window_title: "Slack — #eng".into(),
            selected_text: String::new(),
            is_terminal: false,
        };

        // 1. Start dictation
        let fx = machine.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx.clone(),
                now_ms: 1_000,
                has_api_key: true,
            },
            false,
        );
        assert!(fx.contains(&DictationEffect::StartAudioCapture {
            attempt: 1,
            streaming: false,
        }));

        // 2. Stop capture with 0.5s of PCM audio
        let pcm = vec![0u8; 16_000];
        let fx = machine.step(
            DictationEvent::StopCapture {
                now_ms: 1_500,
                audio_bytes: pcm.len(),
            },
            false,
        );
        assert!(fx.contains(&DictationEffect::StopAudioAndTranscribe {
            attempt: 1,
            streaming: false,
        }));

        // 3. Call mock StepFun SSE endpoint
        let opts = build_transcribe_options(&config, store.hotword_strings().unwrap(), false);
        let mut deltas = Vec::new();
        let tr = client
            .transcribe_sse(&pcm, &opts, |d| deltas.push(d.to_string()))
            .await
            .unwrap();
        assert_eq!(deltas, vec!["um "]);
        assert_eq!(tr.usage_tokens, 24);

        let custom_presets = store.list_custom_presets().unwrap();
        let preset = resolve_preset(&config.active_preset_id, &custom_presets);
        let fx = machine.step(
            DictationEvent::TranscriptionReady {
                attempt: 1,
                raw_text: tr.text,
                tokens: tr.usage_tokens,
                hey_step_enabled: config.hotkeys.hey_step_prefix_enabled,
                needs_llm_polish: preset.requires_llm(),
            },
            false,
        );

        // 4. Machine requests LLM polish -> call mock StepFun Chat endpoint
        let (raw_for_polish, polish_ctx) = match fx.as_slice() {
            [DictationEffect::RunLlmPolish { attempt: 1, raw_text, context }] => {
                (raw_text.clone(), context.clone())
            }
            other => panic!("expected RunLlmPolish effect, got {other:?}"),
        };
        let (sys, user) = build_polish_messages(&preset, &raw_for_polish, &polish_ctx.app_name);
        let chat = client.chat_complete(&config.llm_model, &sys, &user).await.unwrap();
        assert_eq!(chat.usage_tokens, 18);

        // 5. Machine commits dictation result -> apply shortcuts & persist to Store
        let fx = machine.step(
            DictationEvent::PolishReady {
                attempt: 1,
                final_text: chat.text,
                tokens: chat.usage_tokens,
            },
            false,
        );
        let commit = fx
            .into_iter()
            .find_map(|e| match e {
                DictationEffect::CommitDictationResult {
                    raw_text,
                    final_text,
                    context,
                    duration_ms,
                    kind,
                    tokens,
                } => Some((raw_text, final_text, context, duration_ms, kind, tokens)),
                _ => None,
            })
            .expect("expected CommitDictationResult");

        let shortcuts = store.list_shortcuts().unwrap();
        let expanded = apply_shortcuts(&commit.1, &shortcuts);
        assert_eq!(expanded, "Send this to parth@stepmurmur.ai right now.");
        assert_eq!(commit.5, 42); // 24 ASR + 18 LLM tokens

        let saved = store
            .insert_take(&NewTake {
                kind: commit.4.to_string(),
                app_name: commit.2.app_name,
                window_title: commit.2.window_title,
                raw_text: commit.0,
                final_text: expanded,
                preset_id: config.active_preset_id.clone(),
                model: config.asr_mode.model_name().to_string(),
                duration_ms: commit.3,
                tokens: commit.5,
            })
            .unwrap();

        let presets = all_presets(&custom_presets);
        let row = take_to_row(&saved, &presets, saved.created_at);
        assert_eq!(row.app, "Slack");
        assert_eq!(row.model, "StepAudio 2.5 ASR");
        assert_eq!(row.preset, "Clean");
        assert_eq!(row.text, "Send this to parth@stepmurmur.ai right now.");
        assert_eq!(row.raw_text.as_deref(), Some("um send this to my email right now"));
        assert_eq!(row.latency_ms, 500);

        let summary = usage_to_summary(&store.stats().unwrap());
        assert_eq!(summary.takes, 1);
        assert_eq!(summary.words, row.word_count);
        assert_eq!(summary.avg_latency_ms, 500);

        // Verify phase -> PillPhase conversion for Done
        assert_eq!(
            phase_to_pill_phase(&machine.phase, &config, &presets),
            PillPhase::Done {
                word_count: 7,
                pasted: true,
            }
        );

        server_task.await.unwrap();
    }
}
