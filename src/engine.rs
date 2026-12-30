//! Rule matching, the persistent-rule scheduler engine, Game Boost and power plans.
#![allow(dead_code)]

use crate::store::{self, Mask, Settings};
use crate::winapi::{self, CpuCore, FieldValue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

pub const PRIORITIES: [(&str, i64); 5] = [("idle", 0x40), ("below", 0x4000), ("normal", 0x20), ("above", 0x8000), ("high", 0x80)];
pub const SCOPES: [(&str, &str); 3] = [("always", "始终"), ("foreground", "前台"), ("background", "后台")];
pub const CPU_KINDS: [(&str, &str); 7] = [
    ("keep", "不改"),
    ("windows", "Windows 默认"),
    ("performance", "最高性能等级"),
    ("efficiency", "最低性能等级"),
    ("cache", "缓存域"),
    ("logical", "逻辑 CPU"),
    ("mask", "命名核心掩码"),
];
pub const MEMORY_PRIORITIES: [(&str, &str); 6] = [("keep", "不改"), ("very-low", "很低"), ("low", "低"), ("medium", "中等"), ("below", "低于正常"), ("normal", "正常")];
pub const IO_PRIORITIES: [(&str, &str); 5] = [("keep", "不改"), ("very-low", "很低"), ("low", "低"), ("normal", "正常"), ("high", "高")];
pub const EFFICIENCY_MODES: [(&str, &str); 4] = [("keep", "不改"), ("system", "系统管理"), ("on", "节能 (EcoQoS)"), ("off", "关闭节能")];
pub const ASSIGNMENTS: [(&str, &str); 2] = [("sets", "CPU Sets（软）"), ("affinity", "亲和性掩码（硬）")];

pub fn priority_value(key: &str) -> Option<i64> {
    PRIORITIES.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}
pub fn priority_key(value: i64) -> &'static str {
    match value {
        0x40 => "idle",
        0x4000 => "below",
        0x20 => "normal",
        0x8000 => "above",
        0x80 => "high",
        _ => "keep",
    }
}
pub fn priority_label(value: i64) -> String {
    match value {
        0x40 => crate::i18n::tr("空闲"),
        0x4000 => crate::i18n::tr("低于正常"),
        0x20 => crate::i18n::tr("正常"),
        0x8000 => crate::i18n::tr("高于正常"),
        0x80 => crate::i18n::tr("高"),
        _ => crate::i18n::tr("其他"),
    }
}

fn d_scope() -> String {
    "always".into()
}
fn d_keep() -> String {
    "keep".into()
}
fn d_true() -> bool {
    true
}
fn d_sets() -> String {
    "sets".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub target: String,
    #[serde(default = "d_scope")]
    pub scope: String,
    #[serde(default = "d_keep")]
    pub priority: String,
    #[serde(default = "d_keep")]
    pub cpu: String,
    #[serde(default)]
    pub selection: String,
    /// Legacy flag kept only for rules.json compatibility. A saved rule is
    /// permanently active until deleted: loading and saving force this to true
    /// and rule matching ignores it.
    #[serde(default = "d_true")]
    pub enabled: bool,
    #[serde(default = "d_keep")]
    pub memory_priority: String,
    #[serde(default = "d_keep")]
    pub io_priority: String,
    #[serde(default = "d_keep")]
    pub efficiency: String,
    #[serde(default = "d_sets")]
    pub assignment: String,
    #[serde(default)]
    pub pattern: bool,
    #[serde(default)]
    pub prevent_sleep: bool,
}

impl Rule {
    pub fn new_default() -> Rule {
        Rule {
            target: String::new(),
            scope: "always".into(),
            priority: "keep".into(),
            cpu: "keep".into(),
            selection: String::new(),
            enabled: true,
            memory_priority: "keep".into(),
            io_priority: "keep".into(),
            efficiency: "keep".into(),
            assignment: "sets".into(),
            pattern: false,
            prevent_sleep: false,
        }
    }
    pub fn has_action(&self) -> bool {
        self.priority != "keep"
            || self.cpu != "keep"
            || self.memory_priority != "keep"
            || self.io_priority != "keep"
            || self.efficiency != "keep"
            || self.prevent_sleep
    }
}

pub fn load_rules() -> (Vec<Rule>, Option<String>) {
    let Some(doc) = store::read_json(&store::rules_path()) else {
        return (Vec::new(), None);
    };
    if doc.get("version").and_then(|v| v.as_i64()) != Some(1) {
        return (Vec::new(), Some(crate::i18n::tr("配置格式错误或版本不受支持").to_string()));
    }
    let Some(arr) = doc.get("rules").and_then(|v| v.as_array()) else {
        return (Vec::new(), Some(crate::i18n::tr("配置格式错误或版本不受支持").to_string()));
    };
    let mut rules = Vec::new();
    for item in arr {
        match serde_json::from_value::<Rule>(item.clone()) {
            // Rules are always active once saved; legacy "enabled": false entries
            // from older versions are re-enabled on load.
            Ok(mut r) => {
                r.enabled = true;
                rules.push(r);
            }
            Err(e) => return (Vec::new(), Some((if crate::i18n::en() { format!("Rule field error: {e}") } else { format!("规则字段错误：{e}") }))),
        }
    }
    (rules, None)
}

pub fn validate_rule(r: &Rule) -> Result<(), String> {
    let t = r.target.as_str();
    if t.is_empty() || t != t.trim() || t.len() > 32767 {
        return Err(crate::i18n::tr("请输入可执行文件名或完整路径").to_string());
    }
    if t.contains('"') || t.contains('\r') || t.contains('\n') || t.contains('\0') {
        return Err(crate::i18n::tr("目标包含非法字符").to_string());
    }
    if r.pattern {
        let low = t.to_lowercase();
        if !(low.ends_with(".exe") || low.ends_with(".ex?") || low.ends_with(".e?e") || low.ends_with(".*")) {
            return Err(crate::i18n::tr("路径模式必须以 .exe 或通配扩展结尾").to_string());
        }
    } else if !t.to_lowercase().ends_with(".exe") || t.contains('*') || t.contains('?') {
        return Err(crate::i18n::tr("只接受精确的 .exe 文件名或路径，不接受通配符").to_string());
    }
    if !SCOPES.iter().any(|(k, _)| *k == r.scope) {
        return Err(crate::i18n::tr("规则时机无效").to_string());
    }
    if r.priority != "keep" && priority_value(&r.priority).is_none() {
        return Err(crate::i18n::tr("优先级无效").to_string());
    }
    if !CPU_KINDS.iter().any(|(k, _)| *k == r.cpu) {
        return Err(crate::i18n::tr("CPU 策略无效").to_string());
    }
    if !MEMORY_PRIORITIES.iter().any(|(k, _)| *k == r.memory_priority) {
        return Err(crate::i18n::tr("内存优先级无效").to_string());
    }
    if !IO_PRIORITIES.iter().any(|(k, _)| *k == r.io_priority) {
        return Err(crate::i18n::tr("I/O 优先级无效").to_string());
    }
    if !EFFICIENCY_MODES.iter().any(|(k, _)| *k == r.efficiency) {
        return Err(crate::i18n::tr("效率模式无效").to_string());
    }
    if !ASSIGNMENTS.iter().any(|(k, _)| *k == r.assignment) {
        return Err(crate::i18n::tr("CPU 分配模式无效").to_string());
    }
    if r.cpu == "mask" && r.selection.trim().is_empty() {
        return Err(crate::i18n::tr("请选择一个命名核心掩码").to_string());
    }
    if r.cpu == "logical" && r.selection.trim().is_empty() {
        return Err(crate::i18n::tr("请填写逻辑 CPU，如 G0:0,G0:1").to_string());
    }
    if !r.has_action() {
        return Err(crate::i18n::tr("规则至少应修改一项设置").to_string());
    }
    Ok(())
}

