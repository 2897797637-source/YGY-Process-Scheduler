//! Windows system tweaks with backup and rollback history (17 items, same names and
//! JSON history layout as the Python release).
#![allow(dead_code)]

use crate::store::{self, new_id, now_iso, read_json, write_json};
use crate::winapi;
use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::process::Command;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

const PROCESSOR_SUBGROUP: &str = "54533251-82be-4824-96c1-47b60b740d00";
const CORE_PARKING: &str = "0cc5b647-c1df-4637-891a-dec35c318583";
const IDLE_DISABLE: &str = "5d76a2ca-e8c0-402f-a133-2158492d58ad";
const USB_SUBGROUP: &str = "2a737441-1930-4402-8d77-b2bebba308a3";
const USB_SELECTIVE_SUSPEND: &str = "48e6b7a6-50f5-4782-a5d4-53bb8f07e226";
const NETWORK_CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
const GAMES_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile\Tasks\Games";
const DIRECTX_PREFS: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const GRAPHICS_DRIVERS: &str = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const PREFETCH_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters";
const POWER_THROTTLING_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Power\PowerThrottling";
const GAMEBAR_KEY: &str = r"Software\Microsoft\GameBar";
const DESKTOP_KEY: &str = r"Control Panel\Desktop";
const MSI_TAIL: &str = r"Device Parameters\Interrupt Management\MessageSignaledInterruptProperties";

pub struct TweakSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    pub guided: bool,
    pub uri: &'static str,
    pub admin: bool,
}

pub const SPECS: [TweakSpec; 17] = [
    TweakSpec { name: "GameMode", label: "Windows 游戏模式", desc: "允许 Windows 优先为游戏安排资源；默认开启。", guided: false, uri: "", admin: false },
    TweakSpec { name: "CoreParking", label: "CPU 核心停泊", desc: "开启后保持全部核心不休眠（100%），关闭时恢复停泊。", guided: false, uri: "", admin: true },
    TweakSpec { name: "CStates", label: "处理器 C-States", desc: "控制处理器空闲状态；关闭可能降低延迟并增加功耗。", guided: false, uri: "", admin: true },
    TweakSpec { name: "MemoryIntegrity", label: "内存完整性", desc: "由 Windows 安全中心管理；YGY 只显示状态并打开设置页。", guided: true, uri: "windowsdefender://coreisolation", admin: false },
    TweakSpec { name: "Hags", label: "硬件加速 GPU 计划", desc: "写入 HAGS 偏好，重启 Windows 后才生效。", guided: false, uri: "", admin: true },
    TweakSpec { name: "WindowedOptimizations", label: "窗口化游戏优化", desc: "切换 DirectX 全局 SwapEffectUpgradeEnable，保留其他 DirectX 设置。", guided: false, uri: "", admin: false },
    TweakSpec { name: "UsbSelectiveSuspend", label: "USB 选择性暂停", desc: "控制当前电源计划中的 USB 选择性暂停。", guided: false, uri: "", admin: true },
    TweakSpec { name: "PointerPrecision", label: "鼠标指针精确度", desc: "切换 Windows 鼠标加速，并写入当前用户鼠标参数。", guided: false, uri: "", admin: false },
    TweakSpec { name: "EthernetPowerSaving", label: "以太网节能", desc: "关闭/恢复网卡节能相关驱动属性（EEE / Green Ethernet）。", guided: false, uri: "", admin: true },
    TweakSpec { name: "InterruptModeration", label: "网卡中断节流", desc: "控制网卡中断节流属性；关闭可降低延迟。", guided: false, uri: "", admin: true },
    TweakSpec { name: "GpuMsiMode", label: "GPU MSI 模式", desc: "控制显卡消息信号中断；部分驱动需要重启。", guided: false, uri: "", admin: true },
    TweakSpec { name: "SysMain", label: "SysMain 服务", desc: "开启自动启动并运行，关闭则停止并禁用服务。", guided: false, uri: "", admin: true },
    TweakSpec { name: "Prefetch", label: "预读取", desc: "设置 EnablePrefetcher 为 3（应用与启动）或 0。", guided: false, uri: "", admin: true },
    TweakSpec { name: "PowerThrottling", label: "电源节流", desc: "开启表示关闭 Windows 节能节流（PowerThrottlingOff=1）。", guided: false, uri: "", admin: true },
    TweakSpec { name: "HighSchedulingCategory", label: "高调度类别", desc: "切换 MMCSS Games 任务的 Scheduled Category（High/Medium）。", guided: false, uri: "", admin: true },
    TweakSpec { name: "MenuShowDelay", label: "菜单显示延迟", desc: "切换当前用户菜单延迟（400 ms / 0 ms）。", guided: false, uri: "", admin: false },
    TweakSpec { name: "BackgroundRecording", label: "后台录制", desc: "由 Windows 游戏捕获设置管理；YGY 只显示状态并打开设置页。", guided: true, uri: "ms-settings:gaming-gamedvr", admin: false },
];

