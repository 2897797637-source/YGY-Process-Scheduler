//! Interrupt diagnostics: device interrupt layout (affinity / MSI / device switch / RSS),
//! suggested layout planning and interrupt measurement helpers.
#![allow(dead_code)]

use crate::store;
use crate::winapi::{self, CpuCore};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use winreg::enums::*;
use winreg::RegKey;

const ENUM: &str = r"SYSTEM\CurrentControlSet\Enum";
const HD_AUDIO_ZH: &str = "高清晰度音频";
const AFFINITY_SUFFIX: &str = r"\Device Parameters\Interrupt Management\Affinity Policy";
const MSI_SUFFIX: &str = r"\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties";
const CLASS_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
const SPECIFIED_POLICY: i64 = 4;
const SPREAD_POLICY: i64 = 5;
const DISABLED_PROBLEM: i64 = 22;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone)]
pub struct DeviceInfo {
    pub instance_id: String,
    pub name: String,
    pub class: String,
    pub working: bool,
    pub status: String,
    pub problem: i64,
    pub disabled: bool,
    pub msi_capable: bool,
    pub msi_enabled: bool,
    pub policy: i64,
    pub affinity_mask: u64,
    pub has_affinity: bool,
    pub storage: bool,
    pub spread_policy: bool,
    pub is_hd_audio: bool,
    pub service: String,
    pub net_connected: Option<bool>,
    pub role: Option<String>,
}

#[derive(Clone)]
pub struct AdapterInfo {
    pub id: String,
    pub name: String,
    pub class_key_path: String,
    pub instance_id: String,
    pub connected: bool,
    pub base_processor: Option<i64>,
    pub max_processors: Option<i64>,
    pub base_min: Option<i64>,
    pub base_max: Option<i64>,
}

#[derive(Clone, Default)]
pub struct DeviceView {
    pub devices: Vec<DeviceInfo>,
    pub adapters: Vec<AdapterInfo>,
    pub loaded: bool,
    pub error: String,
    pub backups: usize,
}

#[derive(Clone)]
pub struct LayoutRow {
    pub instance_id: String,
    pub name: String,
    pub role: String,
    pub role_name: String,
    pub cpu: Option<u32>,
    pub mask: u64,
    pub current_mask: u64,
    pub needs_change: bool,
    pub skip: Option<String>,
    pub current_label: String,
    pub after_label: String,
    pub status_label: String,
}

#[derive(Clone, Default)]
pub struct LayoutPlan {
    pub rows: Vec<LayoutRow>,
    pub available: bool,
    pub reason: String,
}

// ---------------- base64 ----------------

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn b64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        buf = (buf << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    out
}

// ---------------- registry helpers ----------------

fn vtype_num(t: &RegType) -> u32 {
    match t {
        REG_NONE => 0,
        REG_SZ => 1,
        REG_EXPAND_SZ => 2,
        REG_BINARY => 3,
        REG_DWORD => 4,
        REG_DWORD_BIG_ENDIAN => 5,
        REG_LINK => 6,
        REG_MULTI_SZ => 7,
        REG_RESOURCE_LIST => 8,
        REG_FULL_RESOURCE_DESCRIPTOR => 9,
        REG_RESOURCE_REQUIREMENTS_LIST => 10,
        REG_QWORD => 11,
    }
}

fn vtype_from(n: u32) -> RegType {
    match n {
        0 => REG_NONE,
        1 => REG_SZ,
        2 => REG_EXPAND_SZ,
        3 => REG_BINARY,
        4 => REG_DWORD,
        5 => REG_DWORD_BIG_ENDIAN,
        6 => REG_LINK,
        7 => REG_MULTI_SZ,
        8 => REG_RESOURCE_LIST,
        9 => REG_FULL_RESOURCE_DESCRIPTOR,
        10 => REG_RESOURCE_REQUIREMENTS_LIST,
        11 => REG_QWORD,
        _ => REG_SZ,
    }
}

fn read_raw(path: &str, name: &str) -> Option<winreg::RegValue> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
        .ok()?;
    key.get_raw_value(name).ok()
}

