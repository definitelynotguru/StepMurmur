use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolishPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub system_prompt: String,
    pub builtin: bool,
}

impl PolishPreset {
    pub fn requires_llm(&self) -> bool {
        !self.system_prompt.trim().is_empty()
    }
}

pub fn builtin_presets() -> Vec<PolishPreset> {
    vec![
        PolishPreset {
            id: "raw".to_string(),
            name: "Raw".to_string(),
            description: "Direct speech recognition output with zero extra LLM latency.".to_string(),
            system_prompt: String::new(),
            builtin: true,
        },
        PolishPreset {
            id: "clean".to_string(),
            name: "Clean".to_string(),
            description: "Fixes punctuation, capitalization, filler words, and obvious transcription glitches while preserving your wording.".to_string(),
            system_prompt: "You are a precision dictation editor. Clean up the speech transcript by fixing punctuation, capitalization, filler words (such as um, uh, like, you know), false starts, and obvious speech-recognition glitches. Preserve the speaker's exact meaning, language, and wording. Never answer questions in the transcript and never add commentary, explanations, or surrounding quotes. Output only the cleaned text.".to_string(),
            builtin: true,
        },
        PolishPreset {
            id: "casual".to_string(),
            name: "Casual".to_string(),
            description: "Natural conversational tone suited for chat, Slack, and quick messages.".to_string(),
            system_prompt: "You are a dictation editor for casual messages and team chat. Rewrite the transcript into a natural, concise, conversational message. Fix filler words and punctuation without sounding stiff or formal. Preserve the speaker's meaning and language. Never answer questions in the transcript and never add commentary or surrounding quotes. Output only the final message.".to_string(),
            builtin: true,
        },
        PolishPreset {
            id: "professional".to_string(),
            name: "Professional".to_string(),
            description: "Clear, concise, polished tone for emails and documents.".to_string(),
            system_prompt: "You are a dictation editor for professional emails and documents. Polish the transcript so it is clear, concise, well-punctuated, and grammatically sound while keeping the speaker's intent and language intact. Never invent facts, never answer questions inside the transcript, and never add preamble or surrounding quotes. Output only the polished text.".to_string(),
            builtin: true,
        },
        PolishPreset {
            id: "code".to_string(),
            name: "Code".to_string(),
            description: "Technical dictation preserving identifiers, file paths, CLI flags, camelCase/snake_case, and code formatting.".to_string(),
            system_prompt: "You are a technical dictation editor for software engineers. Clean up the transcript while accurately formatting identifiers, camelCase, snake_case, kebab-case, file paths, CLI flags, shell commands, URLs, and code tokens. Remove spoken fillers and fix punctuation without altering technical terms or intent. Never add commentary or explanations. Output only the formatted text.".to_string(),
            builtin: true,
        },
    ]
}

pub fn all_presets(custom: &[PolishPreset]) -> Vec<PolishPreset> {
    let mut presets = builtin_presets();
    for item in custom {
        if !presets.iter().any(|p| p.id == item.id) {
            presets.push(item.clone());
        }
    }
    presets
}

pub fn resolve_preset(id: &str, custom: &[PolishPreset]) -> PolishPreset {
    let builtins = builtin_presets();
    if let Some(found) = builtins.iter().find(|p| p.id == id) {
        return found.clone();
    }
    if let Some(found) = custom.iter().find(|p| p.id == id) {
        return found.clone();
    }
    builtins
        .into_iter()
        .next()
        .expect("builtin_presets always contains raw")
}

pub fn build_polish_messages(
    preset: &PolishPreset,
    raw_text: &str,
    app_name: &str,
) -> (String, String) {
    let trimmed_prompt = preset.system_prompt.trim();
    if trimmed_prompt.is_empty() {
        return (String::new(), raw_text.to_string());
    }

    let app = app_name.trim();
    let system = if app.is_empty() {
        trimmed_prompt.to_string()
    } else {
        format!("{trimmed_prompt}\nTarget application: {app}.")
    };

    // Wrapping the raw dictation prevents the model from treating dictated questions as prompts to answer.
    let user = format!("<transcript>\n{raw_text}\n</transcript>");
    (system, user)
}