pub fn save_rules(rules: &[Rule]) -> Result<(), String> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for r in rules {
        validate_rule(r)?;
        let key = (target_key(&r.target), r.scope.clone());
        if !seen.insert(key) {
            return Err(if crate::i18n::en() { format!("Duplicate rule for the same target and timing: {}", r.target) } else { format!("同一目标和时机有重复规则：{}", r.target) });
        }
    }
    let rows: Vec<Value> = rules
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r.enabled = true;
            serde_json::to_value(&r).unwrap_or(Value::Null)
        })
        .collect();
    store::write_json(&store::rules_path(), &json!({"version": 1, "rules": rows}))
}

pub fn target_key(target: &str) -> String {
    target.replace('/', "\\").to_lowercase()
}

fn absolute_exe(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') && path.to_lowercase().ends_with(".exe")
}

fn fnmatch(text: &str, pattern: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pattern.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = pi;
            mark = ti;
            pi += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn rule_matches_target(rule: &Rule, name: &str, path: &str) -> bool {
    if rule.pattern {
        let target = rule.target.replace('/', "\\").to_lowercase();
        if target.contains('\\') {
            fnmatch(&path.replace('/', "\\").to_lowercase(), &target)
        } else {
            fnmatch(&name.to_lowercase(), &target)
        }
    } else if absolute_exe(&rule.target) {
        target_key(&rule.target) == target_key(path)
    } else {
        rule.target.to_lowercase() == name.to_lowercase()
    }
}

/// Index of the best matching rule: exact beats pattern, full path beats file name, always beats scoped.
pub fn choose_rule(rules: &[Rule], pid: u32, name: &str, path: &str, foreground: u32) -> Option<usize> {
    let mut best: Option<(usize, (u8, u8, u8))> = None;
    for (i, r) in rules.iter().enumerate() {
        let scope_ok = if r.scope == "always" {
            true
        } else if foreground == 0 {
            false
        } else if r.scope == "foreground" {
            pid == foreground
        } else {
            pid != foreground
        };
        if !scope_ok || !rule_matches_target(r, name, path) {
            continue;
        }
        let score = (
            if r.pattern { 0 } else { 1 },
            if absolute_exe(&r.target) { 1 } else { 0 },
            if r.scope != "always" { 1 } else { 0 },
        );
        match &best {
            Some((_, s)) if *s >= score => {}
            _ => best = Some((i, score)),
        }
    }
    best.map(|(i, _)| i)
}

// ---------------- values shared by engine and Game Boost ----------------

#[derive(Clone, Debug)]
pub enum Val {
    Int(i64),
    Ids(Vec<u32>),
}

impl Val {
    pub fn to_field(&self) -> FieldValue {
        match self {
            Val::Int(v) => FieldValue::Int(*v),
            Val::Ids(v) => FieldValue::Ids(v.clone()),
        }
    }
    pub fn same(&self, f: &FieldValue) -> bool {
        match (self, f) {
            (Val::Int(a), FieldValue::Int(b)) => a == b,
            (Val::Ids(a), FieldValue::Ids(b)) => a == b,
            _ => false,
        }
    }
}

pub fn val_from_field(f: &FieldValue) -> Val {
    match f {
        FieldValue::Int(v) => Val::Int(*v),
        FieldValue::Ids(v) => Val::Ids(v.clone()),
    }
}

pub fn field_label(field: &str) -> String {
    match field {
        "priority" => crate::i18n::tr("优先级"),
        "memory_priority" => crate::i18n::tr("内存优先级"),
        "io_priority" => crate::i18n::tr("I/O 优先级"),
        "efficiency" => crate::i18n::tr("效率模式"),
        "cpu" => "CPU Sets".to_string(),
        "affinity" => crate::i18n::tr("亲和性"),
        _ => crate::i18n::tr("设置"),
    }
}

#[derive(Clone)]
pub struct ProcRow {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub birth: u64,
    pub cpu: f32,
    pub memory_mb: f64,
    pub private_mb: f64,
    pub priority: i64,
    pub efficiency: i64,
    pub threads: u32,
    pub editable: bool,
}

#[derive(Clone)]
struct Record {
    pid: u32,
    birth: u64,
    field: String,
    original: Val,
    applied: Val,
    name: String,
}

// ---------------- CPU resolution ----------------

pub enum CpuChoice {
    Sets(Vec<u32>),
    Affinity(i64),
}

pub fn resolve_cpu(cores: &[CpuCore], rule: &Rule, masks: &[Mask]) -> Option<CpuChoice> {
    let kind = rule.cpu.as_str();
    if kind == "keep" {
        return None;
    }
    if kind == "windows" {
        return Some(CpuChoice::Sets(Vec::new()));
    }
    let items: Vec<&CpuCore> = cores.iter().filter(|c| c.available()).collect();
    if items.is_empty() {
        return None;
    }
    let picked: Vec<&CpuCore> = match kind {
        "performance" | "efficiency" => {
            let levels: HashSet<u8> = items.iter().map(|c| c.efficiency).collect();
            if levels.len() < 2 {
                return None;
            }
            let level = if kind == "performance" {
                *levels.iter().max().unwrap()
            } else {
                *levels.iter().min().unwrap()
            };
            items.iter().filter(|c| c.efficiency == level).cloned().collect()
        }
        "cache" => {
            let want = rule.selection.trim().to_uppercase();
            items.iter().filter(|c| c.cache_token() == want).cloned().collect()
        }
        "logical" | "mask" => {
            let want: HashSet<String> = if kind == "logical" {
                rule.selection.split(',').map(|s| s.trim().to_uppercase()).filter(|s| !s.is_empty()).collect()
            } else {
                match masks.iter().find(|m| m.name.eq_ignore_ascii_case(rule.selection.trim()) || m.id == rule.selection.trim()) {
                    Some(m) if m.is_enabled => m.tokens.iter().map(|t| t.to_uppercase()).collect(),
                    _ => return None,
                }
            };
            if want.is_empty() {
                return None;
            }
            items.iter().filter(|c| want.contains(&c.token())).cloned().collect()
        }
        _ => return None,
    };
    if picked.is_empty() {
        return None;
    }
    let mut ids: Vec<u32> = picked.iter().map(|c| c.id).collect();
    ids.sort_unstable();
    ids.dedup();
    if rule.assignment == "affinity" && ids.iter().all(|id| *id < 64) {
        let mut mask: i64 = 0;
        for id in &ids {
            mask |= 1i64 << *id;
        }
        if mask > 0 {
            return Some(CpuChoice::Affinity(mask));
        }
    }
    Some(CpuChoice::Sets(ids))
}

pub fn resolve_tokens(cores: &[CpuCore], tokens: &[String]) -> Vec<u32> {
    let mut ids: Vec<u32> = cores
        .iter()
        .filter(|c| c.available() && tokens.iter().any(|t| t.eq_ignore_ascii_case(&c.token())))
        .map(|c| c.id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

// ---------------- scheduler engine ----------------

pub struct Engine {
    records: HashMap<(u32, u64, String), Record>,
    logged: HashSet<(u32, u64, String)>,
    pub matched: usize,
    /// True while a running rule with `prevent_sleep` matches a live process.
    pub sleep_keep: bool,
}

impl Engine {
    pub fn new() -> Engine {
        Engine { records: HashMap::new(), logged: HashSet::new(), matched: 0, sleep_keep: false }
    }

    pub fn tracked(&self) -> usize {
        self.records.len()
    }

    pub fn tick(
        &mut self,
        rows: &[ProcRow],
        foreground: u32,
        rules: &[Rule],
        cores: &[CpuCore],
        masks: &[Mask],
        running: bool,
        log: &mut dyn FnMut(&str, &str),
    ) {
        if !running {
            self.restore_all(log);
            self.matched = 0;
            self.sleep_keep = false;
            self.logged.clear();
            return;
        }
        self.sleep_keep = false;
        let alive: HashSet<(u32, u64)> = rows.iter().map(|r| (r.pid, r.birth)).collect();
        self.logged.retain(|(p, b, _)| alive.contains(&(*p, *b)));
        let mut desired: HashMap<(u32, u64, String), (Val, String, String)> = HashMap::new();
        self.matched = 0;
        for row in rows.iter().filter(|r| r.editable) {
            let Some(idx) = choose_rule(rules, row.pid, &row.name, &row.path, foreground) else {
                continue;
            };
            let rule = &rules[idx];
            self.matched += 1;
            if rule.prevent_sleep {
                self.sleep_keep = true;
            }
            let mut want: Vec<(String, Val)> = Vec::new();
            if let Some(v) = priority_value(&rule.priority) {
                want.push(("priority".into(), Val::Int(v)));
            }
            let mem = match rule.memory_priority.as_str() {
                "very-low" => 1,
                "low" => 2,
                "medium" => 3,
                "below" => 4,
                "normal" => 5,
                _ => 0,
            };
            if mem > 0 {
                want.push(("memory_priority".into(), Val::Int(mem)));
            }
            let io = match rule.io_priority.as_str() {
                "very-low" => Some(0),
                "low" => Some(1),
                "normal" => Some(2),
                "high" => Some(3),
                _ => None,
            };
            if let Some(v) = io {
                want.push(("io_priority".into(), Val::Int(v)));
            }
            let eff = match rule.efficiency.as_str() {
                "system" => Some(0),
                "on" => Some(1),
                "off" => Some(2),
                _ => None,
            };
            if let Some(v) = eff {
                want.push(("efficiency".into(), Val::Int(v)));
            }
            if let Some(choice) = resolve_cpu(cores, rule, masks) {
                match choice {
                    CpuChoice::Sets(ids) => want.push(("cpu".into(), Val::Ids(ids))),
                    CpuChoice::Affinity(mask) => want.push(("affinity".into(), Val::Int(mask))),
                }
            }
            for (field, val) in want {
                let key = (row.pid, row.birth, field);
                let fresh = !desired.contains_key(&key);
                desired.insert(key, (val, row.name.clone(), rule.target.clone()));
                let log_key = (row.pid, row.birth, rule.target.clone());
                if fresh && self.logged.insert(log_key) {
                    log(&if crate::i18n::en() { format!("Rule matched: {} ← {}", row.name, rule.target) } else { format!("规则匹配：{} ← {}", row.name, rule.target) }, "info");
                }
            }
        }

        // apply / update wanted fields
        let keys: Vec<(u32, u64, String)> = desired.keys().cloned().collect();
        for key in keys {
            let (wanted, name, _target) = desired.get(&key).cloned().unwrap();
            let (pid, birth, ref field) = key;
            let wanted_fv = wanted.to_field();
            let existing = self.records.get(&key).cloned();
            let current = match winapi::read_current(pid, birth, field) {
                Ok(v) => v,
                Err(_) => {
                    self.records.remove(&key);
                    continue;
                }
            };
            match existing {
                Some(rec) => {
                    if rec.applied.same(&current) {
                        if !rec.applied.same(&wanted_fv) {
                            match winapi::replace_field(pid, birth, field, &current, &wanted_fv) {
                                Ok(true) => {
                                    if let Some(r) = self.records.get_mut(&key) {
                                        r.applied = wanted;
                                    }
                                }
                                Ok(false) => {}
                                Err(e) => log(&if crate::i18n::en() { format!("Rule apply failed: {} {}: {}", name, field_label(field), e) } else { format!("规则应用失败：{} {}：{}", name, field_label(field), e) }, "warning"),
                            }
                        }
                    } else {
                        // changed outside YGY: re-anchor original to the current value
                        match winapi::replace_field(pid, birth, field, &current, &wanted_fv) {
                            Ok(true) => {
                                if let Some(r) = self.records.get_mut(&key) {
                                    r.original = val_from_field(&current);
                                    r.applied = wanted;
                                }
                            }
                            _ => {
                                self.records.remove(&key);
                            }
                        }
                    }
                }
                None => {
                    if current != wanted_fv {
                        match winapi::replace_field(pid, birth, field, &current, &wanted_fv) {
                            Ok(true) => {
                                self.records.insert(
                                    key.clone(),
                                    Record { pid, birth, field: field.clone(), original: val_from_field(&current), applied: wanted, name },
                                );
                            }
                            Ok(false) => {}
                            Err(e) => log(&if crate::i18n::en() { format!("Rule apply failed: {} {}: {}", name, field_label(field), e) } else { format!("规则应用失败：{} {}：{}", name, field_label(field), e) }, "warning"),
                        }
                    }
                }
            }
        }

        // restore fields that no longer have a matching rule
        let stale: Vec<(u32, u64, String)> = self.records.keys().filter(|k| !desired.contains_key(*k)).cloned().collect();
        for key in stale {
            self.restore_record(&key);
        }
    }

    fn restore_record(&mut self, key: &(u32, u64, String)) {
        let Some(rec) = self.records.get(key).cloned() else {
            return;
        };
        if let Ok(current) = winapi::read_current(rec.pid, rec.birth, &rec.field) {
            if rec.applied.same(&current) {
                let original = rec.original.to_field();
                let _ = winapi::replace_field(rec.pid, rec.birth, &rec.field, &current, &original);
            }
        }
        self.records.remove(key);
    }

    pub fn restore_all(&mut self, log: &mut dyn FnMut(&str, &str)) {
        let keys: Vec<(u32, u64, String)> = self.records.keys().cloned().collect();
        if keys.is_empty() {
            return;
        }
        let count = keys.len();
        for key in keys {
            self.restore_record(&key);
        }
        log(&(if crate::i18n::en() { format!("Scheduling paused; restored {count} process setting(s).") } else { format!("调度已暂停，已恢复 {count} 项进程设置。") }), "info");
    }
}

// ---------------- Game Boost ----------------

const DEFAULT_ISOLATION_EXTRA: [&str; 17] = [
    "Widgets", "WidgetService", "PhoneExperienceHost", "Spotify", "vlc", "WINWORD", "EXCEL", "POWERPNT", "OUTLOOK", "olk", "ONENOTE",
    "Acrobat", "AcroRd32", "Code", "devenv", "Notion", "Obsidian",
];
/// Well-known platform install directories (lowercase, backslash separated).
const GAME_PATH_FRAGMENTS: [&str; 18] = [
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\xboxgames\\",
    "\\gog games\\",
    "\\gog galaxy\\games\\",
    "\\ea games\\",
    "\\ubisoft game launcher\\games\\",
    "\\riot games\\",
    "\\battle.net\\",
    "\\blizzard entertainment\\",
    "\\wegameapps\\",
    "\\tencent games\\",
    "\\amazon games\\",
    "\\rockstar games\\",
    "\\bethesda.net launcher\\games\\",
    "\\paradox interactive\\games\\",
    "\\itch games\\",
    "\\games\\",
];
/// Executable name suffixes that are almost always shipped game binaries (Unreal "Shipping" builds).
const GAME_NAME_FRAGMENTS: [&str; 3] = ["-win64-shipping", "-win32-shipping", "-shipping"];
/// Launchers, updaters, crash reporters, anti-cheat and helper processes that live inside game folders.
const NON_GAME_FRAGMENTS: [&str; 49] = [
    "launcher", "update", "crash", "report", "setup", "install", "unins", "redist", "prereq",
    "easyanticheat", "battleye", "beservice", "vanguard", "riotclient", "helper", "overlay",
    "bootstrap", "cefsharp", "service", "repair", "patcher", "webhelper", "subprocess", "cef",
    "dxsetup", "vcredist", "oalinst", "eac_", "start_protected_game", "steamerrorreporter",
    "steamwebhelper", "gameoverlayui", "galaxyclient", "epicgameslauncher", "ubisoftconnect",
    "upc", "battle.net", "wegame", "txgameassistant", "tencentdl", "riotclientservices",
    "riotclientux", "unrealcefsubprocess", "crashpad", "handler", "editor", "steamworks",
    "steamvr", "unityplayer",
];
const ABOVE_NORMAL: i64 = 0x8000;

pub fn normalize_exe(value: &str) -> String {
    let base = value.trim().rsplit(['\\', '/']).next().unwrap_or("");
    let low = base.to_lowercase();
    low.strip_suffix(".exe").unwrap_or(&low).to_string()
}

fn matches_entries(entries: &[String], normalized: &str, path: &str) -> bool {
    entries.iter().any(|e| {
        let e = e.trim();
        if e.is_empty() {
            return false;
        }
        if e.contains('\\') {
            e.to_lowercase() == path.trim().to_lowercase()
        } else {
            normalize_exe(e) == normalized.to_lowercase()
        }
    })
}

struct GameIndex {
    built_at: Instant,
    roots: Vec<String>,
}

impl GameIndex {
    fn matches(&self, low_path: &str) -> bool {
        self.roots.iter().any(|r| {
            low_path.len() > r.len() && low_path.starts_with(r.as_str()) && low_path.as_bytes()[r.len()] == b'\\'
        })
    }
}

static GAME_INDEX: OnceLock<Mutex<GameIndex>> = OnceLock::new();
static MARKER_CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();

fn norm_root(p: &str) -> Option<String> {
    let mut s = p.trim().trim_matches('"').replace('/', "\\").to_lowercase();
    while s.ends_with('\\') {
        s.pop();
    }
    if s.len() < 6 || !s.contains(":\\") {
        return None;
    }
    const GENERIC: [&str; 6] = ["c:\\program files", "c:\\program files (x86)", "c:\\windows", "c:\\users", "c:\\programdata", "c:\\"];
    if GENERIC.iter().any(|g| s == *g) {
        return None;
    }
    Some(s)
}

fn second_quoted(line: &str) -> Option<String> {
    let mut parts = line.split('"');
    parts.next();
    parts.next()?;
    let v = parts.next()?;
    let v = v.trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

fn acf_installdir(text: &str) -> Option<String> {
    for line in text.lines() {
        let t = line.trim();
        if t.to_lowercase().starts_with("\"installdir\"") {
            return second_quoted(t);
        }
    }
    None
}

fn steam_roots(out: &mut Vec<String>) {
    let mut steam_dirs: Vec<String> = Vec::new();
    for (root, sub) in [
        (winreg::enums::HKEY_CURRENT_USER, r"Software\Valve\Steam"),
        (winreg::enums::HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam"),
        (winreg::enums::HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam"),
    ] {
        if let Ok(key) = winreg::RegKey::predef(root).open_subkey(sub) {
            if let Ok(p) = key.get_value::<String, _>("SteamPath").or_else(|_| key.get_value::<String, _>("InstallPath")) {
                if !p.is_empty() {
                    steam_dirs.push(p);
                }
            }
        }
    }
    for sd in steam_dirs {
        let base = std::path::PathBuf::from(sd.replace('/', "\\"));
        let mut libs: Vec<std::path::PathBuf> = vec![base.clone()];
        let vdf = base.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            for line in text.lines() {
                let t = line.trim();
                let low = t.to_lowercase();
                let looks_lib = low.starts_with("\"path\"")
                    || t.starts_with('"') && t.split('"').nth(1).map(|k| k.chars().all(|c| c.is_ascii_digit()) && !k.is_empty()).unwrap_or(false);
                if looks_lib {
                    if let Some(v) = second_quoted(t) {
                        let v = v.replace("\\\\", "\\");
                        if v.len() > 2 && (v.contains(":\\") || v.contains(":/")) {
                            libs.push(std::path::PathBuf::from(v));
                        }
                    }
                }
            }
        }
        for lib in libs {
            let apps = lib.join("steamapps");
            let common = apps.join("common");
            let mut any_manifest = false;
            if let Ok(rd) = std::fs::read_dir(&apps) {
                for e in rd.flatten() {
                    let fname = e.file_name().to_string_lossy().to_lowercase();
                    if fname.starts_with("appmanifest_") && fname.ends_with(".acf") {
                        if let Ok(text) = std::fs::read_to_string(e.path()) {
                            if let Some(dir) = acf_installdir(&text) {
                                out.push(common.join(dir).to_string_lossy().to_string());
                                any_manifest = true;
                            }
                        }
                    }
                }
            }
            if !any_manifest && common.is_dir() {
                out.push(common.to_string_lossy().to_string());
            }
        }
    }
}

fn epic_roots(out: &mut Vec<String>) {
    let pd = std::env::var("ProgramData").unwrap_or_else(|_| r"C:\ProgramData".to_string());
    let dir = std::path::PathBuf::from(pd).join("Epic").join("EpicGamesLauncher").join("Data").join("Manifests");
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().to_lowercase().ends_with(".item") {
                if let Some(doc) = store::read_json(&e.path()) {
                    if let Some(loc) = doc.get("InstallLocation").and_then(|v| v.as_str()) {
                        if !loc.is_empty() {
                            out.push(loc.to_string());
                        }
                    }
                }
            }
        }
    }
}

fn enum_reg_roots(out: &mut Vec<String>, root: winreg::HKEY, subs: &[&str], value: &str) {
    for sub in subs {
        if let Ok(key) = winreg::RegKey::predef(root).open_subkey(sub) {
            for name in key.enum_keys().flatten() {
                if let Ok(k) = key.open_subkey(&name) {
                    if let Ok(p) = k.get_value::<String, _>(value) {
                        if !p.is_empty() {
                            out.push(p);
                        }
                    }
                }
            }
        }
    }
}

fn gog_roots(out: &mut Vec<String>) {
    for root in [winreg::enums::HKEY_LOCAL_MACHINE, winreg::enums::HKEY_CURRENT_USER] {
        enum_reg_roots(out, root, &[r"SOFTWARE\WOW6432Node\GOG.com\Games", r"SOFTWARE\GOG.com\Games"], "path");
    }
}

fn ubisoft_roots(out: &mut Vec<String>) {
    enum_reg_roots(out, winreg::enums::HKEY_LOCAL_MACHINE, &[r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs", r"SOFTWARE\Ubisoft\Launcher\Installs"], "InstallDir");
}

fn ea_roots(out: &mut Vec<String>) {
    enum_reg_roots(out, winreg::enums::HKEY_LOCAL_MACHINE, &[r"SOFTWARE\WOW6432Node\EA Games", r"SOFTWARE\EA Games"], "Install Dir");
}

fn blizzard_roots(out: &mut Vec<String>) {
    enum_reg_roots(out, winreg::enums::HKEY_LOCAL_MACHINE, &[r"SOFTWARE\WOW6432Node\Blizzard Entertainment", r"SOFTWARE\Blizzard Entertainment"], "InstallPath");
}

fn build_game_index() -> GameIndex {
    let mut raw: Vec<String> = Vec::new();
    steam_roots(&mut raw);
    epic_roots(&mut raw);
    gog_roots(&mut raw);
    ubisoft_roots(&mut raw);
    ea_roots(&mut raw);
    blizzard_roots(&mut raw);
    let mut roots: Vec<String> = raw.iter().filter_map(|p| norm_root(p)).collect();
    roots.sort();
    roots.dedup();
    GameIndex { built_at: Instant::now(), roots }
}

fn installed_game_match(low_path: &str) -> bool {
    let slot = GAME_INDEX.get_or_init(|| Mutex::new(build_game_index()));
    let mut guard = match slot.lock() {
        Ok(g) => g,
        Err(poison) => poison.into_inner(),
    };
    if guard.built_at.elapsed().as_secs() >= 120 {
        *guard = build_game_index();
    }
    guard.matches(low_path)
}

fn detect_engine_marker(low_path: &str) -> bool {
    let p = std::path::Path::new(low_path);
    let Some(dir) = p.parent() else {
        return false;
    };
    // Unity: UnityPlayer.dll next to the game executable.
    if dir.join("UnityPlayer.dll").exists() {
        return true;
    }
    // GameMaker: data.win next to the executable.
    if dir.join("data.win").exists() {
        return true;
    }
    // Godot: <exe>.pck or any .pck pack next to the executable.
    if let Some(stem) = p.file_stem() {
        let mut n = stem.to_os_string();
        n.push(".pck");
        if dir.join(&n).exists() {
            return true;
        }
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().to_lowercase().ends_with(".pck") {
                return true;
            }
        }
    }
    // Unreal: <Game>\Binaries\Win64\Game.exe with <Game>\Content\Paks or <Game>\Content\Paks.
    if let Some(parent) = dir.parent() {
        if parent.join("Content").join("Paks").is_dir() {
            return true;
        }
        if let Some(game_root) = parent.parent() {
            if game_root.join("Content").join("Paks").is_dir() {
                return true;
            }
        }
    }
    false
}

fn has_engine_marker(low_path: &str) -> bool {
    let cache = MARKER_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(c) = cache.lock() {
        if let Some(v) = c.get(low_path) {
            return *v;
        }
    }
    let found = detect_engine_marker(low_path);
    if let Ok(mut c) = cache.lock() {
        if c.len() > 512 {
            c.clear();
        }
        c.insert(low_path.to_string(), found);
    }
    found
}

pub fn is_game(name: &str, path: &str, manual: &[String], excluded: &[String]) -> bool {
    let normalized = normalize_exe(name);
    if normalized.is_empty() {
        return false;
    }
    if matches_entries(excluded, &normalized, path) {
        return false;
    }
    if matches_entries(manual, &normalized, path) {
        return true;
    }
    if path.is_empty() {
        return false;
    }
    let low_path = path.to_lowercase().replace('/', "\\");
    let low_name = normalized.to_lowercase();
    if NON_GAME_FRAGMENTS.iter().any(|f| low_name.contains(f)) {
        return false;
    }
    if GAME_PATH_FRAGMENTS.iter().any(|f| low_path.contains(f)) {
        return true;
    }
    if GAME_NAME_FRAGMENTS.iter().any(|f| low_name.ends_with(f)) {
        return true;
    }
    if installed_game_match(&low_path) {
        return true;
    }
    has_engine_marker(&low_path)
}

pub fn is_listed_background(name: &str, path: &str, mode: &str, user_background: &[String]) -> bool {
    let normalized = normalize_exe(name);
    if normalized.is_empty() {
        return false;
    }
    if matches_entries(user_background, &normalized, path) {
        return true;
    }
    mode == "Isolation" && DEFAULT_ISOLATION_EXTRA.iter().any(|x| normalize_exe(x) == normalized.to_lowercase())
}

fn is_anticheat(name: &str) -> bool {
    let low = name.to_lowercase();
    ["easyanticheat", "battleye", "vanguard", "riotclient", "beservice"].iter().any(|f| low.contains(f))
}

pub fn cpu_brand() -> String {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    hklm.open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .and_then(|k| k.get_value::<String, _>("ProcessorNameString"))
        .unwrap_or_default()
}

struct Decision {
    kind: String,
    game: Option<Vec<u32>>,
    background: Vec<u32>,
    reason: String,
    partitioned: bool,
}

fn compute_decision(cores: &[CpuCore], brand: &str, mode: &str) -> Decision {
    let available: Vec<&CpuCore> = cores.iter().filter(|c| c.available()).collect();
    if available.is_empty() {
        return Decision { kind: "Unavailable".into(), game: None, background: Vec::new(), reason: crate::i18n::tr("没有可用 CPU Sets").into(), partitioned: false };
    }
    let levels: HashSet<u8> = available.iter().map(|c| c.efficiency).collect();
    if levels.len() >= 2 {
        let max = *levels.iter().max().unwrap();
        let min = *levels.iter().min().unwrap();
        let mut game: Vec<u32> = available.iter().filter(|c| c.efficiency == max).map(|c| c.id).collect();
        let mut bg: Vec<u32> = available.iter().filter(|c| c.efficiency == min).map(|c| c.id).collect();
        game.sort_unstable();
        bg.sort_unstable();
        let game = if mode == "IntelApo" && brand.to_lowercase().contains("intel") { None } else { Some(game) };
        Decision {
            kind: "IntelHybrid".into(),
            game,
            background: bg,
            reason: crate::i18n::tr("混合架构：游戏优先使用性能核，后台限制在能效核").into(),
            partitioned: true,
        }
    } else {
        Decision {
            kind: "Flat".into(),
            game: None,
            background: Vec::new(),
            reason: crate::i18n::tr("拓扑无需分区；后台只做优先级/I-O/内存/EcoQoS 让路").into(),
            partitioned: false,
        }
    }
}

#[derive(Clone)]
pub struct GbView {
    pub enabled: bool,
    pub auto_enable: bool,
    pub auto_suppressed: bool,
    pub mode: String,
    pub active_game: Option<String>,
    pub adjustments: usize,
    pub reason: String,
    pub kind: String,
}

pub struct GameBoost {
    records: HashMap<(u32, u64, String), Record>,
    pub active_pid: Option<u32>,
    pub active_game: Option<String>,
    pub auto_suppressed: bool,
    decision: Decision,
    pub adjustments: usize,
    tracked: Option<(u32, u64, String)>,
}

impl GameBoost {
    pub fn new() -> GameBoost {
        GameBoost {
            records: HashMap::new(),
            active_pid: None,
            active_game: None,
            auto_suppressed: false,
            decision: Decision { kind: "Unavailable".into(), game: None, background: Vec::new(), reason: crate::i18n::tr("Game Boost 已关闭").into(), partitioned: false },
            adjustments: 0,
            tracked: None,
        }
    }

    pub fn view(&self, settings: &Settings) -> GbView {
        GbView {
            enabled: settings.bool_of("gameBoostEnabled", false),
            auto_enable: settings.bool_of("gameBoostAutoEnable", true),
            auto_suppressed: self.auto_suppressed,
            mode: settings.str_of("gameBoostMode", "Automatic"),
            active_game: self.active_game.clone(),
            adjustments: self.adjustments,
            reason: self.decision.reason.clone(),
            kind: self.decision.kind.clone(),
        }
    }

    fn change(&mut self, pid: u32, birth: u64, name: &str, field: &str, wanted: Option<Val>, log: &mut dyn FnMut(&str, &str)) {
        let key = (pid, birth, field.to_string());
        let previous = self.records.get(&key).cloned();
        let current = match winapi::read_current(pid, birth, field) {
            Ok(v) => v,
            Err(_) => {
                self.records.remove(&key);
                return;
            }
        };
        if let Some(prev) = &previous {
            if !prev.applied.same(&current) {
                self.records.remove(&key);
                log(&if crate::i18n::en() { format!("Game Boost: {} {} was changed externally; keeping the current value.", name, field_label(field)) } else { format!("Game Boost：{} 的{}被外部修改，保留当前值。", name, field_label(field)) }, "warning");
                return;
            }
        }
        let target = match &wanted {
            Some(w) => w.clone(),
            None => match &previous {
                Some(p) => p.original.clone(),
                None => return,
            },
        };
        let target_fv = target.to_field();
        if current == target_fv {
            if wanted.is_none() {
                self.records.remove(&key);
            }
            return;
        }
        match winapi::replace_field(pid, birth, field, &current, &target_fv) {
            Ok(true) => match wanted {
                Some(_) => {
                    let original = previous.as_ref().map(|p| p.original.clone()).unwrap_or_else(|| val_from_field(&current));
                    self.records.insert(key, Record { pid, birth, field: field.to_string(), original, applied: target, name: name.to_string() });
                }
                None => {
                    self.records.remove(&key);
                }
            },
            Ok(false) => {
                self.records.remove(&key);
            }
            Err(e) => {
                if wanted.is_some() {
                    log(&if crate::i18n::en() { format!("Game Boost: failed to apply {} {}: {}", name, field_label(field), e) } else { format!("Game Boost：{} {} 应用失败：{}", name, field_label(field), e) }, "warning");
                }
            }
        }
    }

    pub fn restore(&mut self, reason: impl AsRef<str>, log: &mut dyn FnMut(&str, &str)) {
        let reason = reason.as_ref();
        let keys: Vec<(u32, u64, String)> = self.records.keys().cloned().collect();
        for key in keys {
            if let Some(rec) = self.records.get(&key).cloned() {
                if let Ok(current) = winapi::read_current(rec.pid, rec.birth, &rec.field) {
                    if rec.applied.same(&current) {
                        let original = rec.original.to_field();
                        let _ = winapi::replace_field(rec.pid, rec.birth, &rec.field, &current, &original);
                    }
                }
            }
            self.records.remove(&key);
        }
        if self.active_game.is_some() {
            log(&(if crate::i18n::en() { format!("Game Boost: {reason}; game-session effects restored.") } else { format!("Game Boost：{reason}，已恢复游戏会话影响。") }), "info");
        }
        self.active_pid = None;
        self.active_game = None;
        self.adjustments = 0;
        self.tracked = None;
    }

    pub fn tick(
        &mut self,
        rows: &[ProcRow],
        foreground: u32,
        settings: &mut Settings,
        cores: &[CpuCore],
        brand: &str,
        log: &mut dyn FnMut(&str, &str),
    ) {
        let mut enabled = settings.bool_of("gameBoostEnabled", false);
        let auto_enable = settings.bool_of("gameBoostAutoEnable", true);
        let manual = settings.list_of("gameBoostManualGames");
        let excluded = settings.list_of("gameBoostExcludedGames");
        let fg_row = rows.iter().find(|r| r.pid == foreground && r.editable);
        let fg_is_game = fg_row.map(|r| is_game(&r.name, &r.path, &manual, &excluded)).unwrap_or(false);
        let fg_game = if fg_is_game { fg_row } else { None };
        // A game listed under "manual games" counts as the active game as long as it is running,
        // even while the user has alt-tabbed to YGY to look at the panel.
        let manual_row = if fg_game.is_some() {
            None
        } else {
            rows.iter().find(|r| {
                r.editable
                    && matches_entries(&manual, &normalize_exe(&r.name), &r.path)
                    && !matches_entries(&excluded, &normalize_exe(&r.name), &r.path)
            })
        };
        // An auto-detected game stays active while its process is still alive, so switching to
        // the YGY window (or any other app) to inspect the panel does not end the game session.
        let tracked = self.tracked.clone();
        let tracked_row = if fg_game.is_some() || manual_row.is_some() {
            None
        } else {
            tracked.and_then(|(pid, birth, _)| {
                rows.iter().find(|r| {
                    r.pid == pid
                        && r.birth == birth
                        && r.editable
                        && !matches_entries(&excluded, &normalize_exe(&r.name), &r.path)
                })
            })
        };
        let fg_row = fg_game.or(manual_row).or(tracked_row);
        let fg_is_game = fg_row.is_some();

        if !enabled {
            let detected = if auto_enable && !self.auto_suppressed && fg_is_game { fg_row } else { None };
            match detected {
                None => {
                    if self.active_game.is_some() || !self.records.is_empty() {
                        self.restore(crate::i18n::tr("已关闭"), log);
                    }
                    let waiting = auto_enable && !self.auto_suppressed;
                    self.decision = Decision {
                        kind: "Unavailable".into(),
                        game: None,
                        background: Vec::new(),
                        reason: if waiting { crate::i18n::tr("等待检测到游戏后自动开启").into() } else { crate::i18n::tr("Game Boost 已关闭").into() },
                        partitioned: false,
                    };
                    return;
                }
                Some(row) => {
                    if let Err(e) = settings.set_values(&[("gameBoostEnabled", json!(true))]) {
                        self.decision.reason = (if crate::i18n::en() { format!("Auto-start failed: {e}") } else { format!("自动开启失败：{e}") });
                        return;
                    }
                    log(&if crate::i18n::en() { format!("Game Boost: detected game {}, started automatically.", row.name) } else { format!("Game Boost：检测到游戏 {}，已自动开启。", row.name) }, "info");
                    enabled = true;
                }
            }
        }
        let _ = enabled;
        let mode = settings.str_of("gameBoostMode", "Automatic");
        let decision = compute_decision(cores, brand, &mode);
        if !fg_is_game {
            self.decision = decision;
            if self.active_game.is_some() {
                self.restore(crate::i18n::tr("游戏已退出"), log);
            }
            return;
        }
        let row = fg_row.unwrap();
        if let Some(pid) = self.active_pid {
            if pid != row.pid {
                self.restore(crate::i18n::tr("切换到另一个游戏"), log);
            }
        }
        if self.active_game.is_none() {
            log(&if crate::i18n::en() { format!("Game Boost: game recognized: {}", row.name) } else { format!("Game Boost：识别到游戏 {}", row.name) }, "info");
        }
        if self.tracked.as_ref().map(|(pid, birth, _)| *pid != row.pid || *birth != row.birth).unwrap_or(true) {
            self.tracked = Some((row.pid, row.birth, row.name.clone()));
        }
        self.active_pid = Some(row.pid);
        self.active_game = Some(row.name.clone());

        let apo_list = settings.list_of("gameBoostApoGames");
        let apo = mode == "IntelApo" && matches_entries(&apo_list, &normalize_exe(&row.name), &row.path);
        if let Some(ids) = decision.game.clone() {
            if !apo {
                self.change(row.pid, row.birth, &row.name, "cpu", Some(Val::Ids(ids)), log);
            }
        }
        self.change(row.pid, row.birth, &row.name, "efficiency", Some(Val::Int(2)), log);
        if settings.bool_of("gameBoostAboveNormalPriority", false) {
            self.change(row.pid, row.birth, &row.name, "priority", Some(Val::Int(ABOVE_NORMAL)), log);
        }
        let bg_ids = decision.background.clone();
        let suppress = settings.bool_of("gameBoostBackgroundSuppression", true);
        let apply_eco = suppress || mode == "Isolation";
        let user_bg = settings.list_of("gameBoostBackgroundProcesses");
        let bg_rows: Vec<(u32, u64, String)> = rows
            .iter()
            .filter(|r| r.pid != row.pid && r.editable && !is_anticheat(&r.name) && is_listed_background(&r.name, &r.path, &mode, &user_bg))
            .map(|r| (r.pid, r.birth, r.name.clone()))
            .collect();
        for (pid, birth, name) in bg_rows {
            if !bg_ids.is_empty() {
                self.change(pid, birth, &name, "cpu", Some(Val::Ids(bg_ids.clone())), log);
            }
            if apply_eco {
                self.change(pid, birth, &name, "efficiency", Some(Val::Int(1)), log);
            }
            if suppress {
                self.change(pid, birth, &name, "priority", Some(Val::Int(0x40)), log);
                self.change(pid, birth, &name, "io_priority", Some(Val::Int(0)), log);
                self.change(pid, birth, &name, "memory_priority", Some(Val::Int(1)), log);
            }
        }
        self.decision = decision;
        self.adjustments = self.records.keys().map(|k| k.0).collect::<HashSet<u32>>().len();
    }
}

// ---------------- power plans ----------------

#[derive(Clone)]
pub struct PowerPlan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

fn is_guid_token(token: &str) -> bool {
    let t = token.trim_matches(|c| c == '{' || c == '}');
    let parts: Vec<&str> = t.split('-').collect();
    parts.len() == 5
        && parts.iter().map(|p| p.len()).eq([8usize, 4, 4, 4, 12])
        && t.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

pub fn list_plans() -> Result<Vec<PowerPlan>, String> {
    let out = Command::new("powercfg.exe")
        .arg("/list")
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| (if crate::i18n::en() { format!("Cannot run powercfg: {e}") } else { format!("无法运行 powercfg：{e}") }))?;
    if out.status.code() != Some(0) {
        return Err(crate::i18n::tr("powercfg 无法列出电源计划").to_string());
    }
    let text = winapi::decode_oem(&out.stdout);
    let mut plans = Vec::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some(pos) = tokens.iter().position(|t| is_guid_token(t)) else {
            continue;
        };
        let guid = tokens[pos].trim_matches(|c| c == '{' || c == '}').to_string();
        let active = tokens[pos + 1..].iter().any(|t| t.contains('*'));
        let name = tokens[pos + 1..]
            .iter()
            .filter(|t| !t.contains('*'))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .trim()
            .to_string();
        let display = if guid.eq_ignore_ascii_case("381b4222-f694-41f0-9685-ff5bb260df2e") {
            crate::i18n::tr("平衡")
        } else if guid.eq_ignore_ascii_case("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c") {
            crate::i18n::tr("高性能")
        } else if guid.eq_ignore_ascii_case("a1841308-3541-4fab-bc81-f71556f20b4a") {
            crate::i18n::tr("节能")
        } else if name.is_empty() {
            guid.clone()
        } else {
            name
        };
        plans.push(PowerPlan { guid: guid.clone(), name: display, active });
    }
    Ok(plans)
}

pub fn set_plan(guid: &str) -> Result<(), String> {
    let out = Command::new("powercfg.exe")
        .args(["/setactive", guid])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| (if crate::i18n::en() { format!("Cannot run powercfg: {e}") } else { format!("无法运行 powercfg：{e}") }))?;
    if out.status.code() != Some(0) {
        return Err(if crate::i18n::en() { format!("Failed to switch power plan: {}", winapi::decode_oem(&out.stderr).trim()) } else { format!("切换电源计划失败：{}", winapi::decode_oem(&out.stderr).trim()) });
    }
    Ok(())
}

pub fn active_plan() -> Option<String> {
    list_plans().ok()?.into_iter().find(|p| p.active).map(|p| p.guid)
}

/// Import a `.pow` file; returns the GUID Windows printed when it can be parsed.
pub fn import_plan(path: &str) -> Result<Option<String>, String> {
    let out = Command::new("powercfg.exe")
        .args(["/import", path])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| (if crate::i18n::en() { format!("Cannot run powercfg: {e}") } else { format!("无法运行 powercfg：{e}") }))?;
    if out.status.code() != Some(0) {
        let msg = format!("{} {}", winapi::decode_oem(&out.stdout), winapi::decode_oem(&out.stderr));
        return Err(if crate::i18n::en() { format!("Failed to import power plan: {}", msg.trim()) } else { format!("导入电源计划失败：{}", msg.trim()) });
    }
    let text = format!("{} {}", winapi::decode_oem(&out.stdout), winapi::decode_oem(&out.stderr));
    let mut guid = String::new();
    for token in text.split(|c: char| c.is_whitespace() || c == '{' || c == '}') {
        if is_guid_token(token) {
            guid = token.trim_matches(|c| c == '{' || c == '}').to_lowercase();
            break;
        }
    }
    Ok(if guid.is_empty() { None } else { Some(guid) })
}

pub fn delete_plan(guid: &str) -> Result<(), String> {
    let out = Command::new("powercfg.exe")
        .args(["/delete", guid])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| (if crate::i18n::en() { format!("Cannot run powercfg: {e}") } else { format!("无法运行 powercfg：{e}") }))?;
    if out.status.code() != Some(0) {
        let msg = format!("{} {}", winapi::decode_oem(&out.stdout), winapi::decode_oem(&out.stderr));
        return Err(if crate::i18n::en() { format!("Failed to delete power plan: {}", msg.trim()) } else { format!("删除电源计划失败：{}", msg.trim()) });
    }
    Ok(())
}