fn raw_to_json(raw: &winreg::RegValue) -> Value {
    let vt = &raw.vtype;
    if vt == &REG_DWORD && raw.bytes.len() >= 4 {
        return json!(u32::from_le_bytes([raw.bytes[0], raw.bytes[1], raw.bytes[2], raw.bytes[3]]));
    }
    if vt == &REG_QWORD && raw.bytes.len() >= 8 {
        let mut b = [0u8; 8];
        b.copy_from_slice(&raw.bytes[..8]);
        return json!(u64::from_le_bytes(b));
    }
    if vt == &REG_SZ || vt == &REG_EXPAND_SZ {
        let units: Vec<u16> = raw.bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return json!(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string());
    }
    json!(b64_encode(&raw.bytes))
}

fn json_to_bytes(value: &Value, kind: u32) -> Vec<u8> {
    match kind {
        4 => (value.as_u64().or_else(|| value.as_i64().map(|v| v as u64)).unwrap_or(0) as u32).to_le_bytes().to_vec(),
        11 => value.as_u64().unwrap_or(0).to_le_bytes().to_vec(),
        3 => value.as_str().map(b64_decode).unwrap_or_default(),
        _ => {
            let text = match value {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            text.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect()
        }
    }
}

fn write_value(path: &str, name: &str, kind: u32, value: &Value) -> Result<(), String> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey_with_flags(path, KEY_SET_VALUE | KEY_WOW64_64KEY)
        .map(|(k, _)| k)
        .map_err(|e| (if crate::i18n::en() { format!("Cannot open registry key {path}: {e}") } else { format!("无法打开注册表键 {path}：{e}") }))?;
    let raw = winreg::RegValue { bytes: json_to_bytes(value, kind), vtype: vtype_from(kind) };
    key.set_raw_value(name, &raw).map_err(|e| (if crate::i18n::en() { format!("Failed to write registry value: {e}") } else { format!("写入注册表值失败：{e}") }))
}

fn delete_value(path: &str, name: &str) {
    if let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(path, KEY_SET_VALUE | KEY_WOW64_64KEY) {
        let _ = key.delete_value(name);
    }
}

fn read_int(path: &str, name: &str) -> Option<i64> {
    let raw = read_raw(path, name)?;
    let v = raw_to_json(&raw);
    match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn read_string(path: &str, name: &str) -> Option<String> {
    let raw = read_raw(path, name)?;
    raw_to_json(&raw).as_str().map(|s| s.to_string())
}

fn read_mask(path: &str, name: &str) -> u64 {
    let Some(raw) = read_raw(path, name) else {
        return 0;
    };
    if raw.vtype == REG_DWORD && raw.bytes.len() >= 4 {
        return u32::from_le_bytes([raw.bytes[0], raw.bytes[1], raw.bytes[2], raw.bytes[3]]) as u64;
    }
    let mut b = [0u8; 8];
    let n = raw.bytes.len().min(8);
    b[..n].copy_from_slice(&raw.bytes[..n]);
    u64::from_le_bytes(b)
}

// ---------------- backups ----------------

pub fn backups_path() -> PathBuf {
    store::data_dir().join("device_tweak_backups.json")
}

pub fn load_backups() -> Value {
    let path = backups_path();
    match store::read_json(&path) {
        Some(v) if v.is_object() => {
            let mut doc = v;
            for section in ["device", "rss"] {
                if !doc.get(section).map(|s| s.is_object()).unwrap_or(false) {
                    doc[section] = json!({});
                }
            }
            doc
        }
        _ => json!({"device": {}, "rss": {}}),
    }
}

pub fn save_backups(doc: &Value) {
    let _ = store::write_json(&backups_path(), doc);
}

pub fn backup_count(doc: &Value) -> usize {
    let a = doc.get("device").and_then(|v| v.as_object()).map(|m| m.len()).unwrap_or(0);
    let b = doc.get("rss").and_then(|v| v.as_object()).map(|m| m.len()).unwrap_or(0);
    a + b
}

fn current_json(path: &str, name: &str) -> Option<Value> {
    read_raw(path, name).map(|r| raw_to_json(&r))
}

fn backup_write(doc: &mut Value, section: &str, key: &str, path: &str, name: &str, value: Value, kind: u32) -> Result<(), String> {
    let section_map = doc
        .as_object_mut()
        .and_then(|m| m.get_mut(section))
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| crate::i18n::tr("备份文件格式无效").to_string())?;
    if !section_map.contains_key(key) {
        let (exists, old, old_kind) = match read_raw(path, name) {
            Some(r) => (true, raw_to_json(&r), vtype_num(&r.vtype)),
            None => (false, Value::Null, kind),
        };
        section_map.insert(
            key.to_string(),
            json!({
                "path": path,
                "name": name,
                "kind": if exists { old_kind } else { kind },
                "exists": exists,
                "value": old,
                "written": Value::Null,
                "time": store::now_iso(),
            }),
        );
    }
    if let Some(entry) = section_map.get_mut(key).and_then(|v| v.as_object_mut()) {
        entry.insert("written".to_string(), value.clone());
    }
    write_value(path, name, kind, &value)
}