#[derive(Clone)]
pub struct TweakStatus {
    pub name: String,
    pub label: String,
    pub description: String,
    pub enabled: bool,
    pub available: bool,
    pub status_text: String,
    pub guided: bool,
    pub error: Option<String>,
}

impl TweakStatus {
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name, "label": self.label, "description": self.description,
            "enabled": self.enabled, "available": self.available, "statusText": self.status_text,
            "guided": self.guided, "error": self.error
        })
    }
}

fn canonical(name: &str) -> String {
    let low = name.trim().to_lowercase();
    SPECS
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(&low))
        .map(|s| s.name.to_string())
        .unwrap_or_else(|| name.to_string())
}

fn spec_of(name: &str) -> &'static TweakSpec {
    SPECS.iter().find(|s| s.name == name).unwrap_or(&SPECS[0])
}

// ---------------- registry helpers ----------------

fn root(hive: &str) -> RegKey {
    RegKey::predef(if hive == "HKLM" { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER })
}

fn open_read(hive: &str, path: &str) -> Option<RegKey> {
    root(hive).open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY).ok()
}

fn reg_raw(hive: &str, path: &str, name: &str) -> Option<RegValue> {
    open_read(hive, path)?.get_raw_value(name).ok()
}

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

fn decode(raw: &RegValue) -> Value {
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
        let s = String::from_utf16_lossy(&units);
        return json!(s.trim_end_matches('\0').to_string());
    }
    let mut hex = String::from("0x");
    for b in &raw.bytes {
        hex.push_str(&format!("{:02x}", b));
    }
    json!(hex)
}

