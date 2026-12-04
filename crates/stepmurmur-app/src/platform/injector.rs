//! Wayland text injection and focused-window context capture.
//!
//! Wayland has no protocol for typing into another client, so pasting goes through the clipboard
//! plus `ydotool` (a uinput keyboard), and the focused window is read best-effort from KWin.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use super::process::{current_uid, run_capture, wait_bounded, which};

/// Applications whose paste shortcut is Ctrl+Shift+V.
pub const TERMINAL_HINTS: &[&str] = &[
    "konsole",
    "alacritty",
    "kitty",
    "ghostty",
    "wezterm",
    "foot",
    "terminator",
    "tilix",
    "xterm",
    "urxvt",
    "gnome-terminal",
    "warp",
    "st",
    "tmux",
];

const SELECTION_TIMEOUT: Duration = Duration::from_millis(350);
const CONTEXT_TIMEOUT: Duration = Duration::from_millis(400);
const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(1);
const YDOTOOL_TIMEOUT: Duration = Duration::from_secs(2);
/// Time for the clipboard owner handoff before the paste shortcut fires.
const CLIPBOARD_SETTLE: Duration = Duration::from_millis(50);
/// Time for the target app to read the clipboard before it is restored.
const CLIPBOARD_RESTORE_DELAY: Duration = Duration::from_millis(220);

/// Where the text is going, captured before dictation starts. This is the domain's own
/// [`FocusedContext`](stepmurmur_core::machine::FocusedContext), so it feeds `DictationEvent`
/// without a conversion step.
pub use stepmurmur_core::machine::FocusedContext as WindowContext;

/// Whether the focused application is a terminal, which needs Ctrl+Shift+V instead of Ctrl+V.
pub fn is_terminal_app(app_name: &str, window_title: &str) -> bool {
    if app_name.trim().is_empty() && window_title.trim().is_empty() {
        return false;
    }
    let haystack = format!("{} {}", app_name.to_lowercase(), window_title.to_lowercase());
    TERMINAL_HINTS.iter().any(|hint| matches_hint(&haystack, hint))
}

fn matches_hint(haystack: &str, hint: &str) -> bool {
    if hint.len() <= 2 {
        // Two-letter names such as "st" must match a whole token, otherwise "Visual Studio Code"
        // and "Android Studio" look like terminals.
        haystack.split(|character: char| !character.is_ascii_alphanumeric()).any(|token| token == hint)
    } else {
        haystack.contains(hint)
    }
}