fn restore_backup(doc: &mut Value, section: &str, key: &str) -> bool {
    let Some(map) = doc.as_object_mut().and_then(|m| m.get_mut(section)).and_then(|v| v.as_object_mut()) else {
        return false;
    };
    let Some(item) = map.remove(key) else {
        return false;
    };
    let path = item["path"].as_str().unwrap_or("");
    let name = item["name"].as_str().unwrap_or("");
    if item["exists"].as_bool().unwrap_or(false) {
        let kind = item["kind"].as_u64().unwrap_or(1) as u32;
        let _ = write_value(path, name, kind, &item["value"]);
    } else {
        delete_value(path, name);
    }
    true
}

fn restore_if_unchanged(doc: &mut Value, section: &str, key: &str) -> bool {
    let (path, name, written) = {
        let Some(item) = doc.get(section).and_then(|s| s.get(key)) else {
            return false;
        };
        (
            item["path"].as_str().unwrap_or("").to_string(),
            item["name"].as_str().unwrap_or("").to_string(),
            item["written"].clone(),
        )
    };
    if current_json(&path, &name).as_ref() == Some(&written) {
        restore_backup(doc, section, key)
    } else {
        false
    }
}

pub fn restore_all(doc: &mut Value) -> usize {
    if !winapi::is_admin() {
        return 0;
    }
    let mut count = 0;
    for section in ["device", "rss"] {
        let keys: Vec<String> = doc
            .get(section)
            .and_then(|v| v.as_object())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for key in keys {
            if restore_if_unchanged(doc, section, &key) {
                count += 1;
            }
        }
    }
    save_backups(doc);
    count
}

// ---------------- PowerShell ----------------

fn run_ps(script: &str, timeout_secs: u64) -> Result<String, String> {
    let full = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8; {script}");
    let mut child = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &full])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| (if crate::i18n::en() { format!("Cannot run the shell helper: {e}") } else { format!("无法运行 PowerShell：{e}") }))?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() >= Duration::from_secs(timeout_secs) {
                    let _ = child.kill();
                    return Err(crate::i18n::tr("PowerShell 执行超时").to_string());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err((if crate::i18n::en() { format!("Shell helper execution failed: {e}") } else { format!("PowerShell 执行失败：{e}") })),
        }
    }
    let out = child.wait_with_output().map_err(|e| (if crate::i18n::en() { format!("Failed to read shell helper output: {e}") } else { format!("PowerShell 输出读取失败：{e}") }))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() { if stdout.is_empty() { crate::i18n::tr("PowerShell 执行失败").to_string() } else { stdout } } else { stderr });
    }
    Ok(stdout)
}

// ---------------- enumeration ----------------

