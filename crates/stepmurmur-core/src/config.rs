use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const STEP_PLAN_GLOBAL_HTTP: &str = "https://api.stepfun.ai/step_plan/v1";
pub const PAYG_GLOBAL_HTTP: &str = "https://api.stepfun.ai/v1";
pub const GLOBAL_WS: &str = "wss://api.stepfun.ai/v1/realtime/asr/stream";

pub const STEP_PLAN_CHINA_HTTP: &str = "https://api.stepfun.com/step_plan/v1";
pub const PAYG_CHINA_HTTP: &str = "https://api.stepfun.com/v1";
pub const CHINA_WS: &str = "wss://api.stepfun.com/v1/realtime/asr/stream";

pub const DEFAULT_STREAM_ASR_MODEL: &str = "stepaudio-2.5-asr-stream";
pub const DEFAULT_LLM_MODEL: &str = "step-3.5-flash";
pub const DEFAULT_PRESET_ID: &str = "raw";
pub const DEFAULT_DICTATE_KEY: u16 = 100; // Linux evdev KEY_RIGHTALT
pub const DEFAULT_VOICE_EDIT_KEY: u16 = 97; // Linux evdev KEY_RIGHTCTRL

pub const SUPPORTED_LANGUAGES: &[&str] = &["", "en", "zh", "ja", "ko", "fr", "es"];

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("unable to determine XDG project directory")]
    NoConfigDir,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EndpointChannel {
    #[default]
    StepPlanGlobal,
    PayAsYouGoGlobal,
    StepPlanChina,
    PayAsYouGoChina,
    Custom {
        http_base_url: String,
        ws_url: String,
    },
}

impl EndpointChannel {
    pub fn http_base_url(&self) -> &str {
        match self {
            Self::StepPlanGlobal => STEP_PLAN_GLOBAL_HTTP,
            Self::PayAsYouGoGlobal => PAYG_GLOBAL_HTTP,
            Self::StepPlanChina => STEP_PLAN_CHINA_HTTP,
            Self::PayAsYouGoChina => PAYG_CHINA_HTTP,
            Self::Custom { http_base_url, .. } => http_base_url.trim().trim_end_matches('/'),
        }
    }

    pub fn ws_url(&self) -> &str {
        match self {
            Self::StepPlanGlobal | Self::PayAsYouGoGlobal => GLOBAL_WS,
            Self::StepPlanChina | Self::PayAsYouGoChina => CHINA_WS,
            Self::Custom { ws_url, .. } => ws_url.trim(),
        }
    }