// ---------------- embedded power plans ----------------

pub struct EmbeddedPlan {
    pub key: &'static str,
    pub file: &'static str,
    pub vendor: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub aliases: &'static [&'static str],
}

pub const EMBEDDED_PLANS: &[EmbeddedPlan] = &[
    EmbeddedPlan {
        key: "amd",
        file: "YGY(AMD).power",
        vendor: "amd",
        name: "YGY（AMD）",
        description: "AMD 平台内置调度计划；导入后可与其他计划一样临时启用或删除。",
        aliases: &["ygy(amd)", "ygy amd", "ygy（amd）", "ygy-amd"],
    },
    EmbeddedPlan {
        key: "intel",
        file: "YGY(INTEL).power",
        vendor: "intel",
        name: "YGY（Intel）",
        description: "Intel 平台内置调度计划；导入后可与其他计划一样临时启用或删除。",
        aliases: &["ygy(intel)", "ygy intel", "ygy（intel）", "ygy-intel", "ygy1.1"],
    },
];

static EMBEDDED_AMD: &[u8] = include_bytes!("../assets/PowerPlans/YGY(AMD).power");
static EMBEDDED_INTEL: &[u8] = include_bytes!("../assets/PowerPlans/YGY(INTEL).power");

pub fn embedded_plan(key: &str) -> Option<&'static EmbeddedPlan> {
    EMBEDDED_PLANS.iter().find(|m| m.key.eq_ignore_ascii_case(key.trim()))
}