pub fn refresh(cores: &[CpuCore]) -> DeviceView {
    let mut view = DeviceView::default();
    let script = concat!(
        "$list=@(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | ",
        "Where-Object { $_.Class -in @('Display','USB','Net','MEDIA','SCSIAdapter','HDC') } | ",
        "ForEach-Object { [pscustomobject]@{Status=[string]$_.Status; Class=[string]$_.Class; ",
        "Name=[string]$_.FriendlyName; InstanceId=[string]$_.InstanceId; Problem=[int]$_.Problem} }); ",
        "$nets=@(Get-NetAdapter -IncludeHidden -ErrorAction SilentlyContinue | ",
        "ForEach-Object { [pscustomobject]@{Name=[string]$_.Name; Pnp=[string]$_.PnpDeviceID; ",
        "Status=[string]$_.Status; Guid=[string]$_.InterfaceGuid} }); ",
        "[pscustomobject]@{devices=$list; nets=$nets} | ConvertTo-Json -Depth 4 -Compress"
    );
    let raw = match run_ps(script, 30) {
        Ok(r) => r,
        Err(e) => {
            view.error = e;
            view.backups = backup_count(&load_backups());
            return view;
        }
    };
    let doc: Value = match serde_json::from_str(raw.trim()) {
        Ok(v) => v,
        Err(e) => {
            view.error = (if crate::i18n::en() { format!("Failed to parse device list: {e}") } else { format!("解析设备列表失败：{e}") });
            view.backups = backup_count(&load_backups());
            return view;
        }
    };
    let raw_devices: Vec<Value> = match doc.get("devices") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(_)) => vec![doc["devices"].clone()],
        _ => Vec::new(),
    };
    let nets: Vec<Value> = match doc.get("nets") {
        Some(Value::Array(a)) => a.clone(),
        Some(Value::Object(_)) => vec![doc["nets"].clone()],
        _ => Vec::new(),
    };
    for item in &raw_devices {
        let instance = item["InstanceId"].as_str().unwrap_or("").to_string();
        if instance.is_empty() {
            continue;
        }
        let enum_path = format!("{ENUM}\\{instance}");
        let aff_path = format!("{enum_path}{AFFINITY_SUFFIX}");
        let msi_path = format!("{enum_path}{MSI_SUFFIX}");
        let policy = read_int(&aff_path, "DevicePolicy").unwrap_or(0);
        let mask = read_mask(&aff_path, "AssignmentSetOverride");
        let msi_capable = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(&msi_path, KEY_READ | KEY_WOW64_64KEY).is_ok();
        let msi_enabled = read_int(&msi_path, "MSISupported").map(|v| v == 1).unwrap_or(false);
        let class = item["Class"].as_str().unwrap_or("").to_string();
        let name = {
            let n = item["Name"].as_str().unwrap_or("").to_string();
            if n.is_empty() { instance.clone() } else { n }
        };
        let status = item["Status"].as_str().unwrap_or("").to_string();
        let problem = item["Problem"].as_i64().unwrap_or(0);
        let net = nets.iter().find(|n| {
            n["Pnp"].as_str().unwrap_or("").to_lowercase() == instance.to_lowercase()
        });
        let is_hd_audio = name.contains("HD Audio") || name.contains(HD_AUDIO_ZH);
        let role = if is_hd_audio {
            Some("Audio".to_string())
        } else {
            match class.as_str() {
                "Display" => Some("Gpu".to_string()),
                "USB" => Some("Usb".to_string()),
                "Net" => Some("Network".to_string()),
                "MEDIA" => Some("Audio".to_string()),
                _ => None,
            }
        };
        view.devices.push(DeviceInfo {
            instance_id: instance,
            name,
            class: class.clone(),
            working: status.eq_ignore_ascii_case("ok"),
            status,
            problem,
            disabled: problem == DISABLED_PROBLEM,
            msi_capable,
            msi_enabled,
            policy,
            affinity_mask: mask,
            has_affinity: policy == SPECIFIED_POLICY && mask != 0,
            storage: class == "SCSIAdapter" || class == "HDC",
            spread_policy: policy == SPREAD_POLICY,
            is_hd_audio,
            service: read_string(&enum_path, "Service").unwrap_or_default(),
            net_connected: match net {
                Some(n) => Some(n["Status"].as_str().unwrap_or("").eq_ignore_ascii_case("up")),
                None => if class == "Net" { Some(false) } else { None },
            },
            role,
        });
    }
    view.adapters = read_adapters(&nets, cores.len());
    view.loaded = true;
    view.error = String::new();
    view.backups = backup_count(&load_backups());
    view
}

