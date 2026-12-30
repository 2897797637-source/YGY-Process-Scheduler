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

// ---------------- activity-log translation ----------------

enum Seg {
    Lit(String),
    Ph(String),
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}

fn parse_tpl(s: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut lit = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '{' {
            if !lit.is_empty() {
                out.push(Seg::Lit(std::mem::take(&mut lit)));
            }
            let mut name = String::new();
            let mut closed = false;
            for d in chars.by_ref() {
                if d == '}' {
                    closed = true;
                    break;
                }
                name.push(d);
            }
            if !closed {
                lit.push('{');
                lit.push_str(&name);
                continue;
            }
            let nm = name.split(':').next().unwrap_or("").trim().to_string();
            out.push(Seg::Ph(nm));
        } else {
            lit.push(c);
        }
    }
    if !lit.is_empty() {
        out.push(Seg::Lit(lit));
    }
    out
}

fn is_positional(name: &str) -> bool {
    name.is_empty() || name.chars().all(|c| c.is_ascii_digit())
}

/// Try to match `text` against a Chinese log template and render the English template.
/// Named placeholders (`{name}`, `{ok_count}`) are matched by name so reordered English
/// placeholders still line up; `{}` / `{:X}` placeholders are filled in order.
fn match_template(text: &str, zh: &str, en_tpl: &str) -> Option<String> {
    let segs = parse_tpl(zh);
    let has_ph = segs.iter().any(|s| matches!(s, Seg::Ph(_)));
    if !has_ph {
        return if text == zh { Some(en_tpl.to_string()) } else { None };
    }
    let mut pos = 0usize;
    let mut named: Vec<(String, String)> = Vec::new();
    let mut order: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < segs.len() {
        match &segs[i] {
            Seg::Lit(l) => {
                if l.is_empty() {
                    i += 1;
                    continue;
                }
                let idx = text.get(pos..)?.find(l.as_str())?;
                if i == 0 && idx != 0 {
                    return None;
                }
                pos += idx + l.len();
                i += 1;
            }
            Seg::Ph(name) => {
                let next_lit = segs[i + 1..].iter().find_map(|s| match s {
                    Seg::Lit(l) if !l.is_empty() => Some(l.as_str()),
                    _ => None,
                });
                let val = match next_lit {
                    Some(l) => {
                        let idx = text.get(pos..)?.find(l)?;
                        let v = text[pos..pos + idx].to_string();
                        pos += idx;
                        v
                    }
                    None => {
                        let v = text.get(pos..)?.to_string();
                        pos = text.len();
                        v
                    }
                };
                if !is_positional(name) {
                    named.push((name.clone(), val.clone()));
                }
                order.push(val);
                i += 1;
            }
        }
    }
    if pos != text.len() {
        return None;
    }
    let mut out = String::new();
    let mut ord_idx = 0usize;
    for seg in parse_tpl(en_tpl) {
        match seg {
            Seg::Lit(l) => out.push_str(&l),
            Seg::Ph(name) => {
                let val = if !is_positional(&name) {
                    if let Some((_, v)) = named.iter().find(|(n, _)| *n == name) {
                        v.clone()
                    } else {
                        let v = order.get(ord_idx).cloned().unwrap_or_default();
                        ord_idx += 1;
                        v
                    }
                } else {
                    let v = order.get(ord_idx).cloned().unwrap_or_default();
                    ord_idx += 1;
                    v
                };
                out.push_str(&tr_log_with(&val, true));
            }
        }
    }
    Some(out)
}

/// Translate a stored activity-log entry for display in the active language.
/// Chinese mode returns the text unchanged; English mode translates legacy Chinese entries
/// (exact dictionary hits first, then the parameterised templates in `log_i18n`).
pub fn tr_log(text: &str) -> String {
    tr_log_with(text, is_en())
}

pub fn tr_log_with(text: &str, en: bool) -> String {
    if !en || !has_cjk(text) {
        return text.to_string();
    }
    if let Some(v) = map().get(text) {
        return v.clone();
    }
    for (zh, en_tpl) in crate::log_i18n::LOG_PAIRS {
        if let Some(out) = match_template(text, zh, en_tpl) {
            return out;
        }
    }
    text.to_string()
}

#[cfg(test)]
mod log_tests {
    use super::*;

    #[test]
    fn translates_legacy_chinese_log_entries_to_english() {
        // Exact dictionary entries (static tr() logs)
        assert_eq!(tr_log_with("主窗口已关闭，后台仍在托盘运行。", true), "Main window closed; still running in the tray.");
        assert_eq!(tr_log_with("退出并恢复：已还原本会话调整。", true), "Quit & Restore: session adjustments reverted.");
        assert_eq!(tr_log_with("已切换界面语言。", true), "Interface language switched.");
        // Game Boost entries (engine.rs) with parameters
        assert_eq!(
            tr_log_with("Game Boost：识别到游戏 DeltaForceClient-Win64-Shipping.exe", true),
            "Game Boost: game recognized: DeltaForceClient-Win64-Shipping.exe"
        );
        assert_eq!(
            tr_log_with("Game Boost：程序退出，已恢复游戏会话影响。", true),
            "Game Boost: Application exit; game-session effects restored."
        );
        assert_eq!(
            tr_log_with("Game Boost：检测到游戏 TestGame.exe，已自动开启。", true),
            "Game Boost: detected game TestGame.exe, started automatically."
        );
        // Rule / scheduler entries
        assert_eq!(
            tr_log_with("已更新规则：D://WeGameApps//rail_apps//DeltaForce(2001918)//DeltaForce//Binaries//Win64//DeltaForceClient-Win64-Shipping.exe（always）", true),
            "Rule updated: D://WeGameApps//rail_apps//DeltaForce(2001918)//DeltaForce//Binaries//Win64//DeltaForceClient-Win64-Shipping.exe (always)"
        );
        assert_eq!(tr_log_with("调度已暂停，已恢复 1 项进程设置。", true), "Scheduling paused; restored 1 process setting(s).");
        assert_eq!(
            tr_log_with("规则匹配：DeltaForceClient-Win64-Shipping.exe ← D://x//y.exe", true),
            "Rule matched: DeltaForceClient-Win64-Shipping.exe ← D://x//y.exe"
        );
        // Reordered named placeholders: zh {name} then {ok_count}, en {ok_count} then {name}
        assert_eq!(
            tr_log_with("直接进程控制：已调整 game.exe 的 4 项设置", true),
            "Direct process control: adjusted 4 setting(s) for game.exe"
        );
        // Recursive parameter translation (tweak label + state)
        assert_eq!(tr_log_with("系统微调：已启用 HAGS", true), "System tweak: Enabled HAGS");
        // Already-English and unknown text is left untouched
        assert_eq!(tr_log_with("Interface language switched.", true), "Interface language switched.");
        assert_eq!(tr_log_with("Something unknown", true), "Something unknown");
        // Chinese mode never rewrites
        assert_eq!(tr_log_with("主窗口已关闭，后台仍在托盘运行。", false), "主窗口已关闭，后台仍在托盘运行。");
    }
}
