//! Keyboard shortcut hints, shared by the egui and Leptos kits.

use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};

/// Normalizes a keyboard shortcut hint (such as `"ctrl + k"`) into canonical display order
/// (`"Ctrl+Shift+Alt+Meta+<Key>"`).
///
/// ```
/// assert_eq!(spodeian_tokens::normalize_shortcut_hint("shift + cmd+k"), "Shift+Meta+K");
/// ```
///
/// **Stability: Stable** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn normalize_shortcut_hint(hint: &str) -> String {
    let trimmed = hint.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut has_ctrl = false;
    let mut has_shift = false;
    let mut has_alt = false;
    let mut has_meta = false;
    let mut key_part: Option<String> = None;

    for raw_part in trimmed.split('+') {
        let token = raw_part.trim();
        if token.is_empty() {
            continue;
        }
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => has_ctrl = true,
            "shift" => has_shift = true,
            "alt" | "option" => has_alt = true,
            "meta" | "cmd" | "command" | "super" | "win" => has_meta = true,
            "esc" | "escape" => key_part = Some("Esc".to_string()),
            "enter" | "return" => key_part = Some("Enter".to_string()),
            "space" | "spacebar" => key_part = Some("Space".to_string()),
            "del" | "delete" => key_part = Some("Delete".to_string()),
            other => {
                if other.len() == 1 {
                    key_part = Some(other.to_ascii_uppercase());
                } else if let Some(rest) = other.strip_prefix('f')
                    && !rest.is_empty()
                    && rest.chars().all(|c| c.is_ascii_digit())
                {
                    key_part = Some(format!("F{rest}"));
                } else {
                    key_part = Some(token.to_string());
                }
            }
        }
    }

    let mut parts = Vec::with_capacity(5);
    if has_ctrl {
        parts.push("Ctrl".to_string());
    }
    if has_shift {
        parts.push("Shift".to_string());
    }
    if has_alt {
        parts.push("Alt".to_string());
    }
    if has_meta {
        parts.push("Meta".to_string());
    }
    if let Some(key) = key_part {
        parts.push(key);
    }

    parts.join("+")
}

/// The normalized shortcuts bound to more than one command, each with the ids bound to it,
/// from `(command_id, shortcut_hint)` pairs.
///
/// ```
/// let taken = spodeian_tokens::detect_shortcut_conflicts([("save", "ctrl+s"), ("sync", "Ctrl+S")]);
/// assert_eq!(taken[0].0, "Ctrl+S");
/// assert_eq!(taken[0].1, ["save", "sync"]);
/// ```
///
/// **Stability: Stable** · **Contexts: build | browser | worker | native**
#[must_use]
pub fn detect_shortcut_conflicts<'a>(
    bindings: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<(String, Vec<String>)> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, hint) in bindings {
        let normalized = normalize_shortcut_hint(hint);
        if !normalized.is_empty() {
            grouped.entry(normalized).or_default().push(id.to_string());
        }
    }
    grouped
        .into_iter()
        .filter(|(_, ids)| ids.len() > 1)
        .collect()
}