fn read_adapters(nets: &[Value], cpu_count: usize) -> Vec<AdapterInfo> {
    let mut rows = Vec::new();
    let Ok(root) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(CLASS_KEY, KEY_READ | KEY_WOW64_64KEY) else {
        return rows;
    };
    for sub in root.enum_keys().flatten() {
        let path = format!("{CLASS_KEY}\\{sub}");
        let Some(guid) = read_string(&path, "NetCfgInstanceId") else {
            continue;
        };
        let net = nets.iter().find(|n| n["Guid"].as_str().unwrap_or("").eq_ignore_ascii_case(&guid));
        let name = net
            .and_then(|n| n["Name"].as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| guid.clone());
        let connected = net.map(|n| n["Status"].as_str().unwrap_or("").eq_ignore_ascii_case("up")).unwrap_or(false);
        let base_processor = read_int(&path, "*RssBaseProcNumber");
        let max_processors = read_int(&path, "*MaxRssProcessors");
        rows.push(AdapterInfo {
            id: guid,
            name,
            class_key_path: path,
            instance_id: net.and_then(|n| n["Pnp"].as_str()).unwrap_or("").to_string(),
            connected,
            base_processor,
            max_processors,
            base_min: if base_processor.is_some() { Some(0) } else { None },
            base_max: if base_processor.is_some() && cpu_count > 0 { Some(cpu_count as i64 - 1) } else { None },
        });
    }
    rows
}

// ---------------- guards ----------------

fn guard_affinity(d: &DeviceInfo) -> Option<String> {
    if d.storage {
        return Some(crate::i18n::tr("存储控制器只读，YGY 绝不修改其中断位置或禁用设备").to_string());
    }
    if d.spread_policy {
        return Some(crate::i18n::tr("驱动要求分散消息，不能写入固定中断核心").to_string());
    }
    if !d.working || d.disabled {
        return Some(crate::i18n::tr("设备当前未正常工作或已被禁用").to_string());
    }
    if d.class == "Net" && d.net_connected == Some(false) {
        return Some(crate::i18n::tr("网络适配器没有连接").to_string());
    }
    None
}

fn guard_msi(d: &DeviceInfo) -> Option<String> {
    if d.storage {
        return Some(crate::i18n::tr("存储控制器只读").to_string());
    }
    if !d.msi_capable {
        return Some(crate::i18n::tr("驱动未公开 MSI 设置").to_string());
    }
    if !d.working || d.disabled {
        return Some(crate::i18n::tr("设备当前未正常工作").to_string());
    }
    None
}

fn find_device<'a>(view: &'a DeviceView, instance_id: &str) -> Option<&'a DeviceInfo> {
    view.devices.iter().find(|d| d.instance_id == instance_id)
}

// ---------------- device writes ----------------

pub fn set_affinity(view: &DeviceView, doc: &mut Value, cores: &[CpuCore], instance_id: &str, mask: u64, restart: bool) -> Result<(), String> {
    if !winapi::is_admin() {
        return Err(crate::i18n::tr("修改设备中断需要管理员权限").to_string());
    }
    let device = find_device(view, instance_id).ok_or_else(|| crate::i18n::tr("设备不在当前设备列表中，请刷新").to_string())?;
    let path = format!("{ENUM}\\{instance_id}{AFFINITY_SUFFIX}");
    if mask != 0 {
        if let Some(err) = guard_affinity(device) {
            return Err(err);
        }
        let groups: std::collections::HashSet<u8> = cores.iter().map(|c| c.group).collect();
        if groups.len() > 1 {
            return Err(crate::i18n::tr("设备中断掩码不能跨处理器组；当前系统有多个处理器组").to_string());
        }
        let valid: u64 = cores
            .iter()
            .filter(|c| c.group == 0 && c.logical < 64)
            .fold(0u64, |acc, c| acc | (1u64 << c.logical));
        if mask & !valid != 0 {
            return Err(crate::i18n::tr("中断掩码包含当前不存在的逻辑 CPU").to_string());
        }
        backup_write(doc, "device", &format!("aff::{instance_id}::DevicePolicy"), &path, "DevicePolicy", json!(SPECIFIED_POLICY), 4)?;
        let bytes = mask.to_le_bytes().to_vec();
        backup_write(doc, "device", &format!("aff::{instance_id}::AssignmentSetOverride"), &path, "AssignmentSetOverride", json!(b64_encode(&bytes)), 3)?;
    } else {
        for name in ["AssignmentSetOverride", "DevicePolicy"] {
            let key = format!("aff::{instance_id}::{name}");
            restore_if_unchanged(doc, "device", &key);
        }
    }
    save_backups(doc);
    if restart {
        restart_device(view, instance_id)?;
    }
    Ok(())
}

