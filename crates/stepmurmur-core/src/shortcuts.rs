use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutRule {
    pub id: String,
    pub trigger: String,
    pub replacement: String,
    pub description: String,
    pub created_at: i64,
}

/// Applies voice shortcut rules case-insensitively on word boundaries, prioritizing the longest
/// matching trigger at every position so overlapping rules never clobber each other.
pub fn apply_shortcuts(text: &str, rules: &[ShortcutRule]) -> String {
    let mut active: Vec<(&str, &str, usize)> = rules
        .iter()
        .enumerate()
        .filter_map(|(idx, rule)| {
            let trigger = rule.trigger.trim();
            if trigger.is_empty() {
                None
            } else {
                Some((trigger, rule.replacement.as_str(), idx))
            }
        })
        .collect();

    if active.is_empty() || text.is_empty() {
        return text.to_string();
    }

    active.sort_by(|a, b| {
        b.0.chars()
            .count()
            .cmp(&a.0.chars().count())
            .then_with(|| b.0.len().cmp(&a.0.len()))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    let mut prev_char: Option<char> = None;

    while pos < text.len() {
        let mut matched = None;
        if prev_char.is_none_or(|c| !is_word_char(c)) {
            let slice = &text[pos..];
            for &(trigger, replacement, _) in &active {
                if let Some(consumed_bytes) = match_trigger_at_start(slice, trigger) {
                    let next_char = slice[consumed_bytes..].chars().next();
                    if next_char.is_none_or(|c| !is_word_char(c)) {
                        matched = Some((consumed_bytes, replacement));
                        break;
                    }
                }
            }
        }

        if let Some((consumed_bytes, replacement)) = matched {
            out.push_str(replacement);
            prev_char = text[pos..pos + consumed_bytes].chars().next_back();
            pos += consumed_bytes;
        } else {
            let ch = text[pos..].chars().next().expect("pos < text.len()");
            out.push(ch);
            prev_char = Some(ch);
            pos += ch.len_utf8();
        }
    }

    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn match_trigger_at_start(haystack: &str, trigger: &str) -> Option<usize> {
    let mut hay_chars = haystack.char_indices();
    let mut end_byte = 0usize;

    for trig_ch in trigger.chars() {
        let (idx, hay_ch) = hay_chars.next()?;
        if !hay_ch.to_lowercase().eq(trig_ch.to_lowercase()) {
            return None;
        }
        end_byte = idx + hay_ch.len_utf8();
    }

    Some(end_byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(trigger: &str, replacement: &str) -> ShortcutRule {
        ShortcutRule {
            id: format!("r-{trigger}"),
            trigger: trigger.to_string(),
            replacement: replacement.to_string(),
            description: String::new(),
            created_at: 0,
        }
    }

    #[test]
    fn longest_match_wins_and_is_case_insensitive() {
        let rules = vec![
            rule("my email", "short@example.com"),
            rule("my email address", "full.address@example.com"),
        ];
        let out = apply_shortcuts(
            "Reach me at MY EMAIL ADDRESS or just my email!",
            &rules,
        );
        assert_eq!(
            out,
            "Reach me at full.address@example.com or just short@example.com!"
        );
    }

    #[test]
    fn respects_word_boundaries_and_punctuation_adjacency() {
        let rules = vec![
            rule("cal link", "https://cal.com/parth"),
            rule("gh", "https://github.com/stepfun-ai"),
        ];
        assert_eq!(
            apply_shortcuts("(cal link), right?", &rules),
            "(https://cal.com/parth), right?"
        );
        assert_eq!(
            apply_shortcuts("high quality gh.", &rules),
            "high quality https://github.com/stepfun-ai."
        );
        assert_eq!(
            apply_shortcuts("cal links should stay", &rules),
            "cal links should stay"
        );
    }

    #[test]
    fn single_pass_prevents_recursive_re_expansion() {
        let rules = vec![
            rule("sig", "Best, Parth (sig)"),
        ];
        assert_eq!(apply_shortcuts("Add sig here", &rules), "Add Best, Parth (sig) here");
    }

    #[test]
    fn ignores_empty_triggers_and_handles_unicode() {
        let rules = vec![
            rule("   ", "ignored"),
            rule("café", "coffee shop"),
        ];
        assert_eq!(apply_shortcuts("Meet at CAFÉ, soon!", &rules), "Meet at coffee shop, soon!");
    }
}