/// Current Wayland primary selection (highlighted text), empty when unavailable.
pub fn get_primary_selection() -> String {
    let Some(wl_paste) = which("wl-paste") else { return String::new() };
    let mut command = Command::new(wl_paste);
    command.arg("--primary").arg("--no-newline");
    run_capture(&mut command, SELECTION_TIMEOUT)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

/// Current clipboard text, or `None` when `wl-paste` cannot read it.
pub fn get_clipboard_text() -> Option<String> {
    let wl_paste = which("wl-paste")?;
    let mut command = Command::new(wl_paste);
    command.arg("--no-newline");
    run_capture(&mut command, SELECTION_TIMEOUT).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

pub fn set_clipboard_text(text: &str) -> bool {
    let Some(wl_copy) = which("wl-copy") else { return false };
    let spawned = Command::new(wl_copy)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else { return false };

    let written = match child.stdin.take() {
        Some(mut stdin) => {
            let written = stdin.write_all(text.as_bytes()).is_ok();
            // Closing stdin is what tells wl-copy the data is complete.
            drop(stdin);
            written
        }
        None => false,
    };
    written && wait_bounded(&mut child, CLIPBOARD_TIMEOUT).is_some_and(|status| status.success())
}

/// Best-effort capture of the focused window on KDE Wayland, optionally reading the Wayland
/// primary selection. Normal dictation skips the primary-selection round-trip so push-to-talk
/// starts immediately; Voice Edit requests it to capture highlighted text.
pub fn capture_window_context(include_selection: bool) -> WindowContext {
    let mut context = WindowContext::default();
    if let Some(kdotool) = which("kdotool") {
        context.app_name = kdotool_query(&kdotool, "getwindowclassname");
        context.window_title = kdotool_query(&kdotool, "getwindowname");
    }
    context.is_terminal = is_terminal_app(&context.app_name, &context.window_title);
    if include_selection {
        context.selected_text = get_primary_selection();
    }
    context
}

/// Best-effort capture of the focused window on KDE Wayland plus the primary selection.
pub fn capture_focused_context() -> WindowContext {
    capture_window_context(true)
}

fn kdotool_query(kdotool: &Path, method: &str) -> String {
    let mut command = Command::new(kdotool);
    command.arg("getactivewindow").arg(method);
    run_capture(&mut command, CONTEXT_TIMEOUT)
        .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned())
        .unwrap_or_default()
}

/// Pastes `text` into the focused window through the clipboard and a synthetic paste shortcut.
pub fn paste_into_focused_window(text: &str, is_terminal: bool, restore_clipboard: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    let previous = if restore_clipboard { get_clipboard_text() } else { None };
    if !set_clipboard_text(text) {
        return false;
    }

    thread::sleep(CLIPBOARD_SETTLE);
    let pasted = send_paste_shortcut(is_terminal);

    if let Some(previous) = previous {
        thread::sleep(CLIPBOARD_RESTORE_DELAY);
        set_clipboard_text(&previous);
    }
    pasted
}

fn send_paste_shortcut(is_terminal: bool) -> bool {
    let Some(ydotool) = which("ydotool") else { return false };
    // Linux evdev keycodes: KEY_LEFTCTRL=29, KEY_LEFTSHIFT=42, KEY_V=47.
    let keys: &[&str] = if is_terminal {
        &["29:1", "42:1", "47:1", "47:0", "42:0", "29:0"]
    } else {
        &["29:1", "47:1", "47:0", "29:0"]
    };

    let mut command = Command::new(ydotool);
    command.arg("key").args(keys);
    if let Some(socket) = ydotool_socket() {
        command.env("YDOTOOL_SOCKET", socket);
    }
    run_capture(&mut command, YDOTOOL_TIMEOUT).is_some()
}

/// The ydotool daemon socket, unless the caller already configured one.
fn ydotool_socket() -> Option<PathBuf> {
    if std::env::var_os("YDOTOOL_SOCKET").is_some() {
        return None;
    }
    let candidates = [
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        Some(PathBuf::from(format!("/run/user/{}", current_uid()))),
    ];
    candidates.into_iter().flatten().map(|dir| dir.join(".ydotool_socket")).find(|socket| socket.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_are_detected_from_the_class_or_title() {
        assert!(is_terminal_app("konsole", "Konsole - ~/Projects"));
        assert!(is_terminal_app("org.kde.konsole", ""));
        assert!(is_terminal_app("com.mitchellh.ghostty", "~"));
        assert!(is_terminal_app("Alacritty", ""));
        assert!(is_terminal_app("", "user@host: ~/Projects - tmux"));
        assert!(is_terminal_app("st", "sh"));
    }

    #[test]
    fn non_terminals_are_not_flagged() {
        assert!(!is_terminal_app("firefox", "Mozilla Firefox"));
        assert!(!is_terminal_app("code", "main.rs - Visual Studio Code"));
        assert!(!is_terminal_app("studio", "Android Studio"));
        assert!(!is_terminal_app("", ""));
        assert!(!is_terminal_app("org.kde.dolphin", "Home"));
    }

    #[test]
    fn short_hints_match_whole_words_only() {
        assert!(matches_hint("st", "st"));
        assert!(matches_hint("xterm - st", "st"));
        assert!(!matches_hint("studio", "st"));
        assert!(!matches_hint("staging", "st"));
    }

    #[test]
    fn every_hint_is_recognised() {
        for hint in TERMINAL_HINTS {
            assert!(is_terminal_app(hint, ""), "hint {hint} was not matched");
        }
    }
}