pub fn set_msi(view: &DeviceView, doc: &mut Value, instance_id: &str, enabled: bool, restart: bool) -> Result<(), String> {
    if !winapi::is_admin() {
        return Err(crate::i18n::tr("修改设备 MSI 需要管理员权限").to_string());
    }
    let device = find_device(view, instance_id).ok_or_else(|| crate::i18n::tr("设备不在当前设备列表中，请刷新").to_string())?;
    if let Some(err) = guard_msi(device) {
        return Err(err);
    }
    let path = format!("{ENUM}\\{instance_id}{MSI_SUFFIX}");
    backup_write(doc, "device", &format!("msi::{instance_id}::MSISupported"), &path, "MSISupported", json!(if enabled { 1 } else { 0 }), 4)?;
    save_backups(doc);
    if restart {
        restart_device(view, instance_id)?;
    }
    Ok(())
}

pub fn restart_device(view: &DeviceView, instance_id: &str) -> Result<(), String> {
    if !winapi::is_admin() {
        return Err(crate::i18n::tr("重启设备需要管理员权限").to_string());
    }
    if let Some(d) = find_device(view, instance_id) {
        if d.storage {
            return Err(crate::i18n::tr("存储控制器只读").to_string());
        }
    }
    let quoted = instance_id.replace('\'', "''");
    let script = format!(
        "$d=Get-PnpDevice -InstanceId '{quoted}' -ErrorAction Stop; Disable-PnpDevice -InputObject $d -Confirm:$false -ErrorAction Stop; Start-Sleep -Milliseconds 300; Enable-PnpDevice -InputObject $d -Confirm:$false -ErrorAction Stop"
    );
    run_ps(&script, 30).map(|_| ())
}

pub fn set_device_enabled(view: &DeviceView, instance_id: &str, enabled: bool) -> Result<(), String> {
    if !winapi::is_admin() {
        return Err(crate::i18n::tr("启用或禁用设备需要管理员权限").to_string());
    }
    let device = find_device(view, instance_id).ok_or_else(|| crate::i18n::tr("设备不在当前设备列表中，请刷新").to_string())?;
    if device.storage {
        return Err(crate::i18n::tr("存储控制器只读，绝不能禁用").to_string());
    }
    let quoted = instance_id.replace('\'', "''");
    let verb = if enabled { "Enable-PnpDevice" } else { "Disable-PnpDevice" };
    let script = format!("Get-PnpDevice -InstanceId '{quoted}' -ErrorAction Stop | {verb} -Confirm:$false -ErrorAction Stop");
    run_ps(&script, 30).map(|_| ())
}

pub fn restore_device(view: &DeviceView, doc: &mut Value, instance_id: &str) -> Result<bool, String> {
    if !winapi::is_admin() {
        return Err(crate::i18n::tr("还原设备设置需要管理员权限").to_string());
    }
    let mut touched = false;
    for section in ["device"] {
        let keys: Vec<String> = doc
            .get(section)
            .and_then(|v| v.as_object())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for key in keys {
            if key.starts_with(&format!("aff::{instance_id}::")) || key.starts_with(&format!("msi::{instance_id}::")) {
                if restore_if_unchanged(doc, section, &key) {
                    touched = true;
                }
            }
        }
    }
    save_backups(doc);
    if touched {
        let _ = restart_device(view, instance_id);
    }
    Ok(touched)
}

// ---------------- network RSS ----------------