pub fn embedded_plan_bytes(key: &str) -> Option<&'static [u8]> {
    match key.trim().to_lowercase().as_str() {
        "amd" => Some(EMBEDDED_AMD),
        "intel" => Some(EMBEDDED_INTEL),
        _ => None,
    }
}

/// External folder shipped next to the EXE: `assets\PowerPlans` (or `_internal\assets\PowerPlans`).
pub fn embedded_plan_dir() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    for candidate in [dir.join("assets").join("PowerPlans"), dir.join("_internal").join("assets").join("PowerPlans")] {
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

pub fn cpu_vendor() -> String {
    if cpu_brand().to_lowercase().contains("amd") {
        "amd".to_string()
    } else {
        "intel".to_string()
    }
}

fn norm_plan_name(name: &str) -> String {
    name.trim().to_lowercase().replace('（', "(").replace('）', ")")
}

pub fn match_embedded_plan(name: &str) -> Option<&'static EmbeddedPlan> {
    let low = name.trim().to_lowercase();
    let normalized = norm_plan_name(name);
    for meta in EMBEDDED_PLANS {
        if low == meta.name.to_lowercase()
            || normalized == norm_plan_name(meta.name)
            || meta.aliases.iter().any(|a| *a == low || *a == normalized)
        {
            return Some(meta);
        }
    }
    None
}

