use serde::{Deserialize, Serialize};

use crate::presets::detect_hey_step_command;

/// Minimum PCM audio bytes required for a valid capture (100ms at 16kHz, 16-bit signed LE mono).
pub const MIN_AUDIO_BYTES: usize = 3200;
pub const DONE_RESET_MS: u64 = 1800;
pub const ERROR_RESET_MS: u64 = 4000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusedContext {
    pub app_name: String,
    pub window_title: String,
    pub selected_text: String,
    pub is_terminal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureKind {
    Dictation { hands_free: bool },
    VoiceEdit { selected_text: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DictationPhase {
    #[default]
    Idle,
    Listening {
        attempt: u64,
        kind: CaptureKind,
        context: FocusedContext,
        started_at_ms: u64,
        partial_text: String,
        unstable_stash: String,
    },
    Transcribing {
        attempt: u64,
        kind: CaptureKind,
        context: FocusedContext,
        duration_ms: u64,
        partial_text: String,
    },
    Formatting {
        attempt: u64,
        kind: CaptureKind,
        context: FocusedContext,
        duration_ms: u64,
        raw_text: String,
        instruction: Option<String>,
    },
    Done {
        attempt: u64,
        word_count: usize,
        pasted: bool,
    },
    ResultCard {
        attempt: u64,
        title: String,
        instruction: String,
        output: String,
        has_selection: bool,
    },
    Error {
        attempt: u64,
        message: String,
    },
}

impl DictationPhase {
    pub fn attempt(&self) -> Option<u64> {
        match self {
            Self::Idle => None,
            Self::Listening { attempt, .. }
            | Self::Transcribing { attempt, .. }
            | Self::Formatting { attempt, .. }
            | Self::Done { attempt, .. }
            | Self::ResultCard { attempt, .. }
            | Self::Error { attempt, .. } => Some(*attempt),
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Listening { .. } | Self::Transcribing { .. } | Self::Formatting { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictationEvent {
    StartDictation {
        hands_free: bool,
        context: FocusedContext,
        now_ms: u64,
        has_api_key: bool,
    },
    StartVoiceEdit {
        context: FocusedContext,
        now_ms: u64,
        has_api_key: bool,
    },
    UpgradeHandsFree,
    StopCapture {
        now_ms: u64,
        audio_bytes: usize,
    },
    Cancel,
    StreamDelta {
        attempt: u64,
        text: String,
        stash: String,
    },
    TranscriptionReady {
        attempt: u64,
        raw_text: String,
        tokens: u64,
        hey_step_enabled: bool,
        needs_llm_polish: bool,
    },
    PolishReady {
        attempt: u64,
        final_text: String,
        tokens: u64,
    },
    Failed {
        attempt: u64,
        message: String,
    },
    DismissCard,
    TimeoutClear {
        attempt: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictationEffect {
    PlayEarcon(&'static str),
    StartAudioCapture {
        attempt: u64,
        streaming: bool,
    },
    StopAudioAndTranscribe {
        attempt: u64,
        streaming: bool,
    },
    CancelAudioAndNetwork {
        attempt: u64,
    },
    RunLlmPolish {
        attempt: u64,
        raw_text: String,
        context: FocusedContext,
    },
    RunVoiceEditLlm {
        attempt: u64,
        instruction: String,
        selected_text: String,
        context: FocusedContext,
    },
    CommitDictationResult {
        raw_text: String,
        final_text: String,
        context: FocusedContext,
        duration_ms: u64,
        kind: &'static str,
        tokens: u64,
    },
    SaveVoiceEditTake {
        instruction: String,
        output: String,
        context: FocusedContext,
        duration_ms: u64,
        tokens: u64,
    },
    ScheduleIdleReset {
        attempt: u64,
        after_ms: u64,
    },
}

#[derive(Debug, Clone, Default)]
pub struct DictationMachine {
    pub phase: DictationPhase,
    next_attempt: u64,
    attempt_tokens: u64,
}

impl DictationMachine {
    pub fn new() -> Self {
        Self::default()
    }

    fn alloc_attempt(&mut self) -> u64 {
        self.next_attempt += 1;
        self.attempt_tokens = 0;
        self.next_attempt
    }

    pub fn step(&mut self, event: DictationEvent, streaming_mode: bool) -> Vec<DictationEffect> {
        match event {
            DictationEvent::StartDictation {
                hands_free,
                context,
                now_ms,
                has_api_key,
            } => {
                if self.phase.is_busy() {
                    return vec![];
                }
                let attempt = self.alloc_attempt();
                if !has_api_key {
                    self.phase = DictationPhase::Error {
                        attempt,
                        message: "StepFun API key is missing. Add your key in Settings.".to_string(),
                    };
                    return vec![
                        DictationEffect::PlayEarcon("error"),
                        DictationEffect::ScheduleIdleReset {
                            attempt,
                            after_ms: ERROR_RESET_MS,
                        },
                    ];
                }
                self.phase = DictationPhase::Listening {
                    attempt,
                    kind: CaptureKind::Dictation { hands_free },
                    context,
                    started_at_ms: now_ms,
                    partial_text: String::new(),
                    unstable_stash: String::new(),
                };
                vec![
                    DictationEffect::PlayEarcon("start"),
                    DictationEffect::StartAudioCapture {
                        attempt,
                        streaming: streaming_mode,
                    },
                ]
            }

            DictationEvent::StartVoiceEdit {
                context,
                now_ms,
                has_api_key,
            } => {
                if self.phase.is_busy() {
                    return vec![];
                }
                let attempt = self.alloc_attempt();
                if !has_api_key {
                    self.phase = DictationPhase::Error {
                        attempt,
                        message: "StepFun API key is missing. Add your key in Settings.".to_string(),
                    };
                    return vec![
                        DictationEffect::PlayEarcon("error"),
                        DictationEffect::ScheduleIdleReset {
                            attempt,
                            after_ms: ERROR_RESET_MS,
                        },
                    ];
                }
                let selected_text = context.selected_text.clone();
                self.phase = DictationPhase::Listening {
                    attempt,
                    kind: CaptureKind::VoiceEdit { selected_text },
                    context,
                    started_at_ms: now_ms,
                    partial_text: String::new(),
                    unstable_stash: String::new(),
                };
                vec![
                    DictationEffect::PlayEarcon("start"),
                    DictationEffect::StartAudioCapture {
                        attempt,
                        streaming: streaming_mode,
                    },
                ]
            }

            DictationEvent::UpgradeHandsFree => {
                if let DictationPhase::Listening {
                    kind: CaptureKind::Dictation { hands_free },
                    ..
                } = &mut self.phase
                {
                    *hands_free = true;
                }
                vec![]
            }

            DictationEvent::StopCapture {
                now_ms,
                audio_bytes,
            } => {
                if !matches!(self.phase, DictationPhase::Listening { .. }) {
                    return vec![];
                }
                let DictationPhase::Listening {
                    attempt,
                    kind,
                    context,
                    started_at_ms,
                    partial_text,
                    ..
                } = std::mem::take(&mut self.phase)
                else {
                    unreachable!();
                };

                if audio_bytes < MIN_AUDIO_BYTES {
                    self.phase = DictationPhase::Idle;
                    return vec![DictationEffect::CancelAudioAndNetwork { attempt }];
                }

                let duration_ms = now_ms.saturating_sub(started_at_ms);
                self.phase = DictationPhase::Transcribing {
                    attempt,
                    kind,
                    context,
                    duration_ms,
                    partial_text,
                };
                vec![
                    DictationEffect::PlayEarcon("stop"),
                    DictationEffect::StopAudioAndTranscribe {
                        attempt,
                        streaming: streaming_mode,
                    },
                ]
            }

            DictationEvent::Cancel => match &self.phase {
                DictationPhase::Listening { attempt, .. }
                | DictationPhase::Transcribing { attempt, .. }
                | DictationPhase::Formatting { attempt, .. } => {
                    let attempt = *attempt;
                    self.phase = DictationPhase::Idle;
                    vec![
                        DictationEffect::CancelAudioAndNetwork { attempt },
                        DictationEffect::PlayEarcon("cancel"),
                    ]
                }
                DictationPhase::Done { .. }
                | DictationPhase::ResultCard { .. }
                | DictationPhase::Error { .. } => {
                    self.phase = DictationPhase::Idle;
                    vec![]
                }
                DictationPhase::Idle => vec![],
            },

            DictationEvent::StreamDelta {
                attempt,
                text,
                stash,
            } => {
                match &mut self.phase {
                    DictationPhase::Listening {
                        attempt: active,
                        partial_text,
                        unstable_stash,
                        ..
                    } if *active == attempt => {
                        *partial_text = text;
                        *unstable_stash = stash;
                    }
                    DictationPhase::Transcribing {
                        attempt: active,
                        partial_text,
                        ..
                    } if *active == attempt => {
                        *partial_text = text;
                    }
                    _ => {}
                }
                vec![]
            }

            DictationEvent::TranscriptionReady {
                attempt,
                raw_text,
                tokens,
                hey_step_enabled,
                needs_llm_polish,
            } => {
                if !matches!(
                    self.phase,
                    DictationPhase::Transcribing { attempt: active, .. } if active == attempt
                ) {
                    return vec![];
                }
                let DictationPhase::Transcribing {
                    attempt,
                    kind,
                    context,
                    duration_ms,
                    ..
                } = std::mem::take(&mut self.phase)
                else {
                    unreachable!();
                };

                let trimmed = raw_text.trim().to_string();
                if trimmed.is_empty() {
                    self.phase = DictationPhase::Idle;
                    return vec![];
                }

                self.attempt_tokens = tokens;

                match kind {
                    CaptureKind::VoiceEdit { selected_text } => {
                        self.phase = DictationPhase::Formatting {
                            attempt,
                            kind: CaptureKind::VoiceEdit {
                                selected_text: selected_text.clone(),
                            },
                            context: context.clone(),
                            duration_ms,
                            raw_text: trimmed.clone(),
                            instruction: Some(trimmed.clone()),
                        };
                        vec![DictationEffect::RunVoiceEditLlm {
                            attempt,
                            instruction: trimmed,
                            selected_text,
                            context,
                        }]
                    }
                    CaptureKind::Dictation { .. } => {
                        if hey_step_enabled
                            && let Some(instruction) = detect_hey_step_command(&trimmed)
                        {
                            let selected_text = context.selected_text.clone();
                            self.phase = DictationPhase::Formatting {
                                attempt,
                                kind: CaptureKind::VoiceEdit {
                                    selected_text: selected_text.clone(),
                                },
                                context: context.clone(),
                                duration_ms,
                                raw_text: trimmed,
                                instruction: Some(instruction.clone()),
                            };
                            return vec![DictationEffect::RunVoiceEditLlm {
                                attempt,
                                instruction,
                                selected_text,
                                context,
                            }];
                        }

                        if needs_llm_polish {
                            self.phase = DictationPhase::Formatting {
                                attempt,
                                kind,
                                context: context.clone(),
                                duration_ms,
                                raw_text: trimmed.clone(),
                                instruction: None,
                            };
                            vec![DictationEffect::RunLlmPolish {
                                attempt,
                                raw_text: trimmed,
                                context,
                            }]
                        } else {
                            let word_count = count_words(&trimmed);
                            self.phase = DictationPhase::Done {
                                attempt,
                                word_count,
                                pasted: true,
                            };
                            vec![
                                DictationEffect::CommitDictationResult {
                                    raw_text: trimmed.clone(),
                                    final_text: trimmed,
                                    context,
                                    duration_ms,
                                    kind: "dictation",
                                    tokens,
                                },
                                DictationEffect::PlayEarcon("complete"),
                                DictationEffect::ScheduleIdleReset {
                                    attempt,
                                    after_ms: DONE_RESET_MS,
                                },
                            ]
                        }
                    }
                }
            }

            DictationEvent::PolishReady {
                attempt,
                final_text,
                tokens,
            } => {
                if !matches!(
                    self.phase,
                    DictationPhase::Formatting { attempt: active, .. } if active == attempt
                ) {
                    return vec![];
                }
                let DictationPhase::Formatting {
                    attempt,
                    kind,
                    context,
                    duration_ms,
                    raw_text,
                    instruction,
                } = std::mem::take(&mut self.phase)
                else {
                    unreachable!();
                };

                let total_tokens = self.attempt_tokens.saturating_add(tokens);
                let cleaned = final_text.trim().to_string();

                match kind {
                    CaptureKind::Dictation { .. } => {
                        let output = if cleaned.is_empty() {
                            raw_text.clone()
                        } else {
                            cleaned
                        };
                        let word_count = count_words(&output);
                        self.phase = DictationPhase::Done {
                            attempt,
                            word_count,
                            pasted: true,
                        };
                        vec![
                            DictationEffect::CommitDictationResult {
                                raw_text,
                                final_text: output,
                                context,
                                duration_ms,
                                kind: "dictation",
                                tokens: total_tokens,
                            },
                            DictationEffect::PlayEarcon("complete"),
                            DictationEffect::ScheduleIdleReset {
                                attempt,
                                after_ms: DONE_RESET_MS,
                            },
                        ]
                    }
                    CaptureKind::VoiceEdit { selected_text } => {
                        let has_selection = !selected_text.trim().is_empty();
                        let instr = instruction.unwrap_or(raw_text);
                        let title = if has_selection {
                            "Voice Edit".to_string()
                        } else {
                            "StepFun Answer".to_string()
                        };
                        self.phase = DictationPhase::ResultCard {
                            attempt,
                            title,
                            instruction: instr.clone(),
                            output: cleaned.clone(),
                            has_selection,
                        };
                        vec![
                            DictationEffect::SaveVoiceEditTake {
                                instruction: instr,
                                output: cleaned,
                                context,
                                duration_ms,
                                tokens: total_tokens,
                            },
                            DictationEffect::PlayEarcon("complete"),
                        ]
                    }
                }
            }

            DictationEvent::Failed { attempt, message } => {
                if !(self.phase.is_busy() && self.phase.attempt() == Some(attempt)) {
                    return vec![];
                }
                self.phase = DictationPhase::Error { attempt, message };
                vec![
                    DictationEffect::PlayEarcon("error"),
                    DictationEffect::ScheduleIdleReset {
                        attempt,
                        after_ms: ERROR_RESET_MS,
                    },
                ]
            }

            DictationEvent::DismissCard => {
                if matches!(self.phase, DictationPhase::ResultCard { .. }) {
                    self.phase = DictationPhase::Idle;
                }
                vec![]
            }

            DictationEvent::TimeoutClear { attempt } => {
                if matches!(
                    self.phase,
                    DictationPhase::Done { attempt: active, .. }
                        | DictationPhase::Error { attempt: active, .. }
                        if active == attempt
                ) {
                    self.phase = DictationPhase::Idle;
                }
                vec![]
            }
        }
    }
}

/// Counts words across both whitespace-delimited languages and CJK scripts.
pub fn count_words(text: &str) -> usize {
    let mut count = 0usize;
    let mut in_latin_word = false;

    for ch in text.chars() {
        if is_cjk(ch) {
            in_latin_word = false;
            count += 1;
        } else if ch.is_whitespace() {
            in_latin_word = false;
        } else if ch.is_alphanumeric() && !in_latin_word {
            in_latin_word = true;
            count += 1;
        }
    }
    count
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x3040..=0x309F
            | 0x30A0..=0x30FF
            | 0xAC00..=0xD7AF
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(app: &str, selected: &str) -> FocusedContext {
        FocusedContext {
            app_name: app.to_string(),
            window_title: format!("{app} Window"),
            selected_text: selected.to_string(),
            is_terminal: app == "Ghostty",
        }
    }

    #[test]
    fn missing_api_key_transitions_to_error_and_schedules_reset() {
        let mut m = DictationMachine::new();
        let fx = m.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx("Zed", ""),
                now_ms: 100,
                has_api_key: false,
            },
            false,
        );
        assert!(matches!(m.phase, DictationPhase::Error { attempt: 1, .. }));
        assert_eq!(
            fx,
            vec![
                DictationEffect::PlayEarcon("error"),
                DictationEffect::ScheduleIdleReset {
                    attempt: 1,
                    after_ms: ERROR_RESET_MS,
                },
            ]
        );
        m.step(DictationEvent::TimeoutClear { attempt: 1 }, false);
        assert_eq!(m.phase, DictationPhase::Idle);
    }

    #[test]
    fn short_capture_under_100ms_cancels_silently() {
        let mut m = DictationMachine::new();
        m.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx("Slack", ""),
                now_ms: 1000,
                has_api_key: true,
            },
            true,
        );
        let fx = m.step(
            DictationEvent::StopCapture {
                now_ms: 1050,
                audio_bytes: MIN_AUDIO_BYTES - 1,
            },
            true,
        );
        assert_eq!(m.phase, DictationPhase::Idle);
        assert_eq!(fx, vec![DictationEffect::CancelAudioAndNetwork { attempt: 1 }]);
    }

    #[test]
    fn dictation_raw_flow_completes_without_llm() {
        let mut m = DictationMachine::new();
        let fx = m.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx("Ghostty", ""),
                now_ms: 1000,
                has_api_key: true,
            },
            true,
        );
        assert_eq!(
            fx,
            vec![
                DictationEffect::PlayEarcon("start"),
                DictationEffect::StartAudioCapture {
                    attempt: 1,
                    streaming: true,
                },
            ]
        );

        m.step(DictationEvent::UpgradeHandsFree, true);
        assert!(matches!(
            m.phase,
            DictationPhase::Listening {
                kind: CaptureKind::Dictation { hands_free: true },
                ..
            }
        ));

        m.step(
            DictationEvent::StreamDelta {
                attempt: 1,
                text: "hello ".into(),
                stash: "world".into(),
            },
            true,
        );
        assert!(matches!(
            &m.phase,
            DictationPhase::Listening {
                partial_text,
                unstable_stash,
                ..
            } if partial_text == "hello " && unstable_stash == "world"
        ));

        let fx = m.step(
            DictationEvent::StopCapture {
                now_ms: 2500,
                audio_bytes: 48_000,
            },
            true,
        );
        assert_eq!(
            fx,
            vec![
                DictationEffect::PlayEarcon("stop"),
                DictationEffect::StopAudioAndTranscribe {
                    attempt: 1,
                    streaming: true,
                },
            ]
        );

        let fx = m.step(
            DictationEvent::TranscriptionReady {
                attempt: 1,
                raw_text: "  hello world  ".into(),
                tokens: 42,
                hey_step_enabled: true,
                needs_llm_polish: false,
            },
            true,
        );
        assert_eq!(
            m.phase,
            DictationPhase::Done {
                attempt: 1,
                word_count: 2,
                pasted: true,
            }
        );
        assert_eq!(
            fx,
            vec![
                DictationEffect::CommitDictationResult {
                    raw_text: "hello world".into(),
                    final_text: "hello world".into(),
                    context: ctx("Ghostty", ""),
                    duration_ms: 1500,
                    kind: "dictation",
                    tokens: 42,
                },
                DictationEffect::PlayEarcon("complete"),
                DictationEffect::ScheduleIdleReset {
                    attempt: 1,
                    after_ms: DONE_RESET_MS,
                },
            ]
        );
    }

    #[test]
    fn dictation_with_polish_accumulates_tokens() {
        let mut m = DictationMachine::new();
        m.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx("Zed", ""),
                now_ms: 100,
                has_api_key: true,
            },
            false,
        );
        m.step(
            DictationEvent::StopCapture {
                now_ms: 1100,
                audio_bytes: 32_000,
            },
            false,
        );
        let fx = m.step(
            DictationEvent::TranscriptionReady {
                attempt: 1,
                raw_text: "um ship it".into(),
                tokens: 100,
                hey_step_enabled: true,
                needs_llm_polish: true,
            },
            false,
        );
        assert!(matches!(m.phase, DictationPhase::Formatting { attempt: 1, .. }));
        assert_eq!(
            fx,
            vec![DictationEffect::RunLlmPolish {
                attempt: 1,
                raw_text: "um ship it".into(),
                context: ctx("Zed", ""),
            }]
        );

        let fx = m.step(
            DictationEvent::PolishReady {
                attempt: 1,
                final_text: "Ship it.".into(),
                tokens: 25,
            },
            false,
        );
        assert_eq!(
            m.phase,
            DictationPhase::Done {
                attempt: 1,
                word_count: 2,
                pasted: true,
            }
        );
        assert!(matches!(
            &fx[0],
            DictationEffect::CommitDictationResult {
                raw_text,
                final_text,
                tokens: 125,
                ..
            } if raw_text == "um ship it" && final_text == "Ship it."
        ));
    }

    #[test]
    fn hey_step_prefix_promotes_dictation_to_voice_edit_result_card() {
        let mut m = DictationMachine::new();
        m.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx("Firefox", "Old text"),
                now_ms: 0,
                has_api_key: true,
            },
            false,
        );
        m.step(
            DictationEvent::StopCapture {
                now_ms: 900,
                audio_bytes: 28_800,
            },
            false,
        );
        let fx = m.step(
            DictationEvent::TranscriptionReady {
                attempt: 1,
                raw_text: "Hey Step, make this friendlier".into(),
                tokens: 50,
                hey_step_enabled: true,
                needs_llm_polish: false,
            },
            false,
        );
        assert_eq!(
            fx,
            vec![DictationEffect::RunVoiceEditLlm {
                attempt: 1,
                instruction: "make this friendlier".into(),
                selected_text: "Old text".into(),
                context: ctx("Firefox", "Old text"),
            }]
        );

        let fx = m.step(
            DictationEvent::PolishReady {
                attempt: 1,
                final_text: "Warm new text!".into(),
                tokens: 30,
            },
            false,
        );
        assert_eq!(
            m.phase,
            DictationPhase::ResultCard {
                attempt: 1,
                title: "Voice Edit".into(),
                instruction: "make this friendlier".into(),
                output: "Warm new text!".into(),
                has_selection: true,
            }
        );
        assert_eq!(
            fx,
            vec![
                DictationEffect::SaveVoiceEditTake {
                    instruction: "make this friendlier".into(),
                    output: "Warm new text!".into(),
                    context: ctx("Firefox", "Old text"),
                    duration_ms: 900,
                    tokens: 80,
                },
                DictationEffect::PlayEarcon("complete"),
            ]
        );

        m.step(DictationEvent::DismissCard, false);
        assert_eq!(m.phase, DictationPhase::Idle);
    }

    #[test]
    fn direct_voice_edit_without_selection_shows_answer_card() {
        let mut m = DictationMachine::new();
        m.step(
            DictationEvent::StartVoiceEdit {
                context: ctx("Slack", ""),
                now_ms: 500,
                has_api_key: true,
            },
            false,
        );
        m.step(
            DictationEvent::StopCapture {
                now_ms: 1500,
                audio_bytes: 32_000,
            },
            false,
        );
        m.step(
            DictationEvent::TranscriptionReady {
                attempt: 1,
                raw_text: "write a quick thank you note".into(),
                tokens: 10,
                hey_step_enabled: false,
                needs_llm_polish: false,
            },
            false,
        );
        m.step(
            DictationEvent::PolishReady {
                attempt: 1,
                final_text: "Thanks so much for your help!".into(),
                tokens: 20,
            },
            false,
        );
        assert_eq!(
            m.phase,
            DictationPhase::ResultCard {
                attempt: 1,
                title: "StepFun Answer".into(),
                instruction: "write a quick thank you note".into(),
                output: "Thanks so much for your help!".into(),
                has_selection: false,
            }
        );
    }

    #[test]
    fn stale_attempt_fencing_blocks_out_of_order_events() {
        let mut m = DictationMachine::new();
        // Attempt 1 started and cancelled
        m.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx("Zed", ""),
                now_ms: 100,
                has_api_key: true,
            },
            true,
        );
        let cancel_fx = m.step(DictationEvent::Cancel, true);
        assert_eq!(
            cancel_fx,
            vec![
                DictationEffect::CancelAudioAndNetwork { attempt: 1 },
                DictationEffect::PlayEarcon("cancel"),
            ]
        );
        assert_eq!(m.phase, DictationPhase::Idle);

        // Attempt 2 starts
        m.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx("Zed", ""),
                now_ms: 200,
                has_api_key: true,
            },
            true,
        );
        let snapshot = m.phase.clone();

        // Stale events from attempt 1 must all be ignored without mutating attempt 2
        assert!(m
            .step(
                DictationEvent::StreamDelta {
                    attempt: 1,
                    text: "stale".into(),
                    stash: "stale".into(),
                },
                true
            )
            .is_empty());
        assert!(m
            .step(
                DictationEvent::Failed {
                    attempt: 1,
                    message: "old network error".into(),
                },
                true
            )
            .is_empty());
        assert!(m
            .step(
                DictationEvent::TranscriptionReady {
                    attempt: 1,
                    raw_text: "stale".into(),
                    tokens: 9,
                    hey_step_enabled: true,
                    needs_llm_polish: false,
                },
                true
            )
            .is_empty());
        assert!(m
            .step(
                DictationEvent::PolishReady {
                    attempt: 1,
                    final_text: "stale".into(),
                    tokens: 9,
                },
                true
            )
            .is_empty());
        assert!(m
            .step(DictationEvent::TimeoutClear { attempt: 1 }, true)
            .is_empty());
        assert_eq!(m.phase, snapshot);

        // Matching Failed for attempt 2 transitions cleanly to Error
        let err_fx = m.step(
            DictationEvent::Failed {
                attempt: 2,
                message: "timeout".into(),
            },
            true,
        );
        assert_eq!(
            m.phase,
            DictationPhase::Error {
                attempt: 2,
                message: "timeout".into(),
            }
        );
        assert_eq!(err_fx.len(), 2);

        // Wrong attempt TimeoutClear does not clear attempt 2's Error
        m.step(DictationEvent::TimeoutClear { attempt: 1 }, true);
        assert!(matches!(m.phase, DictationPhase::Error { attempt: 2, .. }));

        // Matching TimeoutClear clears it
        m.step(DictationEvent::TimeoutClear { attempt: 2 }, true);
        assert_eq!(m.phase, DictationPhase::Idle);
    }

    #[test]
    fn count_words_handles_english_and_cjk() {
        assert_eq!(count_words(""), 0);
        assert_eq!(count_words("hello world"), 2);
        assert_eq!(count_words("你好世界"), 4);
        assert_eq!(count_words("Hello 世界!"), 3);
    }

    #[test]
    fn empty_transcript_returns_to_idle_and_busy_guards_reentry() {
        let mut m = DictationMachine::new();
        m.step(
            DictationEvent::StartDictation {
                hands_free: false,
                context: ctx("Zed", ""),
                now_ms: 100,
                has_api_key: true,
            },
            false,
        );
        // Re-entry while busy must be ignored
        assert!(m
            .step(
                DictationEvent::StartVoiceEdit {
                    context: ctx("Zed", "selected"),
                    now_ms: 150,
                    has_api_key: true,
                },
                false
            )
            .is_empty());
        assert!(matches!(
            m.phase,
            DictationPhase::Listening {
                attempt: 1,
                kind: CaptureKind::Dictation { .. },
                ..
            }
        ));

        m.step(
            DictationEvent::StopCapture {
                now_ms: 600,
                audio_bytes: 16_000,
            },
            false,
        );
        let fx = m.step(
            DictationEvent::TranscriptionReady {
                attempt: 1,
                raw_text: "   \n\t ".into(),
                tokens: 5,
                hey_step_enabled: true,
                needs_llm_polish: true,
            },
            false,
        );
        assert!(fx.is_empty());
        assert_eq!(m.phase, DictationPhase::Idle);
    }
}