pub fn apply_rss(view: &DeviceView, doc: &mut Value, adapter_id: &str, base: i64, max: Option<i64>, restart: bool) -> Result<(), String> {
    if !winapi::is_admin() {
        return Err(crate::i18n::tr("修改 RSS 需要管理员权限").to_string());
    }
    let adapter = view
        .adapters
        .iter()
        .find(|a| a.id == adapter_id || a.name == adapter_id)
        .ok_or_else(|| crate::i18n::tr("找不到网络适配器，请刷新").to_string())?;
    if !adapter.connected {
        return Err(crate::i18n::tr("网络适配器没有连接").to_string());
    }
    if adapter.base_processor.is_none() {
        return Err(crate::i18n::tr("驱动没有公开 *RssBaseProcNumber").to_string());
    }
    if base < 0 || adapter.base_max.map(|m| base > m).unwrap_or(false) {
        return Err(crate::i18n::tr("起始核心超出驱动支持范围").to_string());
    }
    if let Some(m) = max {
        if m < 1 {
            return Err(crate::i18n::tr("RSS 处理器数量至少为 1").to_string());
        }
    }
    let path = &adapter.class_key_path;
    let base_kind = read_raw(path, "*RssBaseProcNumber").map(|r| vtype_num(&r.vtype)).unwrap_or(1);
    let base_value = if base_kind == 1 { json!(base.to_string()) } else { json!(base) };
    backup_write(doc, "rss", &format!("rss::{}::*RssBaseProcNumber", adapter.id), path, "*RssBaseProcNumber", base_value, base_kind)?;
    if let Some(m) = max {
        if adapter.max_processors.is_some() {
            let max_kind = read_raw(path, "*MaxRssProcessors").map(|r| vtype_num(&r.vtype)).unwrap_or(1);
            let max_value = if max_kind == 1 { json!(m.to_string()) } else { json!(m) };
            backup_write(doc, "rss", &format!("rss::{}::*MaxRssProcessors", adapter.id), path, "*MaxRssProcessors", max_value, max_kind)?;
        }
    }
    save_backups(doc);
    if restart {
        let name = adapter.name.replace('\'', "''");
        let script = format!("Restart-NetAdapter -Name '{name}' -Confirm:$false -ErrorAction Stop; Start-Sleep -Milliseconds 500");
        let _ = run_ps(&script, 30);
    }
    Ok(())
}

// ---------------- suggested layout ----------------

fn free_candidates(cores: &[CpuCore], game_mask: u64) -> Option<[u8; 4]> {
    let avail: Vec<&CpuCore> = cores.iter().filter(|c| c.available()).collect();
    let mut heads: Vec<&CpuCore> = Vec::new();
    for core in &avail {
        if core.group != 0 || core.logical >= 64 || core.logical == 0 {
            continue;
        }
        if game_mask & (1u64 << core.logical) != 0 {
            continue;
        }
        if let Some(pos) = heads.iter().position(|h| h.core == core.core) {
            if core.logical < heads[pos].logical {
                heads[pos] = core;
            }
        } else {
            heads.push(core);
        }
    }
    heads.sort_by(|a, b| b.logical.cmp(&a.logical));
    let mut candidates: Vec<&CpuCore> = heads;
    let classes: std::collections::HashSet<u8> = avail.iter().map(|c| c.efficiency).collect();
    if classes.len() > 1 {
        let top = classes.iter().cloned().max().unwrap_or(0);
        let preferred: Vec<&CpuCore> = candidates.iter().cloned().filter(|c| c.efficiency == top).collect();
        if !preferred.is_empty() {
            candidates = preferred;
        }
    }
    let cache_groups: std::collections::HashSet<String> = avail.iter().map(|c| c.cache_token()).collect();
    if cache_groups.len() > 1 {
        if let Some(zero_cache) = avail.iter().find(|c| c.group == 0 && c.logical == 0).map(|c| c.cache_token()) {
            candidates.retain(|c| c.cache_token() != zero_cache);
        }
    }
    if candidates.len() < 3 {
        return None;
    }
    let physical: std::collections::HashSet<u8> = avail.iter().map(|c| c.core).collect();
    let shared = physical.len() <= 6 || candidates.len() < 4;
    Some([
        candidates[0].logical,
        candidates[1].logical,
        candidates[2].logical,
        if shared { candidates[2].logical } else { candidates[3].logical },
    ])
}