pub fn rename_plan(guid: &str, name: &str, description: &str) -> Result<(), String> {
    let out = Command::new("powercfg.exe")
        .args(["/changename", guid, name, description])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| (if crate::i18n::en() { format!("Cannot run powercfg: {e}") } else { format!("无法运行 powercfg：{e}") }))?;
    if out.status.code() != Some(0) {
        return Err(if crate::i18n::en() { format!("Failed to rename power plan: {}", winapi::decode_oem(&out.stderr).trim()) } else { format!("重命名电源计划失败：{}", winapi::decode_oem(&out.stderr).trim()) });
    }
    Ok(())
}

/// Import one of the bundled `.pow` plans; prefers the external `assets\PowerPlans` folder next to
/// the EXE (so the package can be updated without rebuilding) and falls back to the embedded copy.
pub fn import_embedded_plan(key: &str) -> Result<Option<String>, String> {
    let meta = embedded_plan(key).ok_or_else(|| crate::i18n::tr("未知的内置电源计划").to_string())?;
    let external = embedded_plan_dir().map(|d| d.join(meta.file)).filter(|p| p.is_file());
    let (path, temp): (std::path::PathBuf, Option<std::path::PathBuf>) = match external {
        Some(p) => (p, None),
        None => {
            let bytes = embedded_plan_bytes(meta.key).ok_or_else(|| crate::i18n::tr("内置电源计划文件缺失").to_string())?;
            let tmp = std::env::temp_dir().join(format!("ygy-embedded-{}.pow", meta.key));
            std::fs::write(&tmp, bytes).map_err(|e| (if crate::i18n::en() { format!("Failed to write temporary file: {e}") } else { format!("写入临时文件失败：{e}") }))?;
            (tmp.clone(), Some(tmp))
        }
    };
    let result = import_plan(&path.to_string_lossy());
    if let Some(tmp) = temp {
        let _ = std::fs::remove_file(&tmp);
    }
    let guid = result?;
    if let Some(g) = &guid {
        let _ = rename_plan(g, meta.name, meta.description);
    }
    Ok(guid)
}