    pub fn is_step_plan(&self) -> bool {
        matches!(self, Self::StepPlanGlobal | Self::StepPlanChina)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::StepPlanGlobal => "Step Plan (Global)",
            Self::PayAsYouGoGlobal => "Pay-as-you-go (Global)",
            Self::StepPlanChina => "Step Plan (China)",
            Self::PayAsYouGoChina => "Pay-as-you-go (China)",
            Self::Custom { .. } => "Custom",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsrSseModel {
    #[default]
    StepAudio25,
    StepAudio3Max,
}

impl AsrSseModel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StepAudio3Max => "stepaudio-3-asr-max",
            Self::StepAudio25 => "stepaudio-2.5-asr",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum AsrMode {
    Sse {
        #[serde(default)]
        model: AsrSseModel,
    },
    Stream {
        #[serde(default = "default_stream_model")]
        model: String,
        #[serde(default = "default_true")]
        full_rerun_on_commit: bool,
    },
}

impl Default for AsrMode {
    fn default() -> Self {
        Self::Sse {
            model: AsrSseModel::StepAudio25,
        }
    }
}

impl AsrMode {
    pub fn default_stream() -> Self {
        Self::Stream {
            model: default_stream_model(),
            full_rerun_on_commit: true,
        }
    }

    pub fn is_streaming(&self) -> bool {
        matches!(self, Self::Stream { .. })
    }

    pub fn model_name(&self) -> &str {
        match self {
            Self::Sse { model } => model.as_str(),
            Self::Stream { model, .. } => {
                let trimmed = model.trim();
                if trimmed.is_empty() {
                    DEFAULT_STREAM_ASR_MODEL
                } else {
                    trimmed
                }
            }
        }
    }

    pub fn full_rerun_on_commit(&self) -> bool {
        match self {
            Self::Sse { .. } => false,
            Self::Stream {
                full_rerun_on_commit,
                ..
            } => *full_rerun_on_commit,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub dictate_key: u16,
    pub voice_edit_key: u16,
    pub hey_step_prefix_enabled: bool,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            dictate_key: DEFAULT_DICTATE_KEY,
            voice_edit_key: DEFAULT_VOICE_EDIT_KEY,
            hey_step_prefix_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub api_key: String,
    pub channel: EndpointChannel,
    pub asr_mode: AsrMode,
    pub language: String,
    pub enable_itn: bool,
    pub active_preset_id: String,
    pub llm_model: String,
    pub theme: ThemePreference,
    pub hotkeys: HotkeyConfig,
    pub auto_paste: bool,
    pub restore_clipboard: bool,
    pub earcons_enabled: bool,
    pub audio_device: String,
    pub reduce_motion: bool,
    pub pill_visible: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            channel: EndpointChannel::StepPlanGlobal,
            asr_mode: AsrMode::default(),
            language: String::new(),
            enable_itn: true,
            active_preset_id: DEFAULT_PRESET_ID.to_string(),
            llm_model: DEFAULT_LLM_MODEL.to_string(),
            theme: ThemePreference::System,
            hotkeys: HotkeyConfig::default(),
            auto_paste: true,
            restore_clipboard: true,
            earcons_enabled: true,
            audio_device: String::new(),
            reduce_motion: false,
            pill_visible: true,
        }
    }
}

impl AppConfig {
    pub fn effective_api_key(&self) -> Option<String> {
        self.effective_api_key_with(|name| std::env::var(name).ok())
    }

    pub(crate) fn effective_api_key_with<F>(&self, env_lookup: F) -> Option<String>
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(key) = non_empty_trimmed(&self.api_key) {
            return Some(key);
        }
        if let Some(key) = env_lookup("STEPFUN_API_KEY").and_then(|v| non_empty_trimmed(&v)) {
            return Some(key);
        }
        env_lookup("STEP_API_KEY").and_then(|v| non_empty_trimmed(&v))
    }

    pub fn normalized_language(&self) -> Option<String> {
        non_empty_trimmed(&self.language).map(|s| s.to_ascii_lowercase())
    }

    /// Resolves the SSE ASR model supported by the active channel.
    ///
    /// Step Plan endpoints (`/step_plan/v1`) serve `stepaudio-2.5-asr` and return HTTP 404
    /// for `stepaudio-3-asr-max`, so Step Plan channels always use `StepAudio25`.
    pub fn effective_sse_model(&self) -> AsrSseModel {
        if self.channel.is_step_plan() {
            return AsrSseModel::StepAudio25;
        }
        match self.asr_mode {
            AsrMode::Sse { model } => model,
            AsrMode::Stream { .. } => AsrSseModel::StepAudio25,
        }
    }

    /// Whether live WebSocket streaming can be used on the active channel.
    pub fn effective_streaming(&self) -> bool {
        self.asr_mode.is_streaming() && !self.channel.is_step_plan()
    }

    /// Resolves the concrete ASR model ID that will be sent to StepFun for the active channel.
    pub fn effective_asr_model(&self) -> &str {
        if self.effective_streaming() {
            self.asr_mode.model_name()
        } else {
            self.effective_sse_model().as_str()
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let lang = self.language.trim().to_ascii_lowercase();
        if !SUPPORTED_LANGUAGES.contains(&lang.as_str()) {
            return Err(ConfigError::Invalid(format!(
                "unsupported language '{lang}'; expected one of: en, zh, ja, ko, fr, es, or empty"
            )));
        }
        if let EndpointChannel::Custom {
            http_base_url,
            ws_url,
        } = &self.channel
        {
            let http = http_base_url.trim();
            if !(http.starts_with("http://") || http.starts_with("https://")) {
                return Err(ConfigError::Invalid(
                    "custom http_base_url must start with http:// or https://".to_string(),
                ));
            }
            let ws = ws_url.trim();
            if !(ws.starts_with("ws://") || ws.starts_with("wss://")) {
                return Err(ConfigError::Invalid(
                    "custom ws_url must start with ws:// or wss://".to_string(),
                ));
            }
        }
        Ok(())
    }

    pub fn load() -> Result<Self, ConfigError> {
        let path = config_path()?;
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let cfg: Self = serde_json::from_str(&raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<(), ConfigError> {
        let path = config_path()?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate()?;
        let parent = path
            .parent()
            .ok_or_else(|| ConfigError::Invalid("config path has no parent directory".into()))?;
        fs::create_dir_all(parent)?;

        let json = serde_json::to_string_pretty(self)?;
        let tmp_name = format!(
            ".{}.tmp.{}",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config.json"),
            Uuid::new_v4().simple()
        );
        let tmp_path = parent.join(tmp_name);

        let write_result = write_private_file(&tmp_path, json.as_bytes());
        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(err.into());
        }

        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err.into());
        }

        Ok(())
    }
}

pub fn project_dirs() -> Result<ProjectDirs, ConfigError> {
    ProjectDirs::from("ai", "stepmurmur", "stepmurmur").ok_or(ConfigError::NoConfigDir)
}

pub fn config_path() -> Result<PathBuf, ConfigError> {
    Ok(project_dirs()?.config_dir().join("config.json"))
}

pub fn data_dir() -> Result<PathBuf, ConfigError> {
    Ok(project_dirs()?.data_dir().to_path_buf())
}

pub fn db_path() -> Result<PathBuf, ConfigError> {
    Ok(data_dir()?.join("stepmurmur.db"))
}

fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.write_all(b"\n")?;
    file.sync_all()?;