fn layout_labels(row: &LayoutRow) -> (String, String, String) {
    let current = if row.current_mask != 0 {
        format!("CPU {}", 63 - row.current_mask.leading_zeros())
    } else {
        crate::i18n::tr("驱动程序默认").to_string()
    };
    let after = match row.cpu {
        Some(c) => format!("CPU {c}"),
        None => "—".to_string(),
    };
    let status = if let Some(skip) = &row.skip {
        (if crate::i18n::en() { format!("Skipped: {skip}") } else { format!("已跳过：{skip}") })
    } else if !row.needs_change {
        crate::i18n::tr("已设置").to_string()
    } else {
        crate::i18n::tr("建议更改").to_string()
    };
    (current, after, status)
}

pub fn plan_layout(view: &DeviceView, cores: &[CpuCore], game_mask: u64) -> LayoutPlan {
    let mapping = free_candidates(cores, game_mask);
    let mut rows = Vec::new();
    for device in &view.devices {
        let Some(role) = device.role.clone() else {
            continue;
        };
        if device.spread_policy {
            continue;
        }
        let cpu = mapping.map(|m| match role.as_str() {
            "Gpu" => m[0] as u32,
            "Usb" => m[1] as u32,
            "Network" => m[2] as u32,
            _ => m[3] as u32,
        });
        let mask = cpu.map(|c| 1u64 << c).unwrap_or(0);
        let skip = if !device.working || device.disabled {
            Some(crate::i18n::tr("设备已禁用或不工作").to_string())
        } else if role == "Network" && device.net_connected == Some(false) {
            Some(crate::i18n::tr("网络未连接").to_string())
        } else if device.storage {
            Some(crate::i18n::tr("存储控制器只读").to_string())
        } else {
            None
        };
        let needs_change = skip.is_none() && cpu.is_some() && device.affinity_mask != mask;
        let role_name = match role.as_str() {
            "Gpu" => crate::i18n::tr("显卡"),
            "Usb" => "USB".to_string(),
            "Network" => crate::i18n::tr("网络"),
            "Audio" => crate::i18n::tr("音频"),
            _ => role.clone(),
        };
        let mut row = LayoutRow {
            instance_id: device.instance_id.clone(),
            name: device.name.clone(),
            role,
            role_name,
            cpu,
            mask,
            current_mask: device.affinity_mask,
            needs_change,
            skip,
            current_label: String::new(),
            after_label: String::new(),
            status_label: String::new(),
        };
        let (a, b, c) = layout_labels(&row);
        row.current_label = a;
        row.after_label = b;
        row.status_label = c;
        rows.push(row);
    }
    LayoutPlan {
        rows,
        available: mapping.is_some(),
        reason: if mapping.is_some() { String::new() } else { crate::i18n::tr("可分配核心不足 3 个，或当前拓扑不支持建议布局").to_string() },
    }
}

pub fn apply_layout(view: &DeviceView, doc: &mut Value, cores: &[CpuCore], game_mask: u64, restart: bool) -> Result<(usize, usize, Vec<String>), String> {
    if !winapi::is_admin() {
        return Err(crate::i18n::tr("应用建议布局需要管理员权限").to_string());
    }
    let plan = plan_layout(view, cores, game_mask);
    if !plan.available {
        return Err(plan.reason);
    }
    let mut changed = 0;
    let mut restarted = 0;
    let mut failures: Vec<String> = Vec::new();
    for row in &plan.rows {
        if !row.needs_change || row.skip.is_some() {
            continue;
        }
        match set_affinity(view, doc, cores, &row.instance_id, row.mask, false) {
            Ok(()) => {
                changed += 1;
                if restart {
                    match restart_device(view, &row.instance_id) {
                        Ok(()) => restarted += 1,
                        Err(e) => failures.push(format!("{}: {e}", row.name)),
                    }
                }
            }
            Err(e) => failures.push(format!("{}: {e}", row.name)),
        }
    }
    Ok((changed, restarted, failures))
}