fn encode(value: &Value, vtype: u32) -> Vec<u8> {
    match vtype {
        4 => (value.as_u64().or_else(|| value.as_i64().map(|v| v as u64)).unwrap_or(0) as u32).to_le_bytes().to_vec(),
        11 => value.as_u64().unwrap_or(0).to_le_bytes().to_vec(),
        3 => match value.as_str() {
            Some(s) => s.trim_start_matches("0x").as_bytes().chunks(2).filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect(),
            None => Vec::new(),
        },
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

fn reg_read_value(hive: &str, path: &str, name: &str) -> Option<(Value, u32)> {
    let raw = reg_raw(hive, path, name)?;
    let t = vtype_num(&raw.vtype);
    Some((decode(&raw), t))
}

fn reg_int(hive: &str, path: &str, name: &str) -> Option<i64> {
    let (v, _) = reg_read_value(hive, path, name)?;
    match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn reg_string(hive: &str, path: &str, name: &str) -> Option<String> {
    let (v, _) = reg_read_value(hive, path, name)?;
    v.as_str().map(|s| s.to_string())
}

fn write_registry(hive: &str, path: &str, name: &str, value: Value, vtype: u32, backups: Option<&mut Vec<Value>>) -> Result<(), String> {
    let existing = reg_read_value(hive, path, name);
    if let Some(b) = backups {
        let (exists, old_value, old_type) = match existing {
            Some((v, t)) => (true, v, t),
            None => (false, Value::Null, 0),
        };
        b.push(json!({"kind": "registry", "hive": hive, "path": path, "name": name, "exists": exists, "value": old_value, "type": old_type}));
    }
    let key = root(hive)
        .create_subkey_with_flags(path, KEY_SET_VALUE | KEY_WOW64_64KEY)
        .map(|(k, _)| k)
        .map_err(|e| (if crate::i18n::en() { format!("Cannot open registry key {path}: {e}") } else { format!("无法打开注册表键 {path}：{e}") }))?;
    let raw = RegValue { bytes: encode(&value, vtype), vtype: vtype_from(vtype) };
    key.set_raw_value(name, &raw).map_err(|e| (if crate::i18n::en() { format!("Failed to write registry value: {e}") } else { format!("写入注册表值失败：{e}") }))
}

fn restore_registry(item: &Value) -> Result<(), String> {
    let hive = item["hive"].as_str().unwrap_or("HKLM");
    let path = item["path"].as_str().unwrap_or("");
    let name = item["name"].as_str().unwrap_or("");
    let exists = item["exists"].as_bool().unwrap_or(false);
    if exists {
        let vtype = item["type"].as_u64().unwrap_or(1) as u32;
        let key = root(hive)
            .create_subkey_with_flags(path, KEY_SET_VALUE | KEY_WOW64_64KEY)
            .map(|(k, _)| k)
            .map_err(|e| e.to_string())?;
        let raw = RegValue { bytes: encode(&item["value"], vtype), vtype: vtype_from(vtype) };
        key.set_raw_value(name, &raw).map_err(|e| e.to_string())?;
    } else if let Ok(key) = root(hive).open_subkey_with_flags(path, KEY_SET_VALUE | KEY_WOW64_64KEY) {
        let _ = key.delete_value(name);
    }
    Ok(())
}

// ---------------- external tools ----------------

fn run_tool(program: &str, args: &[&str]) -> Result<(i32, String), String> {
    let out = Command::new(program)
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| (if crate::i18n::en() { format!("Cannot start {program}: {e}") } else { format!("无法启动 {program}：{e}") }))?;
    let mut text = winapi::decode_oem(&out.stdout);
    text.push_str(&winapi::decode_oem(&out.stderr));
    Ok((out.status.code().unwrap_or(-1), text))
}

fn last_hex8(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    let mut last = None;
    let mut i = 0usize;
    while i + 10 <= bytes.len() {
        if bytes[i] == b'0' && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X') && bytes[i + 2..i + 10].iter().all(|b| b.is_ascii_hexdigit()) {
            if let Ok(s) = std::str::from_utf8(&bytes[i + 2..i + 10]) {
                if let Ok(v) = u32::from_str_radix(s, 16) {
                    last = Some(v);
                }
            }
            i += 10;
        } else {
            i += 1;
        }
    }
    last
}

fn power_read(guid: &str) -> Option<u32> {
    let subgroup = if guid == CORE_PARKING || guid == IDLE_DISABLE { PROCESSOR_SUBGROUP } else { USB_SUBGROUP };
    let (code, out) = run_tool("powercfg.exe", &["/query", "SCHEME_CURRENT", subgroup, guid]).ok()?;
    if code != 0 {
        return None;
    }
    last_hex8(&out)
}

fn power_write(subgroup: &str, guid: &str, value: u32) -> Result<(), String> {
    let text = value.to_string();
    let (c1, o1) = run_tool("powercfg.exe", &["/setacvalueindex", "SCHEME_CURRENT", subgroup, guid, &text])?;
    if c1 != 0 {
        return Err(if crate::i18n::en() { format!("powercfg failed to write the power setting: {}", o1.trim()) } else { format!("powercfg 未能写入电源设置：{}", o1.trim()) });
    }
    let (c2, o2) = run_tool("powercfg.exe", &["/setactive", "SCHEME_CURRENT"])?;
    if c2 != 0 {
        return Err(if crate::i18n::en() { format!("powercfg failed to activate the power plan: {}", o2.trim()) } else { format!("powercfg 未能激活电源计划：{}", o2.trim()) });
    }
    Ok(())
}

struct RegTarget {
    path: String,
    name: String,
    value: i64,
    vtype: u32,
}

fn adapters(names: &[&str]) -> Vec<RegTarget> {
    let mut out = Vec::new();
    let Some(root_key) = open_read("HKLM", NETWORK_CLASS) else {
        return out;
    };
    for sub in root_key.enum_keys().flatten() {
        let path = format!("{}\\{}", NETWORK_CLASS, sub);
        if reg_int("HKLM", &path, "*IfType") != Some(6) {
            continue;
        }
        let Some(ch) = reg_int("HKLM", &path, "Characteristics") else {
            continue;
        };
        if ch & 0x4 == 0 {
            continue;
        }
        for name in names {
            if let Some((v, t)) = reg_read_value("HKLM", &path, name) {
                if let Some(n) = v.as_i64() {
                    out.push(RegTarget { path: path.clone(), name: (*name).to_string(), value: n, vtype: t });
                }
            }
        }
    }
    out
}

fn gpu_targets() -> Vec<RegTarget> {
    let mut out = Vec::new();
    let Some(pci) = open_read("HKLM", r"SYSTEM\CurrentControlSet\Enum\PCI") else {
        return out;
    };
    for ven in pci.enum_keys().flatten() {
        let ven_path = format!(r"SYSTEM\CurrentControlSet\Enum\PCI\{}", ven);
        let Some(ven_key) = open_read("HKLM", &ven_path) else {
            continue;
        };
        for inst in ven_key.enum_keys().flatten() {
            let path = format!(r"{}\{}\{}", ven_path, inst, MSI_TAIL);
            if let Some((v, t)) = reg_read_value("HKLM", &path, "MSISupported") {
                if let Some(n) = v.as_i64() {
                    out.push(RegTarget { path, name: "MSISupported".to_string(), value: n, vtype: t });
                }
            }
        }
    }
    out
}

fn sysmain_state() -> Option<(String, bool)> {
    let (c1, o1) = run_tool("sc.exe", &["query", "SysMain"]).ok()?;
    let (c2, o2) = run_tool("sc.exe", &["qc", "SysMain"]).ok()?;
    if c1 != 0 || c2 != 0 {
        return None;
    }
    let up1 = o1.to_uppercase();
    let up2 = o2.to_uppercase();
    let running = up1.contains("RUNNING");
    let start = if up2.contains("AUTO_START") {
        "AUTO_START"
    } else if up2.contains("DISABLED") {
        "DISABLED"
    } else {
        "DEMAND_START"
    };
    Some((start.to_string(), running))
}

fn sysmain_set(start: &str, running: bool) -> Result<(), String> {
    let sc_start = match start {
        "AUTO_START" => "auto",
        "DISABLED" => "disabled",
        "DEMAND_START" => "demand",
        _ => "auto",
    };
    let (code, _out) = run_tool("sc.exe", &["config", "SysMain", "start=", sc_start])?;
    if code != 0 {
        return Err(crate::i18n::tr("Windows 未接受 SysMain 启动配置").to_string());
    }
    let current_running = sysmain_state().map(|(_, r)| r).unwrap_or(false);
    if running {
        if !current_running {
            let _ = run_tool("sc.exe", &["start", "SysMain"]);
        }
    } else if current_running {
        let _ = run_tool("sc.exe", &["stop", "SysMain"]);
    }
    Ok(())
}

fn pointer_values() -> (i32, i32, i32) {
    let mut values = [0i32; 3];
    let ok = unsafe { winapi::SystemParametersInfoW(0x0003, 0, values.as_mut_ptr() as *mut _, 0) };
    if ok == 0 {
        (6, 10, 1)
    } else {
        (values[0], values[1], values[2])
    }
}

fn pointer_read() -> bool {
    if let Some((v, _)) = reg_read_value("HKCU", r"Control Panel\Mouse", "MouseSpeed") {
        let parsed = match &v {
            Value::String(s) => s.trim().parse::<i64>().ok(),
            Value::Number(n) => n.as_i64(),
            _ => None,
        };
        if let Some(n) = parsed {
            return n != 0;
        }
    }
    pointer_values().2 != 0
}

// ---------------- public API ----------------

pub fn status(name: &str) -> TweakStatus {
    let name = canonical(name);
    let spec = spec_of(&name);
    let mut st = TweakStatus {
        name: name.clone(),
        label: crate::i18n::tr(spec.label),
        description: crate::i18n::tr(spec.desc),
        enabled: false,
        available: true,
        status_text: String::new(),
        guided: spec.guided,
        error: None,
    };
    match name.as_str() {
        "GameMode" => {
            st.enabled = reg_int("HKCU", GAMEBAR_KEY, "AutoGameModeEnabled").unwrap_or(1) != 0;
        }
        "CoreParking" => match power_read(CORE_PARKING) {
            Some(v) => st.enabled = v >= 100,
            None => {
                st.available = false;
                st.error = Some(crate::i18n::tr("无法读取当前电源计划").to_string());
            }
        },
        "CStates" => match power_read(IDLE_DISABLE) {
            Some(v) => st.enabled = v == 0,
            None => {
                st.available = false;
                st.error = Some(crate::i18n::tr("无法读取当前电源计划").to_string());
            }
        },
        "MemoryIntegrity" => {
            let mut found = reg_int("HKLM", r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity", "Enabled");
            if found.is_none() {
                found = reg_int("HKLM", r"SYSTEM\CurrentControlSet\Control\CI\State", "HVCIEnabled");
            }
            match found {
                Some(v) => {
                    st.available = true;
                    st.enabled = v == 1;
                }
                None => {
                    st.available = false;
                    st.error = Some(crate::i18n::tr("Windows 未公开内存完整性状态").to_string());
                }
            }
            st.guided = true;
        }
        "Hags" => {
            let v = reg_int("HKLM", GRAPHICS_DRIVERS, "HwSchMode");
            st.available = matches!(v, Some(1) | Some(2));
            st.enabled = v == Some(2);
            if st.available {
                st.status_text = crate::i18n::tr("更改后需要重启 Windows").to_string();
            }
        }
        "WindowedOptimizations" => {
            let text = reg_string("HKCU", DIRECTX_PREFS, "DirectXUserGlobalSettings").unwrap_or_default();
            st.enabled = text.split(';').any(|p| p.trim() == "SwapEffectUpgradeEnable=1");
        }
        "UsbSelectiveSuspend" => match power_read(USB_SELECTIVE_SUSPEND) {
            Some(v) => st.enabled = v != 0,
            None => {
                st.available = false;
                st.error = Some(crate::i18n::tr("无法读取 USB 电源设置").to_string());
            }
        },
        "PointerPrecision" => st.enabled = pointer_read(),
        "EthernetPowerSaving" => {
            let targets = adapters(&["*EEE", "AdvancedEEE", "EnableGreenEthernet", "PowerSavingMode"]);
            st.available = !targets.is_empty();
            st.enabled = st.available && targets.iter().all(|t| t.value == 0);
            if !st.available {
                st.error = Some(crate::i18n::tr("未找到支持的以太网驱动属性").to_string());
            }
        }
        "InterruptModeration" => {
            let targets = adapters(&["*InterruptModeration"]);
            st.available = !targets.is_empty();
            st.enabled = st.available && targets.iter().all(|t| t.value == 0);
            if !st.available {
                st.error = Some(crate::i18n::tr("未找到网卡中断节流属性").to_string());
            }
        }
        "GpuMsiMode" => {
            let targets = gpu_targets();
            st.available = !targets.is_empty();
            st.enabled = st.available && targets.iter().all(|t| t.value == 1);
            if !st.available {
                st.error = Some(crate::i18n::tr("未找到支持 MSI 的显卡设备").to_string());
            }
        }
        "SysMain" => match sysmain_state() {
            Some((start, _)) => {
                st.available = true;
                st.enabled = start != "DISABLED";
            }
            None => {
                st.available = false;
                st.error = Some(crate::i18n::tr("无法读取 SysMain 服务状态").to_string());
            }
        },
        "Prefetch" => {
            let v = reg_int("HKLM", PREFETCH_KEY, "EnablePrefetcher");
            st.available = matches!(v, Some(0..=3));
            st.enabled = matches!(v, Some(x) if x != 0);
            if !st.available {
                st.error = Some(crate::i18n::tr("Prefetch 注册表值缺失或无效").to_string());
            }
        }
        "PowerThrottling" => {
            st.enabled = reg_int("HKLM", POWER_THROTTLING_KEY, "PowerThrottlingOff").unwrap_or(0) == 1;
        }
        "HighSchedulingCategory" => {
            let text = reg_string("HKLM", GAMES_KEY, "Scheduling Category");
            st.available = matches!(&text, Some(t) if !t.trim().is_empty());
            st.enabled = st.available && text.as_deref().map(|t| t.trim().eq_ignore_ascii_case("high")).unwrap_or(false);
            if !st.available {
                st.error = Some(crate::i18n::tr("MMCSS Games 调度类别不存在").to_string());
            }
        }
        "MenuShowDelay" => {
            let raw = reg_read_value("HKCU", DESKTOP_KEY, "MenuShowDelay");
            let delay = match raw {
                None => 400,
                Some((Value::String(s), _)) => match s.trim().parse::<i64>() {
                    Ok(n) => n,
                    Err(_) => {
                        st.available = false;
                        st.error = Some(crate::i18n::tr("MenuShowDelay 注册表值无效").to_string());
                        return st;
                    }
                },
                Some((Value::Number(n), _)) => n.as_i64().unwrap_or(400),
                Some(_) => {
                    st.available = false;
                    st.error = Some(crate::i18n::tr("MenuShowDelay 注册表值无效").to_string());
                    return st;
                }
            };
            st.enabled = delay > 0;
        }
        "BackgroundRecording" => {
            let policy = reg_int("HKLM", r"SOFTWARE\Policies\Microsoft\Windows\GameDVR", "AllowGameDVR");
            if policy == Some(0) {
                st.status_text = crate::i18n::tr("已被 Windows 策略禁用").to_string();
            } else {
                let cap = reg_int("HKCU", r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled");
                let dvr = reg_int("HKCU", r"System\GameConfigStore", "GameDVR_Enabled");
                let hist = reg_int("HKCU", r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "HistoricalCaptureEnabled");
                if cap == Some(0) || dvr == Some(0) || hist == Some(0) {
                    st.status_text = crate::i18n::tr("已禁用").to_string();
                } else if cap == Some(1) && dvr == Some(1) && hist == Some(1) {
                    st.status_text = crate::i18n::tr("已启用").to_string();
                } else {
                    st.status_text = crate::i18n::tr("未知（请在 Windows 捕获设置中确认）").to_string();
                }
            }
            st.guided = true;
        }
        _ => {
            st.available = false;
            st.error = Some((if crate::i18n::en() { format!("Unknown system tweak: {name}") } else { format!("未知系统微调：{name}") }));
        }
    }
    st
}

pub fn list() -> Vec<TweakStatus> {
    SPECS.iter().map(|s| status(s.name)).collect()
}

pub fn open_settings(name: &str) -> Result<(), String> {
    let name = canonical(name);
    let spec = spec_of(&name);
    if spec.uri.is_empty() {
        return Err(crate::i18n::tr("此微调没有对应的 Windows 设置页").to_string());
    }
    if winapi::shell_open(spec.uri) {
        Ok(())
    } else {
        Err(crate::i18n::tr("Windows 未能打开设置页").to_string())
    }
}

pub fn set_tweak(name: &str, enabled: bool) -> Result<TweakStatus, String> {
    let name = canonical(name);
    if !SPECS.iter().any(|s| s.name == name) {
        return Err((if crate::i18n::en() { format!("Unknown system tweak: {name}") } else { format!("未知系统微调：{name}") }));
    }
    if name == "MemoryIntegrity" || name == "BackgroundRecording" {
        return Err(crate::i18n::tr("此项由 Windows 设置管理，请使用“打开 Windows 设置”").to_string());
    }
    let spec = spec_of(&name);
    if spec.admin && !winapi::is_admin() {
        return Err(crate::i18n::tr("此项需要管理员权限；请以管理员身份运行 YGY").to_string());
    }
    let before = status(&name);
    let mut pending: Vec<Value> = Vec::new();
    let mut apply = || -> Result<(), String> {
        match name.as_str() {
            "GameMode" => write_registry("HKCU", GAMEBAR_KEY, "AutoGameModeEnabled", json!(if enabled { 1 } else { 0 }), 4, Some(&mut pending))?,
            "CoreParking" => {
                let original = power_read(CORE_PARKING).ok_or_else(|| crate::i18n::tr("无法读取核心停泊设置").to_string())?;
                pending.push(json!({"kind": "power", "subgroup": PROCESSOR_SUBGROUP, "guid": CORE_PARKING, "value": original}));
                let value = if enabled { 100 } else if original < 100 { original } else { 10 };
                power_write(PROCESSOR_SUBGROUP, CORE_PARKING, value)?;
            }
            "CStates" => {
                let original = power_read(IDLE_DISABLE).ok_or_else(|| crate::i18n::tr("无法读取 C-States 设置").to_string())?;
                pending.push(json!({"kind": "power", "subgroup": PROCESSOR_SUBGROUP, "guid": IDLE_DISABLE, "value": original}));
                power_write(PROCESSOR_SUBGROUP, IDLE_DISABLE, if enabled { 0 } else { 1 })?;
            }
            "Hags" => write_registry("HKLM", GRAPHICS_DRIVERS, "HwSchMode", json!(if enabled { 2 } else { 1 }), 4, Some(&mut pending))?,
            "WindowedOptimizations" => {
                let current = reg_string("HKCU", DIRECTX_PREFS, "DirectXUserGlobalSettings").unwrap_or_default();
                let mut pairs: Vec<String> = current.split(';').filter(|p| !p.is_empty()).map(|p| p.to_string()).collect();
                let value = if enabled { "SwapEffectUpgradeEnable=1" } else { "SwapEffectUpgradeEnable=0" };
                match pairs.iter().position(|p| p.trim().starts_with("SwapEffectUpgradeEnable=")) {
                    Some(i) => pairs[i] = value.to_string(),
                    None => pairs.insert(0, value.to_string()),
                }
                let joined = format!("{};", pairs.join(";"));
                write_registry("HKCU", DIRECTX_PREFS, "DirectXUserGlobalSettings", json!(joined), 1, Some(&mut pending))?;
            }
            "UsbSelectiveSuspend" => {
                let original = power_read(USB_SELECTIVE_SUSPEND).ok_or_else(|| crate::i18n::tr("无法读取 USB 选择性暂停设置").to_string())?;
                pending.push(json!({"kind": "power", "subgroup": USB_SUBGROUP, "guid": USB_SELECTIVE_SUSPEND, "value": original}));
                power_write(USB_SUBGROUP, USB_SELECTIVE_SUSPEND, if enabled { 1 } else { 0 })?;
            }
            "PointerPrecision" => {
                let params = pointer_values();
                let desired = if enabled {
                    (if params.0 > 0 { params.0 } else { 6 }, if params.1 > 0 { params.1 } else { 10 }, if params.2 > 0 { params.2 } else { 1 })
                } else {
                    (0, 0, 0)
                };
                for (reg_name, reg_value) in [("MouseThreshold1", desired.0), ("MouseThreshold2", desired.1), ("MouseSpeed", desired.2)] {
                    write_registry("HKCU", r"Control Panel\Mouse", reg_name, json!(reg_value.to_string()), 1, Some(&mut pending))?;
                }
                let mut data = [desired.0, desired.1, desired.2];
                let ok = unsafe { winapi::SystemParametersInfoW(0x0004, 0, data.as_mut_ptr() as *mut _, 0x02) };
                if ok == 0 {
                    return Err(crate::i18n::tr("Windows 未能立即应用鼠标参数").to_string());
                }
            }
            "EthernetPowerSaving" | "InterruptModeration" => {
                let names: &[&str] = if name == "EthernetPowerSaving" {
                    &["*EEE", "AdvancedEEE", "EnableGreenEthernet", "PowerSavingMode"]
                } else {
                    &["*InterruptModeration"]
                };
                let targets = adapters(names);
                if targets.is_empty() {
                    return Err(crate::i18n::tr("未找到支持的网卡驱动属性").to_string());
                }
                for t in targets {
                    let wanted = if enabled { 0 } else { 1 };
                    write_registry("HKLM", &t.path, &t.name, json!(wanted), t.vtype, Some(&mut pending))?;
                }
            }
            "GpuMsiMode" => {
                let targets = gpu_targets();
                if targets.is_empty() {
                    return Err(crate::i18n::tr("未找到支持 MSI 的显卡设备").to_string());
                }
                for t in targets {
                    write_registry("HKLM", &t.path, &t.name, json!(if enabled { 1 } else { 0 }), t.vtype, Some(&mut pending))?;
                }
            }
            "SysMain" => {
                let (start, running) = sysmain_state().ok_or_else(|| crate::i18n::tr("无法读取 SysMain 服务状态").to_string())?;
                pending.push(json!({"kind": "service", "name": "SysMain", "state": {"start": start, "running": running}}));
                sysmain_set(if enabled { "AUTO_START" } else { "DISABLED" }, enabled)?;
            }
            "Prefetch" => write_registry("HKLM", PREFETCH_KEY, "EnablePrefetcher", json!(if enabled { 3 } else { 0 }), 4, Some(&mut pending))?,
            "PowerThrottling" => write_registry("HKLM", POWER_THROTTLING_KEY, "PowerThrottlingOff", json!(if enabled { 1 } else { 0 }), 4, Some(&mut pending))?,
            "HighSchedulingCategory" => write_registry("HKLM", GAMES_KEY, "Scheduling Category", json!(if enabled { "High" } else { "Medium" }), 1, Some(&mut pending))?,
            "MenuShowDelay" => write_registry("HKCU", DESKTOP_KEY, "MenuShowDelay", json!(if enabled { "400" } else { "0" }), 1, Some(&mut pending))?,
            _ => return Err((if crate::i18n::en() { format!("Unknown system tweak: {name}") } else { format!("未知系统微调：{name}") })),
        }
        Ok(())
    };
    let outcome = apply();
    drop(apply);
    if let Err(e) = outcome {
        rollback(&pending);
        return Err(e);
    }
    let after = status(&name);
    let ok = match name.as_str() {
        "Hags" | "GpuMsiMode" | "EthernetPowerSaving" | "InterruptModeration" => after.enabled == enabled,
        _ => after.enabled == enabled && after.available,
    };
    if !ok {
        rollback(&pending);
        return Err(after.error.clone().unwrap_or_else(|| crate::i18n::tr("Windows 未确认微调状态").to_string()));
    }
    let mut history = load_history();
    history.push(json!({
        "id": new_id(), "tweak": name, "title": spec.label, "time": now_iso(),
        "previous": before.to_json(), "desired": enabled, "backups": pending, "restored": false
    }));
    if history.len() > 200 {
        let excess = history.len() - 200;
        history.drain(0..excess);
    }
    save_history(&history)?;
    Ok(after)
}

pub fn load_history() -> Vec<Value> {
    read_json(&store::tweak_history_path())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

pub fn save_history(history: &[Value]) -> Result<(), String> {
    write_json(&store::tweak_history_path(), &Value::Array(history.to_vec()))
}

fn rollback(backups: &[Value]) {
    for item in backups.iter().rev() {
        let _ = apply_backup(item);
    }
}

fn apply_backup(item: &Value) -> Result<(), String> {
    match item["kind"].as_str().unwrap_or("") {
        "registry" => restore_registry(item),
        "power" => {
            let subgroup = item["subgroup"].as_str().unwrap_or("");
            let guid = item["guid"].as_str().unwrap_or("");
            let value = item["value"].as_u64().unwrap_or(0) as u32;
            power_write(subgroup, guid, value)
        }
        "service" => {
            let start = item["state"]["start"].as_str().unwrap_or("AUTO_START");
            let running = item["state"]["running"].as_bool().unwrap_or(true);
            sysmain_set(start, running)
        }
        other => Err((if crate::i18n::en() { format!("Unsupported backup type: {other}") } else { format!("不支持的备份类型：{other}") })),
    }
}

pub fn restore(entry_id: Option<&str>) -> Result<usize, String> {
    let mut history = load_history();
    let mut restored = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let mut matched_any = false;
    for rec in history.iter_mut().rev() {
        if rec["restored"].as_bool().unwrap_or(false) {
            continue;
        }
        if let Some(id) = entry_id {
            if rec["id"].as_str() != Some(id) {
                continue;
            }
        }
        matched_any = true;
        let backups = rec["backups"].as_array().cloned().unwrap_or_default();
        let mut failure: Option<String> = None;
        for item in backups.iter().rev() {
            if let Err(e) = apply_backup(item) {
                failure = Some(e);
            }
        }
        match failure {
            Some(e) => failures.push(format!("{}: {}", rec["title"].as_str().unwrap_or("?"), e)),
            None => {
                rec["restored"] = json!(true);
                rec["restoredAt"] = json!(now_iso());
                restored += 1;
            }
        }
    }
    if entry_id.is_some() && !matched_any {
        return Err(crate::i18n::tr("找不到可还原的微调记录").to_string());
    }
    save_history(&history)?;
    if !failures.is_empty() {
        return Err(if crate::i18n::en() { format!("The following items could not be restored: {}", failures.join("；")) } else { format!("以下项目未能还原：{}", failures.join("；")) });
    }
    Ok(restored)
}

pub fn pending_restore_count() -> usize {
    load_history().iter().filter(|r| !r["restored"].as_bool().unwrap_or(false)).count()
}
