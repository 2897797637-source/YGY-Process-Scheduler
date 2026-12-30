//! Persistent YGY state: settings, rules, masks, activity log and tweak history.
//! All files live under %LOCALAPPDATA%\YGY Process Scheduler (or YGY_DATA_DIR) and are
//! byte-compatible with the Python 2.0.5 release so both builds share the same data.
#![allow(dead_code)]

use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const APP_VERSION: &str = "2.10.0";

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("YGY_DATA_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v);
        }
    }
    let base = std::env::var("LOCALAPPDATA")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(base).join("YGY Process Scheduler")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}
pub fn rules_path() -> PathBuf {
    data_dir().join("rules.json")
}
pub fn masks_path() -> PathBuf {
    data_dir().join("core_masks.json")
}
pub fn activity_path() -> PathBuf {
    data_dir().join("activity.json")
}
pub fn tweak_history_path() -> PathBuf {
    data_dir().join("tweak_history.json")
}

pub fn read_json(path: &Path) -> Option<Value> {
    let bytes = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).ok()
}

pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| if crate::i18n::en() { format!("Cannot create directory {}: {e}", parent.display()) } else { format!("无法创建目录 {}：{e}", parent.display()) })?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_file_name(format!(
        "ygy-{}-{}.tmp",
        std::process::id(),
        ID_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&tmp, text.as_bytes()).map_err(|e| (if crate::i18n::en() { format!("Write failed: {e}") } else { format!("写入失败：{e}") }))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        if crate::i18n::en() { format!("Failed to save {}: {e}", path.display()) } else { format!("保存 {} 失败：{e}", path.display()) }
    })
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as i64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+00:00",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

pub fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed) as u64;
    let pid = std::process::id() as u64;
    let mut a = (nanos as u64) ^ (pid.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut b = ((nanos >> 64) as u64) ^ counter.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    a ^= a >> 33;
    a = a.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    a ^= a >> 33;
    b ^= b >> 33;
    b = b.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    b ^= b >> 33;
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&a.to_be_bytes());
    bytes[8..].copy_from_slice(&b.to_be_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

pub fn default_shortcuts() -> Value {
    json!([
        {"action": "toggleWindow", "display": "Ctrl+Shift+T", "enabled": true},
        {"action": "toggleMonitoring", "display": "Ctrl+Shift+M", "enabled": true},
        {"action": "highPerformancePowerPlan", "display": "Ctrl+Shift+H", "enabled": true},
        {"action": "openTrayMenu", "display": "Ctrl+Shift+F11", "enabled": true},
        {"action": "openTweaks", "display": "Ctrl+Shift+W", "enabled": true}
    ])
}

pub fn default_settings() -> Value {
    json!({
        "enableNotifications": true,
        "notificationLevel": "All",
        "enableBalloonNotifications": true,
        "enableToastNotifications": true,
        "enablePowerPlanChangeNotifications": true,
        "enableProcessMonitoringNotifications": true,
        "enableErrorNotifications": true,
        "enableSuccessNotifications": true,
        "enableGameBoostNotifications": true,
        "quietNotificationsDuringGameBoost": true,
        "minimizeToTray": true,
        "closeToTray": true,
        "startMinimized": true,
        "showTrayIcon": true,
        "notificationDisplayDurationMs": 3000,
        "balloonNotificationTimeoutMs": 5000,
        "customTrayIconPath": "",
        "useCustomTrayIcon": false,
        "enableNotificationHistory": true,
        "maxNotificationHistoryItems": 50,
        "autostartWithWindows": false,
        "defaultPowerPlanId": "",
        "defaultPowerPlanName": "Balanced",
        "restoreDefaultPowerPlanOnExit": true,
        "clearMasksOnClose": true,
        "useDarkTheme": true,
        "hasUserThemePreference": true,
        "language": "system",
        "enableAutomaticUpdateChecks": true,
        "lastUpdateCheckUtc": null,
        "includePrereleaseUpdates": false,
        "pollingIntervalMs": 5000,
        "fallbackPollingIntervalMs": 10000,
        "enableWmiMonitoring": true,
        "enableFallbackPolling": true,
        "applyPersistentRulesOnProcessStart": true,
        "enableCommandLineControl": true,
        "enableAutomationMonitoring": true,
        "defaultCpuAssignmentMode": "affinityMask",
        "enableDebugLogging": false,
        "enablePerformanceCounters": false,
        "enableSelfLowImpactMode": true,
        "enableSelfAffinityLimit": false,
        "maxLogFileSizeMb": 10,
        "logRetentionDays": 7,
        "keyboardShortcuts": default_shortcuts(),
        "gameBoostEnabled": false,
        "gameBoostAutoEnable": true,
        "gameBoostMode": "Automatic",
        "gameBoostAboveNormalPriority": false,
        "gameBoostBackgroundSuppression": true,
        "gameBoostManualGames": [],
        "gameBoostExcludedGames": [],
        "gameBoostApoGames": [],
        "gameBoostBackgroundProcesses": [
            "chrome", "msedge", "firefox", "opera", "brave", "vivaldi",
            "OneDrive", "Dropbox", "GoogleDriveFS", "iCloudDrive", "MEGAsync", "nextcloud",
            "GoogleUpdate", "MicrosoftEdgeUpdate", "AdobeARM",
            "steam", "steamwebhelper", "EpicGamesLauncher", "EpicWebHelper", "EADesktop",
            "GalaxyClient", "upc", "Battle.net"
        ],
        "updateFeedUrl": "",
        "uiMode": "native-dark"
    })
}

#[derive(Clone)]
pub struct Settings {
    pub data: Map<String, Value>,
    pub path: PathBuf,
    pub error: String,
}

impl Settings {
    pub fn load(path: PathBuf) -> Settings {
        let defaults = default_settings();
        let mut merged = defaults.as_object().cloned().unwrap_or_default();
        let mut error = String::new();
        if let Some(stored) = read_json(&path) {
            if let Some(obj) = stored.as_object() {
                for (k, v) in obj {
                    if merged.contains_key(k) {
                        merged.insert(k.clone(), v.clone());
                    }
                }
            } else {
                error = crate::i18n::tr("设置文件格式无效，已恢复默认值").to_string();
            }
        }
        Settings { data: merged, path, error }
    }

    pub fn get(&self, key: &str) -> Value {
        self.data.get(key).cloned().unwrap_or(Value::Null)
    }
    pub fn bool_of(&self, key: &str, default: bool) -> bool {
        self.data.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
    }
    pub fn str_of(&self, key: &str, default: &str) -> String {
        self.data
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| default.to_string())
    }
    pub fn list_of(&self, key: &str) -> Vec<String> {
        self.data
            .get(key)
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        write_json(&self.path, &Value::Object(self.data.clone()))
    }

    pub fn set_values(&mut self, updates: &[(&str, Value)]) -> Result<(), String> {
        for (k, v) in updates {
            self.data.insert((*k).to_string(), v.clone());
        }
        self.save()
    }

    pub fn reset(&mut self) -> Result<(), String> {
        self.data = default_settings().as_object().cloned().unwrap_or_default();
        self.save()
    }
}