#[cfg(test)]
mod gb_bg_tests {
    use super::*;

    fn row(pid: u32, name: &str, path: &str, birth: u64) -> ProcRow {
        ProcRow { pid, name: name.into(), path: path.into(), birth, cpu: 0.0, memory_mb: 0.0, private_mb: 0.0, priority: 8, efficiency: 0, threads: 1, editable: true }
    }

    #[test]
    fn auto_detected_game_stays_active_in_background_and_restores_on_exit() {
        let dir = std::env::temp_dir().join(format!("ygy-gb-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("settings.json");
        std::fs::write(&p, r#"{"language":"zh","gameBoostEnabled":true,"gameBoostAutoEnable":true,"gameBoostMode":"Automatic","gameBoostBackgroundSuppression":false,"gameBoostAboveNormalPriority":false,"gameBoostManualGames":[],"gameBoostExcludedGames":[]}"#).unwrap();
        let mut settings = Settings::load(p);
        let mut gb = GameBoost::new();
        let game = row(424242, "TestGame.exe", r"C:/Games/TestGame/TestGame.exe", 777);
        let other = row(424243, "ygy.exe", r"C:/Tools/ygy.exe", 778);
        let cores: Vec<CpuCore> = Vec::new();
        let logs: std::cell::RefCell<Vec<String>> = std::cell::RefCell::new(Vec::new());
        {
            let mut log = |t: &str, _lvl: &str| { logs.borrow_mut().push(t.to_string()); };
            // 1. game is in the foreground -> recognized
            gb.tick(&[game.clone(), other.clone()], game.pid, &mut settings, &cores, "", &mut log);
            assert_eq!(gb.active_game.as_deref(), Some("TestGame.exe"));
            // 2. user alt-tabs to YGY (game still running in background) -> stays active
            gb.tick(&[game.clone(), other.clone()], other.pid, &mut settings, &cores, "", &mut log);
            assert_eq!(gb.active_game.as_deref(), Some("TestGame.exe"), "logs: {:?}", logs.borrow());
            assert!(!logs.borrow().iter().any(|l| l.contains("已恢复游戏会话影响")), "logs: {:?}", logs.borrow());
            // 3. game process exits -> session restored
            gb.tick(&[other.clone()], other.pid, &mut settings, &cores, "", &mut log);
            assert_eq!(gb.active_game, None);
            assert!(logs.borrow().iter().any(|l| l.contains("游戏已退出") && l.contains("已恢复游戏会话影响")), "logs: {:?}", logs.borrow());
            // 4. relaunch: game foreground again -> recognized again
            gb.tick(&[game.clone(), other.clone()], game.pid, &mut settings, &cores, "", &mut log);
            assert_eq!(gb.active_game.as_deref(), Some("TestGame.exe"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod rule_always_on_tests {
    use super::*;

    #[test]
    fn saved_rules_are_always_active_even_with_legacy_disabled_flag() {
        // Old rules.json entries may carry "enabled": false; they must still parse
        // (field kept for compatibility) and must still match processes.
        let legacy: Rule = serde_json::from_value(json!({
            "target": "LegacyGame.exe",
            "scope": "always",
            "priority": "high",
            "enabled": false
        }))
        .unwrap();
        assert!(!legacy.enabled, "deserialization keeps the legacy value");
        assert_eq!(choose_rule(&[legacy], 100, "LegacyGame.exe", r"C:\Games\LegacyGame.exe", 100), Some(0));

        // Normalize path used by load_rules: forcing enabled=true keeps files compatible.
        let mut fresh = Rule::new_default();
        fresh.target = "game.exe".into();
        fresh.priority = "high".into();
        let mut loaded: Rule = serde_json::from_value(serde_json::to_value(&fresh).unwrap()).unwrap();
        loaded.enabled = true;
        assert_eq!(choose_rule(&[loaded], 200, "GAME.EXE", r"C:\X\game.exe", 200), Some(0));
    }
}
