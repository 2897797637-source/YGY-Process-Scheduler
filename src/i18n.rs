//! Runtime language switching (Simplified Chinese / English).
//! Default preference "system" follows the Windows display language.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

static LANG: AtomicU8 = AtomicU8::new(0); // 0 = 简体中文, 1 = English

#[link(name = "kernel32")]
extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

fn map() -> &'static HashMap<String, String> {
    static MAP: OnceLock<HashMap<String, String>> = OnceLock::new();
    MAP.get_or_init(|| serde_json::from_str::<HashMap<String, String>>(include_str!("../assets/lang_en.json")).unwrap_or_default())
}

/// True when English is the active UI language.
pub fn is_en() -> bool {
    LANG.load(Ordering::Relaxed) == 1
}

/// Short alias used by generated `if crate::i18n::en() { ... } else { ... }` branches.
pub fn en() -> bool {
    is_en()
}

/// Translate a Simplified Chinese source string into the active language.
/// In Chinese mode the source string is returned unchanged.
pub fn tr(zh: &str) -> String {
    if !is_en() {
        return zh.to_string();
    }
    map().get(zh).cloned().unwrap_or_else(|| zh.to_string())
}

/// Windows display language: primary language id 0x04 is Chinese (any region).
pub fn system_prefers_english() -> bool {
    let langid = unsafe { GetUserDefaultUILanguage() };
    (langid & 0x03FF) != 0x04
}

/// Apply a language preference ("system" | "zh" | "en"); returns true when English is active.
pub fn apply_pref(pref: &str) -> bool {
    let en = match pref.trim().to_ascii_lowercase().as_str() {
        "en" | "en-us" | "en-gb" | "english" => true,
        "zh" | "zh-hans" | "chinese" => false,
        _ => system_prefers_english(),
    };
    LANG.store(if en { 1 } else { 0 }, Ordering::Relaxed);
    en
}

/// Normalize a stored preference value to "system" | "zh" | "en".
pub fn normalize_pref(pref: &str) -> &'static str {
    match pref.trim().to_ascii_lowercase().as_str() {
        "en" | "en-us" | "en-gb" | "english" => "en",
        "zh" | "zh-hans" | "chinese" => "zh",
        _ => "system",
    }
}