#[derive(Clone)]
pub struct ActivityEntry {
    pub time: String,
    pub timestamp: String,
    pub text: String,
    pub level: String,
    pub source: String,
    pub category: String,
}

impl ActivityEntry {
    pub fn to_json(&self) -> Value {
        json!({
            "time": self.time, "timestamp": self.timestamp, "text": self.text,
            "level": self.level, "source": self.source, "category": self.category
        })
    }
    pub fn from_json(v: &Value) -> Option<ActivityEntry> {
        let text = v.get("text")?.as_str()?.to_string();
        Some(ActivityEntry {
            time: v.get("time").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            timestamp: v.get("timestamp").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            text,
            level: v.get("level").and_then(|x| x.as_str()).unwrap_or("info").to_string(),
            source: v.get("source").and_then(|x| x.as_str()).unwrap_or("UI").to_string(),
            category: v.get("category").and_then(|x| x.as_str()).unwrap_or("general").to_string(),
        })
    }
}

pub fn load_activity() -> Vec<ActivityEntry> {
    read_json(&activity_path())
        .and_then(|v| v.as_array().cloned())
        .map(|rows| rows.iter().filter_map(ActivityEntry::from_json).collect())
        .unwrap_or_default()
}

pub fn save_activity(entries: &[ActivityEntry]) {
    let rows: Vec<Value> = entries.iter().map(|e| e.to_json()).collect();
    let _ = write_json(&activity_path(), &Value::Array(rows));
}

// ---------------- core masks ----------------

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Mask {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tokens: Vec<String>,
    #[serde(default, rename = "isDefault")]
    pub is_default: bool,
    #[serde(default = "default_true", rename = "isEnabled")]
    pub is_enabled: bool,
    #[serde(default, rename = "topologySignature")]
    pub topology_signature: String,
    #[serde(default, rename = "needsReview")]
    pub needs_review: bool,
    #[serde(default, rename = "createdAt")]
    pub created_at: String,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: String,
}

pub fn default_true() -> bool {
    true
}

pub fn load_masks() -> Vec<Mask> {
    let Some(doc) = read_json(&masks_path()) else {
        return Vec::new();
    };
    let arr = doc
        .get("masks")
        .and_then(|v| v.as_array().cloned())
        .or_else(|| doc.as_array().cloned())
        .unwrap_or_default();
    let mut masks = Vec::new();
    for item in arr {
        if let Ok(mut m) = serde_json::from_value::<Mask>(item) {
            if m.id.is_empty() || m.name.is_empty() {
                continue;
            }
            for t in m.tokens.iter_mut() {
                *t = t.to_uppercase();
            }
            if m.created_at.is_empty() {
                m.created_at = now_iso();
            }
            if m.updated_at.is_empty() {
                m.updated_at = now_iso();
            }
            masks.push(m);
        }
    }
    masks
}