    // Re-apply 0o600 explicitly so a restrictive or permissive umask cannot leave wrong bits.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn non_empty_trimmed(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn default_stream_model() -> String {
    DEFAULT_STREAM_ASR_MODEL.to_string()
}

fn default_true() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tempfile::tempdir;

    #[test]
    fn defaults_match_spec() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.channel, EndpointChannel::StepPlanGlobal);
        assert_eq!(cfg.channel.http_base_url(), STEP_PLAN_GLOBAL_HTTP);
        assert_eq!(cfg.channel.ws_url(), GLOBAL_WS);
        assert_eq!(
            cfg.asr_mode,
            AsrMode::Sse {
                model: AsrSseModel::StepAudio25
            }
        );
        assert_eq!(cfg.asr_mode.model_name(), "stepaudio-2.5-asr");
        assert_eq!(cfg.effective_asr_model(), "stepaudio-2.5-asr");
        assert!(!cfg.asr_mode.is_streaming());
        assert_eq!(cfg.language, "");
        assert!(cfg.enable_itn);
        assert_eq!(cfg.active_preset_id, "raw");
        assert_eq!(cfg.llm_model, "step-3.5-flash");
        assert_eq!(cfg.theme, ThemePreference::System);
        assert_eq!(cfg.hotkeys.dictate_key, 100);
        assert_eq!(cfg.hotkeys.voice_edit_key, 97);
        assert!(cfg.hotkeys.hey_step_prefix_enabled);
        assert!(cfg.auto_paste);
        assert!(cfg.restore_clipboard);
        assert!(cfg.earcons_enabled);
        assert_eq!(cfg.audio_device, "");
        assert!(!cfg.reduce_motion);
        assert!(cfg.pill_visible);
    }

    #[test]
    fn channel_urls_resolve_for_every_variant() {
        assert_eq!(
            EndpointChannel::PayAsYouGoGlobal.http_base_url(),
            "https://api.stepfun.ai/v1"
        );
        assert_eq!(
            EndpointChannel::StepPlanChina.http_base_url(),
            "https://api.stepfun.com/step_plan/v1"
        );
        assert_eq!(
            EndpointChannel::StepPlanChina.ws_url(),
            "wss://api.stepfun.com/v1/realtime/asr/stream"
        );
        assert_eq!(
            EndpointChannel::PayAsYouGoChina.http_base_url(),
            "https://api.stepfun.com/v1"
        );
        let custom = EndpointChannel::Custom {
            http_base_url: "https://proxy.example.com/v1/".into(),
            ws_url: "wss://proxy.example.com/ws".into(),
        };
        assert_eq!(custom.http_base_url(), "https://proxy.example.com/v1");
        assert_eq!(custom.ws_url(), "wss://proxy.example.com/ws");
    }

    #[test]
    fn effective_api_key_precedence() {
        let mut env = HashMap::new();
        env.insert("STEPFUN_API_KEY", "env-stepfun");
        env.insert("STEP_API_KEY", "env-step");

        let mut cfg = AppConfig {
            api_key: "  explicit-key  ".into(),
            ..AppConfig::default()
        };
        assert_eq!(
            cfg.effective_api_key_with(|k| env.get(k).map(|v| (*v).to_string())),
            Some("explicit-key".into())
        );

        cfg.api_key = "   ".into();
        assert_eq!(
            cfg.effective_api_key_with(|k| env.get(k).map(|v| (*v).to_string())),
            Some("env-stepfun".into())
        );

        env.remove("STEPFUN_API_KEY");
        assert_eq!(
            cfg.effective_api_key_with(|k| env.get(k).map(|v| (*v).to_string())),
            Some("env-step".into())
        );

        env.insert("STEP_API_KEY", "   ");
        assert_eq!(
            cfg.effective_api_key_with(|k| env.get(k).map(|v| (*v).to_string())),
            None
        );
    }

    #[test]
    fn serde_round_trip_and_atomic_save_permissions() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("config.json");

        // Missing file loads defaults cleanly.
        assert_eq!(AppConfig::load_from(&path).unwrap(), AppConfig::default());

        let cfg = AppConfig {
            api_key: "sk-test-secret".into(),
            channel: EndpointChannel::PayAsYouGoGlobal,
            asr_mode: AsrMode::default_stream(),
            language: "en".into(),
            active_preset_id: "clean".into(),
            theme: ThemePreference::Dark,
            ..AppConfig::default()
        };
        cfg.save_to(&path).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = AppConfig::load_from(&path).unwrap();
        assert_eq!(loaded, cfg);
    }

    #[test]
    fn step_plan_channels_resolve_to_stepaudio_25_asr() {
        let legacy_step_plan = AppConfig {
            channel: EndpointChannel::StepPlanGlobal,
            asr_mode: AsrMode::Sse {
                model: AsrSseModel::StepAudio3Max,
            },
            ..AppConfig::default()
        };
        assert_eq!(legacy_step_plan.effective_sse_model(), AsrSseModel::StepAudio25);
        assert_eq!(legacy_step_plan.effective_asr_model(), "stepaudio-2.5-asr");
        assert!(!legacy_step_plan.effective_streaming());

        let step_plan_stream = AppConfig {
            channel: EndpointChannel::StepPlanChina,
            asr_mode: AsrMode::default_stream(),
            ..AppConfig::default()
        };
        assert!(!step_plan_stream.effective_streaming());
        assert_eq!(step_plan_stream.effective_asr_model(), "stepaudio-2.5-asr");

        let payg_max = AppConfig {
            channel: EndpointChannel::PayAsYouGoGlobal,
            asr_mode: AsrMode::Sse {
                model: AsrSseModel::StepAudio3Max,
            },
            ..AppConfig::default()
        };
        assert_eq!(payg_max.effective_sse_model(), AsrSseModel::StepAudio3Max);
        assert_eq!(payg_max.effective_asr_model(), "stepaudio-3-asr-max");

        let payg_stream = AppConfig {
            channel: EndpointChannel::PayAsYouGoGlobal,
            asr_mode: AsrMode::default_stream(),
            ..AppConfig::default()
        };
        assert!(payg_stream.effective_streaming());
        assert_eq!(payg_stream.effective_asr_model(), "stepaudio-2.5-asr-stream");
    }

    #[test]
    fn validation_rejects_bad_language_or_custom_urls() {
        let bad_lang = AppConfig {
            language: "de".into(),
            ..AppConfig::default()
        };
        assert!(bad_lang.validate().is_err());

        let bad_custom = AppConfig {
            channel: EndpointChannel::Custom {
                http_base_url: "ftp://invalid".into(),
                ws_url: "wss://ok.example.com".into(),
            },
            ..AppConfig::default()
        };
        assert!(bad_custom.validate().is_err());
    }
}
