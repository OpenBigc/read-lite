use serde::{Deserialize, Serialize};

/// Screen bounding box of the selected text (or cursor fallback), in physical pixels.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// How the selection was captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureMethod {
    /// Captured natively via Accessibility / UI Automation with full text range.
    UiAutomation,
    /// Captured via focused edit/value control (e.g. Win32 Edit/RichEdit or ValuePattern).
    ValueControl,
    /// Captured via clipboard copy fallback (Ctrl+C / Cmd+C) with clipboard restoration.
    ClipboardFallback,
}

/// Structured result of a system-level text selection capture.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionCapture {
    /// Selected text (trimmed, zero-width chars removed).
    pub text: String,
    /// Surrounding paragraph(s) containing the selected text, if available.
    /// `None` when the target app does not expose surrounding text (fallback mode).
    pub context: Option<String>,
    /// Optional bounding rect of the selection or mouse release point (physical pixels).
    pub rect: Option<SelectionRect>,
    /// Source application process name / bundle identifier (for debugging & filtering).
    pub source_app: Option<String>,
    /// Method used to obtain this selection.
    pub method: CaptureMethod,
}

/// Sensitive applications whose selections must NEVER be captured or sent to an LLM.
const DEFAULT_SENSITIVE_APPS: &[&str] = &[
    "1password",
    "1password.exe",
    "bitwarden",
    "bitwarden.exe",
    "keepass",
    "keepass.exe",
    "keepassxc",
    "keepassxc.exe",
    "enpass",
    "enpass.exe",
    "dashlane",
    "dashlane.exe",
    "lastpass",
    "lastpass.exe",
    "credentialuibroker.exe",
    "lockapp.exe",
    "logonui.exe",
    "keychain access",
];

pub fn is_sensitive_app(app_name: &str) -> bool {
    let lower = app_name.trim().to_ascii_lowercase();
    DEFAULT_SENSITIVE_APPS.iter().any(|s| lower == *s || lower.ends_with(&format!("\\{s}")))
}

/// Normalize selected text (strip zero-width characters & trim).
pub fn normalize_selection(raw: &str) -> String {
    raw.replace(['\u{200B}', '\u{FEFF}', '\u{00AD}'], "")
        .trim()
        .to_string()
}

/// Normalize and truncate surrounding paragraph context to stay within token budget
/// while preserving the sentence containing `selection`.
pub fn normalize_context(raw: &str, selection: &str, max_chars: usize) -> Option<String> {
    let cleaned = raw
        .replace(['\u{200B}', '\u{FEFF}', '\u{00AD}'], "")
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    // Collapse excessive internal spaces per line, preserve paragraph breaks.
    let normalized: String = cleaned
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");

    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return None;
    }

    // If the context is identical to the selection itself, it adds no extra sentence context.
    if trimmed == selection {
        return None;
    }

    if trimmed.chars().count() <= max_chars {
        return Some(trimmed.to_string());
    }

    // Center a window around the selection so we don't drop the sentence containing the term.
    let chars: Vec<char> = trimmed.chars().collect();
    if let Some(byte_idx) = trimmed.find(selection) {
        let char_idx = trimmed[..byte_idx].chars().count();
        let half = max_chars / 2;
        let start = char_idx.saturating_sub(half);
        let end = (start + max_chars).min(chars.len());
        let start = end.saturating_sub(max_chars);
        Some(chars[start..end].iter().collect())
    } else {
        Some(chars[..max_chars].iter().collect())
    }
}

pub mod input_hook;

#[cfg(target_os = "windows")]
pub mod windows_capture;

#[cfg(target_os = "macos")]
pub mod macos_capture;

/// Capture the currently selected text and its surrounding paragraph context
/// using platform-native accessibility APIs (without touching the clipboard).
pub fn capture_selection_native() -> Option<SelectionCapture> {
    #[cfg(target_os = "windows")]
    {
        windows_capture::capture_uia_selection()
    }
    #[cfg(target_os = "macos")]
    {
        macos_capture::capture_ax_selection()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

/// Capture selection with fallback (native Accessibility first; if unsupported,
/// simulate copy while saving and restoring the user's clipboard).
pub fn capture_selection_with_fallback() -> Option<SelectionCapture> {
    if let Some(native) = capture_selection_native() {
        return Some(native);
    }

    #[cfg(target_os = "windows")]
    {
        windows_capture::capture_clipboard_fallback()
    }
    #[cfg(target_os = "macos")]
    {
        macos_capture::capture_clipboard_fallback()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_sensitive_apps() {
        assert!(is_sensitive_app("1Password.exe"));
        assert!(is_sensitive_app("keepassxc"));
        assert!(is_sensitive_app("C:\\Program Files\\Bitwarden\\bitwarden.exe"));
        assert!(!is_sensitive_app("chrome.exe"));
        assert!(!is_sensitive_app("Code.exe"));
    }

    #[test]
    fn normalize_selection_strips_zero_width_and_trims() {
        assert_eq!(normalize_selection("  hello\u{200B}world  "), "helloworld");
        assert_eq!(normalize_selection("\u{FEFF}addresses"), "addresses");
    }

    #[test]
    fn normalize_context_none_when_same_as_selection() {
        assert_eq!(normalize_context("word", "word", 2000), None);
    }

    #[test]
    fn normalize_context_collapses_whitespace_and_keeps_paragraphs() {
        let raw = "First  para.\n\n\nThis   approach  addresses it.\n\nThird.";
        let got = normalize_context(raw, "addresses", 2000).unwrap();
        assert!(got.contains("This approach addresses it."));
        assert!(got.contains("First para."));
    }

    #[test]
    fn normalize_context_windows_around_selection_when_too_long() {
        let prefix = "x".repeat(3000);
        let suffix = "y".repeat(3000);
        let raw = format!("{prefix} TARGETWORD {suffix}");
        let got = normalize_context(&raw, "TARGETWORD", 200).unwrap();
        assert!(got.contains("TARGETWORD"));
        assert!(got.chars().count() <= 200);
    }
}