pub fn save_masks(masks: &[Mask]) -> Result<(), String> {
    let rows: Vec<Value> = masks
        .iter()
        .map(|m| serde_json::to_value(m).unwrap_or(Value::Null))
        .collect();
    write_json(&masks_path(), &json!({"version": 1, "masks": rows}))
}

pub fn mask_signature(cores: &[crate::winapi::CpuCore]) -> String {
    cores
        .iter()
        .map(|c| format!("{}:{}:{}:{}:{}", c.group, c.logical, c.core, c.cache, c.efficiency))
        .collect::<Vec<_>>()
        .join("|")
}

/// Make sure the two built-in masks exist and stay in sync with the current topology.
pub fn ensure_builtin_masks(masks: &mut Vec<Mask>, cores: &[crate::winapi::CpuCore]) {
    if cores.is_empty() {
        return;
    }
    let signature = mask_signature(cores);
    let available: Vec<String> = {
        let a: Vec<String> = cores.iter().filter(|c| c.available()).map(|c| c.token()).collect();
        if a.is_empty() {
            cores.iter().map(|c| c.token()).collect()
        } else {
            a
        }
    };
    let mut changed = false;
    let builtins: [(&str, String, Vec<String>, bool); 2] = [
        ("All Cores", crate::i18n::tr("使用全部可用逻辑 CPU"), available.clone(), true),
        (
            "No Core 0",
            crate::i18n::tr("避开处理器组 0 的逻辑 CPU 0"),
            available.iter().filter(|t| t.as_str() != "G0:0" && t.as_str() != "G1:0").cloned().collect(),
            false,
        ),
    ];
    for (name, desc, tokens, is_default) in builtins {
        match masks.iter().position(|m| m.name.eq_ignore_ascii_case(name)) {
            None => masks.push(Mask {
                id: new_id(),
                name: name.to_string(),
                description: desc.to_string(),
                tokens,
                is_default,
                is_enabled: true,
                topology_signature: signature.clone(),
                needs_review: false,
                created_at: now_iso(),
                updated_at: now_iso(),
            }),
            Some(idx) => {
                let m = &mut masks[idx];
                if !m.topology_signature.is_empty() && m.topology_signature != signature {
                    m.tokens.retain(|t| available.contains(t));
                    m.topology_signature = signature.clone();
                    m.needs_review = true;
                    m.updated_at = now_iso();
                    changed = true;
                } else if m.topology_signature.is_empty() {
                    m.topology_signature = signature.clone();
                    changed = true;
                }
            }
        }
    }
    let valid: std::collections::HashSet<String> = cores.iter().map(|c| c.token()).collect();
    for m in masks.iter_mut() {
        if !m.topology_signature.is_empty() && m.topology_signature != signature {
            m.tokens.retain(|t| valid.contains(t));
            m.topology_signature = signature.clone();
            m.needs_review = true;
            m.updated_at = now_iso();
            changed = true;
        }
    }
    let defaults = masks.iter().filter(|m| m.is_default).count();
    if defaults != 1 && !masks.is_empty() {
        for m in masks.iter_mut() {
            m.is_default = m.name.eq_ignore_ascii_case("All Cores");
        }
        changed = true;
    }
    if changed {
        let _ = save_masks(masks);
    }
}

// ---------------- login startup (HKCU\...\Run) ----------------

pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const RUN_VALUE: &str = "YGY.ProcessScheduler.Portable";

#[derive(Clone, Default)]
pub struct StartupStatus {
    pub enabled: bool,
    pub resume: bool,
    pub other: bool,
}

pub fn startup_command(resume: bool) -> String {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    if resume {
        format!("\"{exe}\" --resume-rules")
    } else {
        format!("\"{exe}\"")
    }
}

pub fn startup_status() -> StartupStatus {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;
    let current = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|k| k.get_value::<String, _>(RUN_VALUE));
    match current {
        Ok(value) => {
            let normal = startup_command(false);
            let resume = startup_command(true);
            StartupStatus { enabled: value == normal || value == resume, resume: value == resume, other: value != normal && value != resume }
        }
        Err(_) => StartupStatus::default(),
    }
}

pub fn startup_set(enabled: bool, resume: bool) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)
        .map_err(|e| (if crate::i18n::en() { format!("Cannot open startup registry key: {e}") } else { format!("无法打开启动项注册表：{e}") }))?;
    if enabled {
        let command = startup_command(resume);
        if command.len() > 259 {
            return Err(crate::i18n::tr("启动命令过长，请将程序放到更短的路径").to_string());
        }
        key.set_value(RUN_VALUE, &command).map_err(|e| (if crate::i18n::en() { format!("Failed to write startup entry: {e}") } else { format!("写入启动项失败：{e}") }))
    } else {
        match key.delete_value(RUN_VALUE) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err((if crate::i18n::en() { format!("Failed to delete startup entry: {e}") } else { format!("删除启动项失败：{e}") })),
        }
    }
}