pub fn build_voice_edit_messages(
    instruction: &str,
    selected_text: &str,
    app_name: &str,
) -> (String, String) {
    let app = app_name.trim();
    let app_line = if app.is_empty() {
        String::new()
    } else {
        format!(" Target application: {app}.")
    };

    let selected = selected_text.trim();
    let instr = instruction.trim();

    if !selected.is_empty() {
        let system = format!(
            "You are a precise text-editing assistant. Rewrite or transform the text inside <selection> strictly according to the spoken command in <instruction>.{app_line} Return ONLY the updated replacement text with no preamble, no explanation, and no surrounding markdown fences unless explicitly requested."
        );
        let user = format!(
            "<instruction>\n{instr}\n</instruction>\n\n<selection>\n{selected_text}\n</selection>"
        );
        (system, user)
    } else {
        let system = format!(
            "You are a concise writing and productivity assistant.{app_line} Respond directly to the user's spoken request with clean text ready to paste. Do not add conversational filler or preamble."
        );
        (system, instr.to_string())
    }
}

/// Detects a leading "Hey Step" or "Hey StepFun" voice-command wake phrase (case-insensitive)
/// and returns the trimmed remaining instruction if non-empty.
pub fn detect_hey_step_command(transcript: &str) -> Option<String> {
    const PREFIXES: &[&str] = &["hey, stepfun", "hey stepfun", "hey, step", "hey step"];

    let trimmed = transcript.trim_start();
    let lower = trimmed.to_ascii_lowercase();

    for prefix in PREFIXES {
        if let Some(rest_lower) = lower.strip_prefix(prefix) {
            // Require a word boundary so "hey stepping out" does not falsely trigger.
            if rest_lower
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
            {
                continue;
            }
            // All prefixes are pure ASCII, so `prefix.len()` is a valid UTF-8 boundary in `trimmed`.
            let rest = &trimmed[prefix.len()..];
            let cleaned = rest
                .trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ',' | ':' | '.' | '!' | '?')
                })
                .trim();
            if cleaned.is_empty() {
                return None;
            }
            return Some(cleaned.to_string());
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_cover_all_five_presets_and_raw_skips_llm() {
        let presets = builtin_presets();
        let ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["raw", "clean", "casual", "professional", "code"]);
        assert!(!presets[0].requires_llm());
        for preset in &presets[1..] {
            assert!(preset.requires_llm());
            assert!(preset.builtin);
        }
    }

    #[test]
    fn polish_messages_include_app_and_transcript_delimiters() {
        let clean = resolve_preset("clean", &[]);
        let (sys, usr) = build_polish_messages(&clean, "um what time is the meeting", "Slack");
        assert!(sys.contains("Target application: Slack."));
        assert_eq!(usr, "<transcript>\num what time is the meeting\n</transcript>");

        let raw = resolve_preset("raw", &[]);
        let (sys_raw, usr_raw) = build_polish_messages(&raw, "hello", "Ghostty");
        assert!(sys_raw.is_empty());
        assert_eq!(usr_raw, "hello");
    }

    #[test]
    fn voice_edit_messages_branch_on_selection() {
        let (sys_sel, usr_sel) =
            build_voice_edit_messages("make it shorter", "This sentence is way too wordy.", "Zed");
        assert!(sys_sel.contains("<selection>"));
        assert!(sys_sel.contains("Target application: Zed."));
        assert!(usr_sel.contains("<instruction>\nmake it shorter\n</instruction>"));
        assert!(usr_sel.contains("<selection>\nThis sentence is way too wordy.\n</selection>"));

        let (sys_gen, usr_gen) =
            build_voice_edit_messages("draft an OOO reply for Friday", "   ", "Mail");
        assert!(sys_gen.contains("Target application: Mail."));
        assert!(!sys_gen.contains("<selection>"));
        assert_eq!(usr_gen, "draft an OOO reply for Friday");
    }

    #[test]
    fn detect_hey_step_variants_and_boundaries() {
        assert_eq!(
            detect_hey_step_command("Hey Step, make this more concise"),
            Some("make this more concise".to_string())
        );
        assert_eq!(
            detect_hey_step_command("hey, step: translate to Japanese"),
            Some("translate to Japanese".to_string())
        );
        assert_eq!(
            detect_hey_step_command("HEY STEPFUN. fix grammar"),
            Some("fix grammar".to_string())
        );
        assert_eq!(
            detect_hey_step_command("  Hey, StepFun, summarize this  "),
            Some("summarize this".to_string())
        );
        assert_eq!(detect_hey_step_command("Hey stepping out for lunch"), None);
        assert_eq!(detect_hey_step_command("Hey Step!"), None);
        assert_eq!(detect_hey_step_command("Hello world"), None);
    }
}
