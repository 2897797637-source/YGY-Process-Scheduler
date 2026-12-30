//! Background worker: samples processes, runs the scheduler engine and Game Boost,
//! executes UI commands and publishes immutable snapshots to the egui thread.
#![allow(dead_code)]

use crate::engine::{self, Engine, GameBoost, GbView, PowerPlan, ProcRow, Rule};
use crate::interrupts::{self, DeviceView, LayoutPlan};
use crate::store::{self, ActivityEntry, Mask, Settings};
use crate::tweaks::{self, TweakStatus};
use crate::winapi::{self, CpuCore, ProcessorPerf};
use eframe::egui;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Cmd {
    ToggleRunning,
    SetTweak { name: String, enabled: bool },
    RestoreTweaks(Option<String>),
    OpenTweakSettings(String),
    RefreshTweaks,
    SetAwake(String),
    SetGameBoost {
        enabled: Option<bool>,
        auto_enable: Option<bool>,
        mode: Option<String>,
        above_normal: Option<bool>,
        suppress: Option<bool>,
        manual: Option<String>,
        excluded: Option<String>,
        background: Option<String>,
        apo: Option<String>,
    },
    AddRule(Rule),
    UpdateRule { index: usize, rule: Rule },
    DeleteRule(usize),
    ReloadRules,
    ApplyRulesNow,
    SetPowerPlan(String),
    RestorePowerPlan,
    DeletePowerPlan(String),
    ImportPowerPlan(String),
    SetDefaultPowerPlan(String),
    RefreshPower,
    EmbeddedPlan(String),
    AddPowerLink { target: String, plan: String },
    MovePowerLink { index: usize, up: bool },
    RemovePowerLink(usize),
    StartPowerLinks,
    StopPowerLinks,
    MeasureInterrupts(f32),
    SetInterruptBaseline,
    RefreshDevices,
    PreviewDeviceLayout,
    ApplyDeviceLayout { restart: bool },
    DeviceSetAffinity { instance_id: String, mask: u64 },
    DeviceToggleMsi { instance_id: String },
    DeviceToggleEnabled { instance_id: String },
    DeviceRestart(String),
    DeviceRestore(String),
    DevicesRestoreAll,
    ApplyRss { adapter_id: String, base: i64, max: Option<i64> },
    ApplyProcess {
        pid: u32,
        birth: u64,
        name: String,
        priority: Option<i64>,
        memory_priority: Option<i64>,
        io_priority: Option<i64>,
        efficiency: Option<i64>,
        cpu: String,
        selection: String,
        assignment: String,
    },
    UndoProcess { pid: u32, birth: u64 },
    SaveMask { name: String, description: String, tokens: Vec<String> },
    DuplicateMask(String),
    DeleteMask(String),
    SetDefaultMask(String),
    RefreshMasks,
    RecordBaseline,
    ClearBaseline,
    ExportMetrics,
    ExportActivity,
    SampleNow,
    ClearActivity,
    ResetSettings,
    ExportSettings,
    ImportSettings(String),
    OpenSettingsFile,
    OpenDataDir,
    SetStartup { enabled: bool, resume: bool },
    QuitAndRestore,
    SetPollInterval(u32),
    HideToTray,
    SetTraySettings { close_to_tray: bool, show_tray_icon: bool },
    SetLanguage(String),
}

#[derive(Clone, Copy, Default)]
pub struct MetricStats {
    pub count: u32,
    pub mean: f64,
    pub peak: f64,
}

#[derive(Clone)]
pub struct BaselineView {
    pub from: String,
    pub to: String,
    pub count: u32,
    pub cpu: MetricStats,
    pub memory: MetricStats,
    pub dpc: MetricStats,
    pub isr: MetricStats,
    pub rate: MetricStats,
}

impl Default for BaselineView {
    fn default() -> Self {
        BaselineView {
            from: String::new(),
            to: String::new(),
            count: 0,
            cpu: MetricStats::default(),
            memory: MetricStats::default(),
            dpc: MetricStats::default(),
            isr: MetricStats::default(),
            rate: MetricStats::default(),
        }
    }
}

#[derive(Clone)]
pub struct IntCpuRow {
    pub token: String,
    pub cpu: u32,
    pub isr: f32,
    pub dpc: f32,
    pub latency: f32,
    pub rate: f32,
    pub busy: f32,
    pub program: f32,
    pub driver_share: f32,
    pub delta: Option<f32>,
    pub status: String,
}

#[derive(Clone)]
pub struct IntMeasure {
    pub time: String,
    pub seconds: f32,
    pub cpus: Vec<IntCpuRow>,
    pub total_latency: f32,
    pub total_rate: f32,
    pub latency_delta: Option<f32>,
    pub latency_status: String,
    pub rate_delta: Option<f32>,
    pub rate_status: String,
    pub busiest_cpu: Option<String>,
    pub hot: Option<(String, f32, f32)>,
    pub has_baseline: bool,
    pub top_driver: String,
    pub driver_error: String,
}

struct MeasureRun {
    seconds: f32,
    elapsed: f32,
    samples: Vec<Vec<(f32, f32, f32, f32)>>,
}

fn cpu_driver_split(busy: f32, isr: f32, dpc: f32) -> (f32, f32) {
    let busy = busy.max(0.0);
    let mut driver = (isr.max(0.0) + dpc.max(0.0)).max(0.0);
    let mut program = (busy - driver).max(0.0);
    if driver > busy && busy > 0.0 {
        driver = busy;
        program = 0.0;
    }
    (program, driver)
}

#[derive(Clone)]
pub struct PowerLink {
    pub target: String,
    pub plan: String,
}

#[derive(Clone)]
pub struct EmbeddedPlanView {
    pub key: String,
    pub name: String,
    pub vendor: String,
    pub description: String,
    pub installed: bool,
    pub active: bool,
    pub guid: Option<String>,
    pub recommended: bool,
}

#[derive(Clone)]
struct Sample {
    time: String,
    cpu: f64,
    memory: f64,
    dpc: f64,
    isr: f64,
    rate: f64,
}

#[derive(Clone)]
struct DirectRecord {
    pid: u32,
    birth: u64,
    name: String,
    field: String,
    original: winapi::FieldValue,
    applied: winapi::FieldValue,
}

#[derive(Clone)]
pub struct InterruptRow {
    pub cpu: usize,
    pub load: f32,
    pub dpc: f32,
    pub isr: f32,
    pub rate: f32,
}

#[derive(Clone)]
pub struct Snapshot {
    pub seq: u64,
    pub processes: Vec<ProcRow>,
    pub cores: Vec<CpuCore>,
    pub topology_error: String,
    pub cpu_total: Option<f32>,
    pub cpu_history: Vec<f32>,
    pub mem_history: Vec<f32>,
    pub mem_percent: Option<f32>,
    pub mem_used_mb: f64,
    pub mem_total_mb: f64,
    pub interrupts: Vec<InterruptRow>,
    pub foreground: u32,
    pub running: bool,
    pub tracked: usize,
    pub matched: usize,
    pub rules: Vec<Rule>,
    pub rules_error: Option<String>,
    pub masks: Vec<Mask>,
    pub tweaks: Vec<TweakStatus>,
    pub tweaks_loading: bool,
    pub pending_tweaks: usize,
    pub pending_tweak_ids: Vec<(String, String)>,
    pub awake: String,
    pub gb: GbView,
    pub activity: Vec<ActivityEntry>,
    pub plans: Vec<PowerPlan>,
    pub prev_plan: Option<String>,
    pub power_error: Option<String>,
    pub embedded_plans: Vec<EmbeddedPlanView>,
    pub cpu_vendor: String,
    pub power_links: Vec<PowerLink>,
    pub power_auto: bool,
    pub power_owned: Option<String>,
    pub power_before: Option<String>,
    pub power_active_target: Option<String>,
    pub power_issue: Option<String>,
    pub device_view: DeviceView,
    pub device_plan: Option<LayoutPlan>,
    pub int_measure: Option<IntMeasure>,
    pub int_baseline: Option<IntMeasure>,
    pub int_measuring: Option<f32>,
    pub int_backups: usize,
    pub baseline: Option<BaselineView>,
    pub comparison: BaselineView,
    pub comparison_count: u32,
    pub startup: store::StartupStatus,
    pub direct_count: usize,
    pub toast: String,
    pub toast_seq: u64,
    pub admin: bool,
    pub settings: Settings,
    pub data_dir: String,
    pub tick_count: u64,
    pub last_sample: String,
}

impl Snapshot {
    pub fn empty() -> Snapshot {
        let settings = Settings::load(store::settings_path());
        Snapshot {
            seq: 0,
            processes: Vec::new(),
            cores: Vec::new(),
            topology_error: String::new(),
            cpu_total: None,
            cpu_history: Vec::new(),
            mem_history: Vec::new(),
            mem_percent: None,
            mem_used_mb: 0.0,
            mem_total_mb: 0.0,
            interrupts: Vec::new(),
            foreground: 0,
            running: false,
            tracked: 0,
            matched: 0,
            rules: Vec::new(),
            rules_error: None,
            masks: Vec::new(),
            tweaks: Vec::new(),
            tweaks_loading: true,
            pending_tweaks: 0,
            pending_tweak_ids: Vec::new(),
            awake: "off".into(),
            gb: GbView {
                enabled: false,
                auto_enable: true,
                auto_suppressed: false,
                mode: "Automatic".into(),
                active_game: None,
                adjustments: 0,
                reason: crate::i18n::tr("等待检测到游戏后自动开启").into(),
                kind: "Unavailable".into(),
            },
            activity: Vec::new(),
            plans: Vec::new(),
            prev_plan: None,
            power_error: None,
            embedded_plans: Vec::new(),
            cpu_vendor: String::new(),
            power_links: Vec::new(),
            power_auto: false,
            power_owned: None,
            power_before: None,
            power_active_target: None,
            power_issue: None,
            device_view: DeviceView::default(),
            device_plan: None,
            int_measure: None,
            int_baseline: None,
            int_measuring: None,
            int_backups: 0,
            baseline: None,
            comparison: BaselineView::default(),
            comparison_count: 0,
            startup: store::StartupStatus::default(),
            direct_count: 0,
            toast: String::new(),
            toast_seq: 0,
            admin: false,
            data_dir: store::data_dir().to_string_lossy().to_string(),
            settings,
            tick_count: 0,
            last_sample: String::new(),
        }
    }
}

fn pending_tweak_map() -> Vec<(String, String)> {
    let mut map: Vec<(String, String)> = Vec::new();
    for rec in tweaks::load_history() {
        if rec["restored"].as_bool().unwrap_or(false) {
            continue;
        }
        let (Some(name), Some(id)) = (rec["tweak"].as_str(), rec["id"].as_str()) else {
            continue;
        };
        map.retain(|(n, _)| n != name);
        map.push((name.to_string(), id.to_string()));
    }
    map
}

fn metric_stats(values: &[f64]) -> MetricStats {
    if values.is_empty() {
        return MetricStats::default();
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let peak = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    MetricStats { count: values.len() as u32, mean, peak }
}

fn baseline_view(samples: &[Sample]) -> BaselineView {
    let mut view = BaselineView::default();
    if samples.is_empty() {
        return view;
    }
    view.from = samples.first().map(|s| s.time.clone()).unwrap_or_default();
    view.to = samples.last().map(|s| s.time.clone()).unwrap_or_default();
    view.count = samples.len() as u32;
    view.cpu = metric_stats(&samples.iter().map(|s| s.cpu).collect::<Vec<_>>());
    view.memory = metric_stats(&samples.iter().map(|s| s.memory).collect::<Vec<_>>());
    view.dpc = metric_stats(&samples.iter().map(|s| s.dpc).collect::<Vec<_>>());
    view.isr = metric_stats(&samples.iter().map(|s| s.isr).collect::<Vec<_>>());
    view.rate = metric_stats(&samples.iter().map(|s| s.rate).collect::<Vec<_>>());
    view
}

fn path_key(p: &str) -> String {
    p.trim().trim_matches('"').replace('/', "\\").to_lowercase()
}

fn is_abs_exe(target: &str) -> bool {
    let t = target.trim();
    let b = t.as_bytes();
    (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || t.starts_with("\\\\")
}

fn link_matches(link: &PowerLink, rows: &[ProcRow]) -> bool {
    let target = link.target.trim();
    if target.is_empty() {
        return false;
    }
    if is_abs_exe(target) {
        let key = path_key(target);
        rows.iter().any(|r| r.editable && !r.path.is_empty() && path_key(&r.path) == key)
    } else {
        let key = target.to_lowercase();
        rows.iter().any(|r| r.editable && r.name.to_lowercase() == key)
    }
}

fn embedded_plan_views(plans: &[PowerPlan], vendor: &str) -> Vec<EmbeddedPlanView> {
    engine::EMBEDDED_PLANS
        .iter()
        .map(|m| {
            let existing = plans
                .iter()
                .find(|p| engine::match_embedded_plan(&p.name).map(|e| e.key == m.key).unwrap_or(false));
            EmbeddedPlanView {
                key: m.key.to_string(),
                name: m.name.to_string(),
                vendor: m.vendor.to_string(),
                description: m.description.to_string(),
                installed: existing.is_some(),
                active: existing.map(|p| p.active).unwrap_or(false),
                guid: existing.map(|p| p.guid.clone()),
                recommended: vendor == m.vendor,
            }
        })
        .collect()
}

fn push_log(activity: &mut Vec<ActivityEntry>, text: impl AsRef<str>, level: &str) {
    let text = text.as_ref();
    activity.push(ActivityEntry {
        time: winapi::local_hms(),
        timestamp: store::now_iso(),
        text: text.to_string(),
        level: level.to_string(),
        source: "UI".to_string(),
        category: "general".to_string(),
    });
    if activity.len() > 2000 {
        let excess = activity.len() - 2000;
        activity.drain(0..excess);
    }
}

pub fn spawn(ctx: egui::Context, rx: Receiver<Cmd>, shared: Arc<Mutex<Snapshot>>) {
    let _ = std::thread::Builder::new().name("ygy-worker".into()).spawn(move || {
        let mut w = Worker::new(ctx.clone(), shared);
        w.initial_load();
        w.publish();
        w.dirty = false;
        w.ctx.request_repaint();
        loop {
            match rx.recv_timeout(Duration::from_millis(60)) {
                Ok(cmd) => {
                    w.handle(cmd);
                    while let Ok(more) = rx.try_recv() {
                        w.handle(more);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let poll_ms = w.settings.data.get("pollingIntervalMs").and_then(|v| v.as_u64()).unwrap_or(1200);
            let interval = Duration::from_millis(poll_ms.clamp(700, 2000));
            if w.force_tick || w.last_tick_at.elapsed() >= interval {
                let dt = w.last_tick_at.elapsed().as_secs_f32().max(0.05);
                w.last_tick_at = Instant::now();
                w.force_tick = false;
                w.tick(dt);
            }
            if w.last_tweaks_at.elapsed() >= Duration::from_secs(8) {
                w.refresh_tweaks();
            }
            if w.dirty {
                w.publish();
                w.dirty = false;
                w.ctx.request_repaint();
            }
        }
    });
}

struct Worker {
    seq: u64,
    ctx: egui::Context,
    shared: Arc<Mutex<Snapshot>>,
    settings: Settings,
    activity: Vec<ActivityEntry>,
    rules: Vec<Rule>,
    rules_error: Option<String>,
    masks: Vec<Mask>,
    cores: Vec<CpuCore>,
    topology_error: String,
    engine: Engine,
    gameboost: GameBoost,
    running: bool,
    own_pid: u32,
    own_session: u32,
    windows_root: String,
    admin: bool,
    brand: String,
    prev_cpu: HashMap<(u32, u64), u64>,
    prev_sys: Option<(u64, u64, u64)>,
    total_delta: f64,
    prev_perf: Vec<ProcessorPerf>,
    cpu_history: VecDeque<f32>,
    mem_history: VecDeque<f32>,
    samples: Vec<Sample>,
    baseline: Option<BaselineView>,
    baseline_index: usize,
    direct_records: Vec<DirectRecord>,
    awake: String,
    applied_awake: String,
    prev_plan: Option<String>,
    startup: store::StartupStatus,
    pending_tweak_ids: Vec<(String, String)>,
    rows: Vec<ProcRow>,
    tweaks: Vec<TweakStatus>,
    tweaks_loading: bool,
    pending_tweaks: usize,
    plans: Vec<PowerPlan>,
    power_error: Option<String>,
    cpu_vendor: String,
    power_links: Vec<PowerLink>,
    power_auto: bool,
    power_owned: Option<String>,
    power_before: Option<String>,
    power_active_target: Option<String>,
    power_issue: Option<String>,
    power_retry: Option<Instant>,
    device_view: DeviceView,
    device_plan: Option<LayoutPlan>,
    int_measure: Option<IntMeasure>,
    int_baseline: Option<IntMeasure>,
    measure_run: Option<MeasureRun>,
    toast: String,
    toast_seq: u64,
    tick_count: u64,
    last_sample: String,
    cpu_total: Option<f32>,
    mem_percent: Option<f32>,
    mem_used_mb: f64,
    mem_total_mb: f64,
    interrupts: Vec<InterruptRow>,
    foreground: u32,
    force_tick: bool,
    dirty: bool,
    last_tick_at: Instant,
    last_tweaks_at: Instant,
    last_tip: String,
}

impl Worker {
    fn new(ctx: egui::Context, shared: Arc<Mutex<Snapshot>>) -> Worker {
        let settings = Settings::load(store::settings_path());
        crate::i18n::apply_pref(&settings.str_of("language", "system"));
        let activity = store::load_activity();
        let (rules, rules_error) = engine::load_rules();
        let mut masks = store::load_masks();
        let (cores, topology_error) = match winapi::query_topology() {
            Ok(c) => {
                store::ensure_builtin_masks(&mut masks, &c);
                (c, String::new())
            }
            Err(e) => (Vec::new(), e),
        };
        let plans = Vec::new();
        let now = Instant::now();
        Worker {
            seq: 0,
            ctx,
            shared,
            settings,
            activity,
            rules,
            rules_error,
            masks,
            cores,
            topology_error,
            engine: Engine::new(),
            gameboost: GameBoost::new(),
            running: std::env::var("YGY_RESUME_RULES").map(|v| v == "1").unwrap_or(false),
            own_pid: unsafe { winapi::GetCurrentProcessId() },
            own_session: winapi::own_session(),
            windows_root: winapi::windows_root(),
            admin: winapi::is_admin(),
            brand: engine::cpu_brand(),
            prev_cpu: HashMap::new(),
            prev_sys: None,
            total_delta: 0.0,
            prev_perf: Vec::new(),
            cpu_history: VecDeque::new(),
            mem_history: VecDeque::new(),
            samples: Vec::new(),
            baseline: None,
            baseline_index: 0,
            direct_records: Vec::new(),
            awake: "off".into(),
            applied_awake: "off".into(),
            prev_plan: None,
            startup: store::startup_status(),
            pending_tweak_ids: Vec::new(),
            rows: Vec::new(),
            tweaks: Vec::new(),
            tweaks_loading: true,
            pending_tweaks: 0,
            plans,
            power_error: None,
            cpu_vendor: engine::cpu_vendor(),
            power_links: Vec::new(),
            power_auto: false,
            power_owned: None,
            power_before: None,
            power_active_target: None,
            power_issue: None,
            power_retry: None,
            device_view: DeviceView::default(),
            device_plan: None,
            int_measure: None,
            int_baseline: None,
            measure_run: None,
            toast: String::new(),
            toast_seq: 0,
            tick_count: 0,
            last_sample: String::new(),
            cpu_total: None,
            mem_percent: None,
            mem_used_mb: 0.0,
            mem_total_mb: 0.0,
            interrupts: Vec::new(),
            foreground: 0,
            force_tick: true,
            dirty: true,
            last_tick_at: now.checked_sub(Duration::from_secs(10)).unwrap_or(now),
            last_tweaks_at: now.checked_sub(Duration::from_secs(30)).unwrap_or(now),
            last_tip: String::new(),
        }
    }

    fn initial_load(&mut self) {
        match engine::list_plans() {
            Ok(p) => {
                self.plans = p;
                self.power_error = None;
            }
            Err(e) => self.power_error = Some(e),
        }
        self.device_view = interrupts::refresh(&self.cores);
        self.dirty = true;
    }

    fn notify(&mut self, text: impl AsRef<str>) {
        self.toast = text.as_ref().to_string();
        self.toast_seq += 1;
    }

    fn update_tray_tip(&mut self) {
        let state = if self.running { crate::i18n::tr("调度运行中") } else { crate::i18n::tr("调度已暂停") };
        let tip = format!("YGY Process Scheduler · {}", state);
        if tip != self.last_tip {
            self.last_tip = tip.clone();
            crate::tray::set_tip(&tip);
        }
    }

    fn log(&mut self, text: impl AsRef<str>, level: &str) {
        push_log(&mut self.activity, text.as_ref(), level);
        let _ = store::save_activity(&self.activity);
    }

    fn refresh_tweaks(&mut self) {
        self.tweaks = tweaks::list();
        self.pending_tweaks = tweaks::pending_restore_count();
        self.pending_tweak_ids = pending_tweak_map();
        self.tweaks_loading = false;
        self.last_tweaks_at = Instant::now();
        self.dirty = true;
    }

    fn refresh_power(&mut self) {
        match engine::list_plans() {
            Ok(p) => {
                self.plans = p;
                self.power_error = None;
            }
            Err(e) => self.power_error = Some(e),
        }
        self.dirty = true;
    }

    fn enable_embedded_plan(&mut self, key: &str) {
        if self.power_auto {
            self.notify(crate::i18n::tr("请先停用电源联动，再启用内置计划"));
            self.log(crate::i18n::tr("请先停用电源联动，再启用内置计划。"), "warn");
            return;
        }
        let Some(meta) = engine::embedded_plan(key) else {
            self.notify(crate::i18n::tr("未知的内置电源计划"));
            return;
        };
        self.refresh_power();
        let find_existing = |plans: &[PowerPlan]| -> Option<String> {
            plans
                .iter()
                .find(|p| engine::match_embedded_plan(&p.name).map(|m| m.key == meta.key).unwrap_or(false))
                .map(|p| p.guid.clone())
        };
        let mut guid = find_existing(&self.plans);
        if guid.is_none() {
            match engine::import_embedded_plan(meta.key) {
                Ok(g) => {
                    self.log(&if crate::i18n::en() { format!("Imported built-in power plan: {}", meta.name) } else { format!("已导入内置电源计划：{}", meta.name) }, "info");
                    guid = g;
                }
                Err(e) => {
                    self.log(&(if crate::i18n::en() { format!("Failed to import built-in power plan: {e}") } else { format!("导入内置电源计划失败：{e}") }), "error");
                    self.notify(&(if crate::i18n::en() { format!("Import failed: {e}") } else { format!("导入失败：{e}") }));
                }
            }
            self.refresh_power();
        }
        let target = guid.or_else(|| find_existing(&self.plans));
        // Upgrade legacy plan names (e.g. "YGY1.1") to the canonical built-in name so the
        // "current plan" line shows YGY（Intel）/ YGY（AMD） right after enabling.
        if let Some(g) = &target {
            let legacy = self.plans.iter().find(|p| &p.guid == g).map(|p| p.name.clone()).unwrap_or_default();
            if !legacy.is_empty() && legacy != meta.name {
                match engine::rename_plan(g, meta.name, meta.description) {
                    Ok(()) => {
                        self.log(&if crate::i18n::en() { format!("Renamed power plan {} to {}", legacy, meta.name) } else { format!("已将电源计划 {} 重命名为 {}", legacy, meta.name) }, "info");
                        self.refresh_power();
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Could not rename power plan {}: {}", legacy, e) } else { format!("重命名电源计划 {} 失败：{}", legacy, e) }), "warn");
                    }
                }
            }
        }
        match target {
            Some(g) => {
                if self.prev_plan.is_none() {
                    self.prev_plan = self.plans.iter().find(|p| p.active).map(|p| p.guid.clone());
                }
                match engine::set_plan(&g) {
                    Ok(()) => {
                        self.log(&if crate::i18n::en() { format!("Enabled built-in power plan: {}", meta.name) } else { format!("已启用内置电源计划：{}", meta.name) }, "info");
                        self.notify(&if crate::i18n::en() { format!("Enabled built-in power plan: {}", meta.name) } else { format!("已启用内置电源计划：{}", meta.name) });
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to enable built-in power plan: {e}") } else { format!("启用内置电源计划失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Enable failed: {e}") } else { format!("启用失败：{e}") }));
                    }
                }
                self.refresh_power();
            }
            None => {
                self.log(crate::i18n::tr("内置电源计划导入后未能重新定位，请刷新计划列表。"), "error");
                self.notify(crate::i18n::tr("内置电源计划导入后未能重新定位，请刷新计划列表"));
            }
        }
    }

    fn stop_power_links(&mut self, restore: bool) {
        let was = self.power_auto || self.power_owned.is_some();
        self.power_auto = false;
        self.power_active_target = None;
        self.power_issue = None;
        self.power_retry = None;
        let back = self.power_before.take().or_else(|| self.power_owned.clone());
        self.power_owned = None;
        if let Some(guid) = back {
            if restore {
                let _ = engine::set_plan(&guid);
            }
            self.refresh_power();
        }
        if was {
            self.log(crate::i18n::tr("已停用电源联动并恢复电源计划。"), "info");
            self.notify(crate::i18n::tr("已停用电源联动"));
        }
    }

    fn update_power_links(&mut self, rows: &[ProcRow]) {
        if !self.power_auto && self.power_owned.is_none() {
            return;
        }
        if let Some(at) = self.power_retry {
            if Instant::now() < at {
                return;
            }
        }
        let Some(current) = engine::active_plan() else {
            return;
        };
        if let Some(owned) = self.power_owned.clone() {
            if current != owned {
                self.power_owned = None;
                self.power_before = None;
                self.power_auto = false;
                self.power_active_target = None;
                self.power_issue = Some(crate::i18n::tr("检测到外部修改，联动已停用。").to_string());
                self.log(crate::i18n::tr("检测到外部修改，联动已停用。"), "warn");
                self.refresh_power();
                return;
            }
        }
        let matched = if self.power_auto {
            self.power_links.iter().find(|l| link_matches(l, rows)).cloned()
        } else {
            None
        };
        match matched {
            Some(link) => {
                if link.plan != current {
                    let baseline = if self.power_owned.as_deref() == Some(current.as_str()) {
                        self.power_before.clone()
                    } else {
                        Some(current.clone())
                    };
                    match engine::set_plan(&link.plan) {
                        Ok(()) => {
                            self.power_before = baseline;
                            self.power_owned = Some(link.plan.clone());
                            self.refresh_power();
                        }
                        Err(e) => {
                            let issue = (if crate::i18n::en() { format!("Power-plan linking failed; retrying in 5 seconds: {e}") } else { format!("电源联动失败，5 秒后重试：{e}") });
                            self.power_issue = Some(issue.clone());
                            self.log(&issue, "error");
                            self.power_retry = Some(Instant::now() + Duration::from_secs(5));
                            return;
                        }
                    }
                } else if self.power_owned.is_none() {
                    self.power_before = Some(current.clone());
                    self.power_owned = Some(link.plan.clone());
                }
                if self.power_active_target.as_deref() != Some(link.target.as_str()) {
                    self.log(&if crate::i18n::en() { format!("Power-plan linking matched: {}.", link.target) } else { format!("电源联动命中：{}。", link.target) }, "info");
                    self.power_active_target = Some(link.target.clone());
                }
                self.power_issue = None;
                self.power_retry = None;
            }
            None => {
                self.power_active_target = None;
                self.power_issue = None;
                self.power_retry = None;
                if let Some(owned) = self.power_owned.clone() {
                    let back = self.power_before.clone().unwrap_or(owned);
                    let _ = engine::set_plan(&back);
                    self.power_owned = None;
                    self.power_before = None;
                    self.refresh_power();
                    self.log(crate::i18n::tr("电源联动无匹配，已恢复原计划。"), "info");
                }
            }
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        self.dirty = true;
        match cmd {
            Cmd::ToggleRunning => {
                if self.running {
                    let mut logged = false;
                    {
                        let activity = &mut self.activity;
                        let mut log = |t: &str, l: &str| {
                            push_log(activity, t, l);
                            logged = true;
                        };
                        self.engine.tick(&self.rows, winapi::foreground_pid(), &self.rules, &self.cores, &self.masks, false, &mut log);
                    }
                    if logged {
                        let _ = store::save_activity(&self.activity);
                    }
                    self.running = false;
                    self.notify(crate::i18n::tr("调度已暂停，已恢复进程设置"));
                } else {
                    self.running = true;
                    self.log(crate::i18n::tr("调度已启动。"), "info");
                    self.notify(crate::i18n::tr("调度已启动"));
                    self.force_tick = true;
                }
            }
            Cmd::SetTweak { name, enabled } => {
                match tweaks::set_tweak(&name, enabled) {
                    Ok(st) => {
                        let text = format!("{} {}", st.label, if enabled { crate::i18n::tr("已启用") } else { crate::i18n::tr("已禁用") });
                        self.log(&(if crate::i18n::en() { format!("System tweak: {text}") } else { format!("系统微调：{text}") }), "info");
                        self.notify(&text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("System tweak failed: {e}") } else { format!("系统微调失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Operation failed: {e}") } else { format!("操作失败：{e}") }));
                    }
                }
                self.tweaks = tweaks::list();
                self.pending_tweaks = tweaks::pending_restore_count();
                self.pending_tweak_ids = pending_tweak_map();
            }
            Cmd::RestoreTweaks(id) => {
                match tweaks::restore(id.as_deref()) {
                    Ok(n) => {
                        self.log(&(if crate::i18n::en() { format!("Restored {n} system tweak(s).") } else { format!("已还原 {n} 项系统微调。") }), "info");
                        self.notify(&(if crate::i18n::en() { format!("Restored {n} system tweak(s)") } else { format!("已还原 {n} 项系统微调") }));
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Restore failed: {e}") } else { format!("还原失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Restore failed: {e}") } else { format!("还原失败：{e}") }));
                    }
                }
                self.tweaks = tweaks::list();
                self.pending_tweaks = tweaks::pending_restore_count();
                self.pending_tweak_ids = pending_tweak_map();
            }
            Cmd::SetAwake(mode) => {
                if ["off", "system", "display"].contains(&mode.as_str()) {
                    self.awake = mode.clone();
                    winapi::set_awake(&mode);
                    self.applied_awake = mode.clone();
                    let label = match mode.as_str() {
                        "system" => crate::i18n::tr("系统保持唤醒"),
                        "display" => crate::i18n::tr("系统及显示器保持唤醒"),
                        _ => crate::i18n::tr("关闭睡眠抑制"),
                    };
                    self.log(&(if crate::i18n::en() { format!("Sleep inhibition: {label}") } else { format!("睡眠抑制：{label}") }), "info");
                    self.notify(&(if crate::i18n::en() { format!("Sleep inhibition: {label}") } else { format!("睡眠抑制：{label}") }));
                }
            }
            Cmd::OpenTweakSettings(name) => {
                if let Err(e) = tweaks::open_settings(&name) {
                    self.log(&(if crate::i18n::en() { format!("Failed to open settings page: {e}") } else { format!("打开设置页失败：{e}") }), "error");
                    self.notify(&(if crate::i18n::en() { format!("Failed to open settings page: {e}") } else { format!("打开设置页失败：{e}") }));
                }
            }
            Cmd::RefreshTweaks => {
                self.tweaks_loading = true;
                self.last_tweaks_at = Instant::now().checked_sub(Duration::from_secs(30)).unwrap_or_else(Instant::now);
            }
            Cmd::SetGameBoost { enabled, auto_enable, mode, above_normal, suppress, manual, excluded, background, apo } => {
                let mut updates: Vec<(&str, Value)> = Vec::new();
                let mut restore_now = false;
                if let Some(b) = enabled {
                    if b {
                        self.gameboost.auto_suppressed = false;
                    } else {
                        self.gameboost.auto_suppressed = true;
                        restore_now = true;
                    }
                    updates.push(("gameBoostEnabled", json!(b)));
                }
                if let Some(b) = auto_enable {
                    if b {
                        self.gameboost.auto_suppressed = false;
                    }
                    updates.push(("gameBoostAutoEnable", json!(b)));
                }
                if let Some(m) = mode {
                    if ["Automatic", "Isolation", "IntelApo"].contains(&m.as_str()) {
                        updates.push(("gameBoostMode", json!(m)));
                    }
                }
                if let Some(b) = above_normal {
                    updates.push(("gameBoostAboveNormalPriority", json!(b)));
                }
                if let Some(b) = suppress {
                    updates.push(("gameBoostBackgroundSuppression", json!(b)));
                }
                let parse_list = |text: String| -> Vec<String> {
                    text.split([',', ';', '\n']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
                };
                let manual_list = manual.map(parse_list);
                let excluded_list = excluded.map(parse_list);
                let background_list = background.map(parse_list);
                let apo_list = apo.map(parse_list);
                if let Some(v) = &manual_list {
                    updates.push(("gameBoostManualGames", json!(v)));
                }
                if let Some(v) = &excluded_list {
                    updates.push(("gameBoostExcludedGames", json!(v)));
                }
                if let Some(v) = &background_list {
                    updates.push(("gameBoostBackgroundProcesses", json!(v)));
                }
                if let Some(v) = &apo_list {
                    updates.push(("gameBoostApoGames", json!(v)));
                }
                if restore_now {
                    let mut logged = false;
                    {
                        let activity = &mut self.activity;
                        let mut log = |t: &str, l: &str| {
                            push_log(activity, t, l);
                            logged = true;
                        };
                        self.gameboost.restore(crate::i18n::tr("已关闭"), &mut log);
                    }
                    if logged {
                        let _ = store::save_activity(&self.activity);
                    }
                }
                match self.settings.set_values(&updates) {
                    Ok(()) => {
                        self.log(crate::i18n::tr("Game Boost 设置已保存。"), "info");
                        self.notify(crate::i18n::tr("Game Boost 设置已保存"));
                        self.force_tick = true;
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to save Game Boost settings: {e}") } else { format!("保存 Game Boost 设置失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Save failed: {e}") } else { format!("保存失败：{e}") }));
                    }
                }
            }
            Cmd::AddRule(rule) => {
                let mut next = self.rules.clone();
                next.push(rule.clone());
                match engine::save_rules(&next) {
                    Ok(()) => {
                        self.rules = next;
                        self.rules_error = None;
                        self.log(&if crate::i18n::en() { format!("Rule saved: {} ({})", rule.target, rule.scope) } else { format!("已保存规则：{}（{}）", rule.target, rule.scope) }, "info");
                        self.notify(&if crate::i18n::en() { format!("Rule saved: {}", rule.target) } else { format!("已保存规则：{}", rule.target) });
                        self.force_tick = true;
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to save rule: {e}") } else { format!("保存规则失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Failed to save rule: {e}") } else { format!("保存规则失败：{e}") }));
                    }
                }
            }
            Cmd::UpdateRule { index, rule } => {
                if index < self.rules.len() {
                    let mut next = self.rules.clone();
                    next[index] = rule.clone();
                    match engine::save_rules(&next) {
                        Ok(()) => {
                            self.rules = next;
                            self.rules_error = None;
                            self.log(&if crate::i18n::en() { format!("Rule updated: {} ({})", rule.target, rule.scope) } else { format!("已更新规则：{}（{}）", rule.target, rule.scope) }, "info");
                            self.notify(&if crate::i18n::en() { format!("Rule updated: {}", rule.target) } else { format!("已更新规则：{}", rule.target) });
                            self.force_tick = true;
                        }
                        Err(e) => {
                            self.log(&(if crate::i18n::en() { format!("Failed to save rule: {e}") } else { format!("保存规则失败：{e}") }), "error");
                            self.notify(&(if crate::i18n::en() { format!("Failed to save rule: {e}") } else { format!("保存规则失败：{e}") }));
                        }
                    }
                }
            }
            Cmd::ReloadRules => {
                let (rules, err) = engine::load_rules();
                self.rules = rules;
                self.rules_error = err.clone();
                match err {
                    Some(e) => self.notify(&(if crate::i18n::en() { format!("Failed to reload rules: {e}") } else { format!("重载规则失败：{e}") })),
                    None => self.notify(&if crate::i18n::en() { format!("Reloaded {} rule(s)", self.rules.len()) } else { format!("已重载 {} 条规则", self.rules.len()) }),
                }
                self.force_tick = true;
            }
            Cmd::DeleteRule(index) => {
                if index < self.rules.len() {
                    let mut next = self.rules.clone();
                    let removed = next.remove(index);
                    match engine::save_rules(&next) {
                        Ok(()) => {
                            self.rules = next;
                            self.rules_error = None;
                            self.log(&if crate::i18n::en() { format!("Rule deleted: {}", removed.target) } else { format!("已删除规则：{}", removed.target) }, "info");
                            self.notify(&if crate::i18n::en() { format!("Rule deleted: {}", removed.target) } else { format!("已删除规则：{}", removed.target) });
                            self.force_tick = true;
                        }
                        Err(e) => {
                            self.log(&(if crate::i18n::en() { format!("Failed to delete rule: {e}") } else { format!("删除规则失败：{e}") }), "error");
                            self.notify(&(if crate::i18n::en() { format!("Failed to delete rule: {e}") } else { format!("删除规则失败：{e}") }));
                        }
                    }
                }
            }
            Cmd::ApplyRulesNow => {
                self.running = true;
                self.log(crate::i18n::tr("已启动调度并立即应用规则。"), "info");
                self.notify(crate::i18n::tr("已启动调度并应用规则"));
                self.force_tick = true;
            }
            Cmd::SetPowerPlan(guid) => {
                if self.power_auto {
                    self.notify(crate::i18n::tr("请先停用电源联动，再手动切换"));
                    self.log(crate::i18n::tr("请先停用电源联动，再手动切换。"), "warn");
                } else {
                let name = self.plans.iter().find(|p| p.guid == guid).map(|p| p.name.clone()).unwrap_or_else(|| guid.clone());
                if self.prev_plan.is_none() {
                    self.prev_plan = self.plans.iter().find(|p| p.active).map(|p| p.guid.clone());
                }
                match engine::set_plan(&guid) {
                    Ok(()) => {
                        self.log(&(if crate::i18n::en() { format!("Switched power plan: {name}") } else { format!("已切换电源计划：{name}") }), "info");
                        self.notify(&(if crate::i18n::en() { format!("Switched power plan: {name}") } else { format!("已切换电源计划：{name}") }));
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to switch power plan: {e}") } else { format!("切换电源计划失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Switch failed: {e}") } else { format!("切换失败：{e}") }));
                    }
                }
                self.refresh_power();
                }
            }
            Cmd::RestorePowerPlan => {
                if self.power_auto || self.power_owned.is_some() {
                    self.stop_power_links(true);
                } else {
                let target = self.prev_plan.clone().or_else(|| {
                    let default = self.settings.str_of("defaultPowerPlanId", "");
                    if default.is_empty() { None } else { Some(default) }
                });
                match target {
                    Some(guid) => {
                        let name = self.plans.iter().find(|p| p.guid == guid).map(|p| p.name.clone()).unwrap_or_else(|| guid.clone());
                        match engine::set_plan(&guid) {
                            Ok(()) => {
                                self.prev_plan = None;
                                self.log(&(if crate::i18n::en() { format!("Restored power plan: {name}") } else { format!("已恢复电源计划：{name}") }), "info");
                                self.notify(&(if crate::i18n::en() { format!("Restored power plan: {name}") } else { format!("已恢复电源计划：{name}") }));
                            }
                            Err(e) => {
                                self.log(&(if crate::i18n::en() { format!("Failed to restore power plan: {e}") } else { format!("恢复电源计划失败：{e}") }), "error");
                                self.notify(&(if crate::i18n::en() { format!("Restore failed: {e}") } else { format!("恢复失败：{e}") }));
                            }
                        }
                    }
                    None => self.notify(crate::i18n::tr("没有可恢复的电源计划")),
                }
                self.refresh_power();
                }
            }
            Cmd::DeletePowerPlan(guid) => {
                if self.power_links.iter().any(|l| l.plan == guid) {
                    self.notify(crate::i18n::tr("仍有应用关联使用此电源计划，请先移除关联"));
                    self.log(crate::i18n::tr("仍有应用关联使用此电源计划，请先移除关联。"), "warn");
                } else if self.plans.iter().any(|p| p.guid == guid && p.active) {
                    self.notify(crate::i18n::tr("不能删除当前正在使用的电源计划"));
                } else {
                    let name = self.plans.iter().find(|p| p.guid == guid).map(|p| p.name.clone()).unwrap_or_else(|| guid.clone());
                    match engine::delete_plan(&guid) {
                        Ok(()) => {
                            if self.settings.str_of("defaultPowerPlanId", "") == guid {
                                let _ = self.settings.set_values(&[("defaultPowerPlanId", json!("")), ("defaultPowerPlanName", json!("Balanced"))]);
                            }
                            self.log(&(if crate::i18n::en() { format!("Power plan deleted: {name}") } else { format!("已删除电源计划：{name}") }), "info");
                            self.notify(&(if crate::i18n::en() { format!("Power plan deleted: {name}") } else { format!("已删除电源计划：{name}") }));
                        }
                        Err(e) => {
                            self.log(&(if crate::i18n::en() { format!("Failed to delete power plan: {e}") } else { format!("删除电源计划失败：{e}") }), "error");
                            self.notify(&(if crate::i18n::en() { format!("Delete failed: {e}") } else { format!("删除失败：{e}") }));
                        }
                    }
                    self.refresh_power();
                }
            }
            Cmd::ImportPowerPlan(path) => {
                match engine::import_plan(&path) {
                    Ok(guid) => {
                        let text = match &guid {
                            Some(g) => (if crate::i18n::en() { format!("Power plan imported: {g}") } else { format!("已导入电源计划：{g}") }),
                            None => crate::i18n::tr("已导入电源计划，请查看列表").to_string(),
                        };
                        self.log(&text, "info");
                        self.notify(&text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to import power plan: {e}") } else { format!("导入电源计划失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Import failed: {e}") } else { format!("导入失败：{e}") }));
                    }
                }
                self.refresh_power();
            }
            Cmd::SetDefaultPowerPlan(guid) => {
                let name = self.plans.iter().find(|p| p.guid == guid).map(|p| p.name.clone()).unwrap_or_else(|| guid.clone());
                match self.settings.set_values(&[("defaultPowerPlanId", json!(guid)), ("defaultPowerPlanName", json!(name))]) {
                    Ok(()) => {
                        self.log(&(if crate::i18n::en() { format!("Default power plan set: {name}") } else { format!("已设为默认电源计划：{name}") }), "info");
                        self.notify(&(if crate::i18n::en() { format!("Default power plan: {name}") } else { format!("默认电源计划：{name}") }));
                    }
                    Err(e) => self.notify(&(if crate::i18n::en() { format!("Save failed: {e}") } else { format!("保存失败：{e}") })),
                }
            }
            Cmd::RefreshPower => self.refresh_power(),
            Cmd::EmbeddedPlan(key) => self.enable_embedded_plan(&key),
            Cmd::AddPowerLink { target, plan } => {
                let target = target.trim().to_string();
                if self.power_auto || self.power_owned.is_some() {
                    self.notify(crate::i18n::tr("编辑前请先停用联动并恢复电源计划"));
                    self.log(crate::i18n::tr("编辑前请先停用联动并恢复电源计划。"), "warn");
                } else if target.is_empty() {
                    self.notify(crate::i18n::tr("请输入目标 EXE 名称或完整路径"));
                } else if self.power_links.len() >= 30 {
                    self.notify(crate::i18n::tr("最多配置 30 条会话电源联动"));
                } else if !self.plans.iter().any(|p| p.guid == plan) {
                    self.notify(crate::i18n::tr("所选电源计划不在本机列表中"));
                } else if self.power_links.iter().any(|l| path_key(&l.target) == path_key(&target)) {
                    self.notify(crate::i18n::tr("目标重复，请修改后再添加"));
                } else {
                    self.power_links.push(PowerLink { target, plan });
                    self.power_issue = None;
                    self.log(crate::i18n::tr("已添加电源联动条目。"), "info");
                }
            }
            Cmd::MovePowerLink { index, up } => {
                if self.power_auto || self.power_owned.is_some() {
                    self.notify(crate::i18n::tr("编辑前请先停用联动并恢复电源计划"));
                } else if index < self.power_links.len() {
                    let other = if up { index.checked_sub(1) } else { Some(index + 1).filter(|j| *j < self.power_links.len()) };
                    if let Some(j) = other {
                        self.power_links.swap(index, j);
                        self.power_issue = None;
                    }
                }
            }
            Cmd::RemovePowerLink(index) => {
                if self.power_auto || self.power_owned.is_some() {
                    self.notify(crate::i18n::tr("编辑前请先停用联动并恢复电源计划"));
                } else if index < self.power_links.len() {
                    self.power_links.remove(index);
                    self.power_issue = None;
                    self.log(crate::i18n::tr("已移除电源联动条目。"), "info");
                }
            }
            Cmd::StartPowerLinks => {
                if self.power_links.is_empty() || self.power_owned.is_some() {
                    self.notify(crate::i18n::tr("请配置联动并先恢复手动切换的计划"));
                } else if self.power_links.iter().any(|l| !self.plans.iter().any(|p| p.guid == l.plan)) {
                    self.notify(crate::i18n::tr("电源计划已被删除，请更新联动列表"));
                } else {
                    self.power_auto = true;
                    self.power_issue = None;
                    self.power_retry = None;
                    self.power_active_target = None;
                    self.force_tick = true;
                    self.log(crate::i18n::tr("本会话的应用电源联动已启用。"), "info");
                    self.notify(crate::i18n::tr("已启用电源联动"));
                }
            }
            Cmd::StopPowerLinks => self.stop_power_links(true),
            Cmd::MeasureInterrupts(seconds) => {
                let secs = seconds.clamp(1.0, 30.0);
                if self.measure_run.is_some() {
                    self.notify(crate::i18n::tr("已有中断测量在进行中"));
                } else {
                    self.measure_run = Some(MeasureRun { seconds: secs, elapsed: 0.0, samples: Vec::new() });
                    self.force_tick = true;
                    self.log(&if crate::i18n::en() { format!("Starting interrupt measurement: {}s.", secs.round() as u32) } else { format!("开始中断测量：{} 秒。", secs.round() as u32) }, "info");
                    self.notify(&if crate::i18n::en() { format!("Starting interrupt measurement: {}s", secs.round() as u32) } else { format!("开始中断测量：{} 秒", secs.round() as u32) });
                }
            }
            Cmd::SetInterruptBaseline => match &self.int_measure {
                Some(m) => {
                    self.int_baseline = Some(m.clone());
                    self.log(crate::i18n::tr("已把最近一次中断测量设为基准。"), "info");
                    self.notify(crate::i18n::tr("已设为基准"));
                }
                None => {
                    self.log(crate::i18n::tr("请先测量一次再设为基准。"), "warn");
                    self.notify(crate::i18n::tr("请先测量一次"));
                }
            },
            Cmd::RefreshDevices => {
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = None;
                if !self.device_view.error.is_empty() {
                    self.log(&if crate::i18n::en() { format!("Failed to refresh devices: {}", self.device_view.error) } else { format!("刷新设备失败：{}", self.device_view.error) }, "error");
                    self.notify(&if crate::i18n::en() { format!("Failed to refresh devices: {}", self.device_view.error) } else { format!("刷新设备失败：{}", self.device_view.error) });
                } else {
                    self.log(&if crate::i18n::en() { format!("Device list refreshed: {} device(s).", self.device_view.devices.len()) } else { format!("已刷新设备列表：{} 个设备。", self.device_view.devices.len()) }, "info");
                }
            }
            Cmd::PreviewDeviceLayout => {
                self.device_plan = Some(interrupts::plan_layout(&self.device_view, &self.cores, 0));
                self.notify(crate::i18n::tr("已生成建议布局预览"));
            }
            Cmd::ApplyDeviceLayout { restart } => {
                let mut doc = interrupts::load_backups();
                match interrupts::apply_layout(&self.device_view, &mut doc, &self.cores, 0, restart) {
                    Ok((changed, restarted, failures)) => {
                        let msg = if crate::i18n::en() { format!("Suggested layout applied: {changed} changed, {restarted} device(s) restarted{}", if failures.is_empty() { String::new() } else { if crate::i18n::en() { format!(", {} failed", failures.len()) } else { format!("，失败 {} 项", failures.len()) } }) } else { format!("已应用建议布局：更改 {changed} 项，重启 {restarted} 台设备{}", if failures.is_empty() { String::new() } else { if crate::i18n::en() { format!(", {} failed", failures.len()) } else { format!("，失败 {} 项", failures.len()) } }) };
                        self.log(&msg, if failures.is_empty() { "info" } else { "warning" });
                        for f in &failures {
                            self.log(&(if crate::i18n::en() { format!("Layout failed: {f}") } else { format!("布局失败：{f}") }), "error");
                        }
                        self.notify(&msg);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to apply suggested layout: {e}") } else { format!("应用建议布局失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Failed to apply layout: {e}") } else { format!("应用布局失败：{e}") }));
                    }
                }
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = Some(interrupts::plan_layout(&self.device_view, &self.cores, 0));
            }
            Cmd::DeviceSetAffinity { instance_id, mask } => {
                let mut doc = interrupts::load_backups();
                let name = self.device_view.devices.iter().find(|d| d.instance_id == instance_id).map(|d| d.name.clone()).unwrap_or_else(|| instance_id.clone());
                match interrupts::set_affinity(&self.device_view, &mut doc, &self.cores, &instance_id, mask, true) {
                    Ok(()) => {
                        let text = if mask == 0 { if crate::i18n::en() { format!("Cleared the fixed interrupt core for {} (driver default restored)", name) } else { format!("已清除 {} 的固定中断核心（恢复驱动默认）", name) } } else { if crate::i18n::en() { format!("Interrupt core set for {}: mask 0x{:X}", name, mask) } else { format!("已设置 {} 的中断核心：掩码 0x{:X}", name, mask) } };
                        self.log(&text, "info");
                        self.notify(&text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to set interrupt core: {e}") } else { format!("设置中断核心失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Set failed: {e}") } else { format!("设置失败：{e}") }));
                    }
                }
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = None;
            }
            Cmd::DeviceToggleMsi { instance_id } => {
                let (name, current) = self.device_view.devices.iter().find(|d| d.instance_id == instance_id).map(|d| (d.name.clone(), d.msi_enabled)).unwrap_or((instance_id.clone(), false));
                let mut doc = interrupts::load_backups();
                match interrupts::set_msi(&self.device_view, &mut doc, &instance_id, !current, true) {
                    Ok(()) => {
                        let text = if current { if crate::i18n::en() { format!("Disabled MSI for {}", name) } else { format!("已禁用 {} 的 MSI", name) } } else { if crate::i18n::en() { format!("Enabled MSI for {}", name) } else { format!("已启用 {} 的 MSI", name) } };
                        self.log(&text, "info");
                        self.notify(&text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to toggle MSI: {e}") } else { format!("切换 MSI 失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Failed to toggle MSI: {e}") } else { format!("切换 MSI 失败：{e}") }));
                    }
                }
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = None;
            }
            Cmd::DeviceToggleEnabled { instance_id } => {
                let (name, disabled) = self.device_view.devices.iter().find(|d| d.instance_id == instance_id).map(|d| (d.name.clone(), d.disabled)).unwrap_or((instance_id.clone(), false));
                let mut doc = interrupts::load_backups();
                let _ = &mut doc;
                match interrupts::set_device_enabled(&self.device_view, &instance_id, disabled) {
                    Ok(()) => {
                        let text = if disabled { if crate::i18n::en() { format!("Enabled {}", name) } else { format!("已启用 {}", name) } } else { if crate::i18n::en() { format!("Disabled {}", name) } else { format!("已禁用 {}", name) } };
                        self.log(&text, "info");
                        self.notify(&text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to toggle device state: {e}") } else { format!("切换设备状态失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Failed to toggle device state: {e}") } else { format!("切换设备状态失败：{e}") }));
                    }
                }
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = None;
            }
            Cmd::DeviceRestart(instance_id) => {
                let name = self.device_view.devices.iter().find(|d| d.instance_id == instance_id).map(|d| d.name.clone()).unwrap_or_else(|| instance_id.clone());
                match interrupts::restart_device(&self.device_view, &instance_id) {
                    Ok(()) => {
                        let text = (if crate::i18n::en() { format!("Device restarted: {name}") } else { format!("已重启设备：{name}") });
                        self.log(&text, "info");
                        self.notify(&text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to restart device: {e}") } else { format!("重启设备失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Failed to restart device: {e}") } else { format!("重启设备失败：{e}") }));
                    }
                }
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = None;
            }
            Cmd::DeviceRestore(instance_id) => {
                let name = self.device_view.devices.iter().find(|d| d.instance_id == instance_id).map(|d| d.name.clone()).unwrap_or_else(|| instance_id.clone());
                let mut doc = interrupts::load_backups();
                match interrupts::restore_device(&self.device_view, &mut doc, &instance_id) {
                    Ok(touched) => {
                        let text = if touched { if crate::i18n::en() { format!("Restored interrupt/MSI settings for {}", name) } else { format!("已还原 {} 的中断/MSI 设置", name) } } else { if crate::i18n::en() { format!("{} has no settings written by YGY to restore", name) } else { format!("{} 没有由 YGY 写入的设置可还原", name) } };
                        self.log(&text, "info");
                        self.notify(&text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to restore device: {e}") } else { format!("还原设备失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Failed to restore device: {e}") } else { format!("还原设备失败：{e}") }));
                    }
                }
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = None;
            }
            Cmd::DevicesRestoreAll => {
                let mut doc = interrupts::load_backups();
                let count = interrupts::restore_all(&mut doc);
                let text = (if crate::i18n::en() { format!("Restored {count} device interrupt setting(s).") } else { format!("已还原 {count} 项设备中断设置。") });
                self.log(&text, "info");
                self.notify(&text);
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = None;
            }
            Cmd::ApplyRss { adapter_id, base, max } => {
                let name = self.device_view.adapters.iter().find(|a| a.id == adapter_id).map(|a| a.name.clone()).unwrap_or_else(|| adapter_id.clone());
                let mut doc = interrupts::load_backups();
                match interrupts::apply_rss(&self.device_view, &mut doc, &adapter_id, base, max, true) {
                    Ok(()) => {
                        let text = if crate::i18n::en() { format!("Updated RSS for {name}: base core {base}{}", max.map(|m| (if crate::i18n::en() { format!(", max processors {m}") } else { format!("，最大处理器 {m}") })).unwrap_or_default()) } else { format!("已更新 {name} 的 RSS：起始核心 {base}{}", max.map(|m| (if crate::i18n::en() { format!(", max processors {m}") } else { format!("，最大处理器 {m}") })).unwrap_or_default()) };
                        self.log(&text, "info");
                        self.notify(&text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to apply RSS: {e}") } else { format!("应用 RSS 失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Failed to apply RSS: {e}") } else { format!("应用 RSS 失败：{e}") }));
                    }
                }
                self.device_view = interrupts::refresh(&self.cores);
                self.device_plan = None;
            }
            Cmd::ApplyProcess { pid, birth, name, priority, memory_priority, io_priority, efficiency, cpu, selection, assignment } => {
                let mut fields: Vec<(&'static str, winapi::FieldValue)> = Vec::new();
                if let Some(v) = priority {
                    fields.push(("priority", winapi::FieldValue::Int(v)));
                }
                if let Some(v) = memory_priority {
                    fields.push(("memory_priority", winapi::FieldValue::Int(v)));
                }
                if let Some(v) = io_priority {
                    fields.push(("io_priority", winapi::FieldValue::Int(v)));
                }
                if let Some(v) = efficiency {
                    fields.push(("efficiency", winapi::FieldValue::Int(v)));
                }
                if cpu != "keep" {
                    let mut rule = Rule::new_default();
                    rule.cpu = cpu.clone();
                    rule.selection = selection.clone();
                    rule.assignment = assignment.clone();
                    match engine::resolve_cpu(&self.cores, &rule, &self.masks) {
                        Some(engine::CpuChoice::Sets(ids)) => fields.push(("cpu", winapi::FieldValue::Ids(ids))),
                        Some(engine::CpuChoice::Affinity(mask)) => fields.push(("affinity", winapi::FieldValue::Int(mask))),
                        None => {
                            self.log(&(if crate::i18n::en() { format!("Direct process control: cannot parse CPU policy for {name} ({cpu} {selection})") } else { format!("直接进程控制：{name} 的 CPU 策略无法解析（{cpu} {selection}）") }), "warning");
                            self.notify(crate::i18n::tr("CPU 策略无法解析，请检查选择内容"));
                        }
                    }
                }
                if fields.is_empty() {
                    self.notify(crate::i18n::tr("请选择至少一项要修改的设置"));
                } else {
                    let mut ok_count = 0usize;
                    let mut errors: Vec<String> = Vec::new();
                    for (field, desired) in fields {
                        let current = match winapi::read_current(pid, birth, field) {
                            Ok(v) => v,
                            Err(e) => {
                                errors.push(e);
                                continue;
                            }
                        };
                        if current == desired {
                            continue;
                        }
                        match winapi::replace_field(pid, birth, field, &current, &desired) {
                            Ok(true) => {
                                ok_count += 1;
                                if let Some(rec) = self.direct_records.iter_mut().find(|r| r.pid == pid && r.birth == birth && r.field == field) {
                                    rec.applied = desired;
                                    rec.name = name.clone();
                                } else {
                                    self.direct_records.push(DirectRecord {
                                        pid,
                                        birth,
                                        name: name.clone(),
                                        field: field.to_string(),
                                        original: current,
                                        applied: desired,
                                    });
                                }
                            }
                            Ok(false) => errors.push(if crate::i18n::en() { format!("{} was changed externally", engine::field_label(field)) } else { format!("{} 已被外部修改", engine::field_label(field)) }),
                            Err(e) => errors.push(format!("{}：{e}", engine::field_label(field))),
                        }
                    }
                    if ok_count > 0 {
                        let text = (if crate::i18n::en() { format!("Direct process control: adjusted {ok_count} setting(s) for {name}") } else { format!("直接进程控制：已调整 {name} 的 {ok_count} 项设置") });
                        self.log(&text, "info");
                        if errors.is_empty() {
                            self.notify(&(if crate::i18n::en() { format!("Adjusted {ok_count} setting(s) for {name}") } else { format!("已调整 {name} 的 {ok_count} 项设置") }));
                        } else {
                            self.notify(&if crate::i18n::en() { format!("Adjusted {ok_count}, {} failed", errors.len()) } else { format!("已调整 {ok_count} 项，{} 项失败", errors.len()) });
                        }
                        self.force_tick = true;
                    } else if let Some(first) = errors.first() {
                        self.log(&(if crate::i18n::en() { format!("Direct process control failed: {name}: {first}") } else { format!("直接进程控制失败：{name}：{first}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Adjust failed: {first}") } else { format!("调整失败：{first}") }));
                    } else {
                        self.notify(crate::i18n::tr("所选设置已是当前值"));
                    }
                }
            }
            Cmd::UndoProcess { pid, birth } => {
                let keys: Vec<(u32, u64, String)> = self
                    .direct_records
                    .iter()
                    .filter(|r| r.pid == pid && r.birth == birth)
                    .map(|r| (r.pid, r.birth, r.field.clone()))
                    .collect();
                let mut restored = 0usize;
                let mut name = String::new();
                for key in keys {
                    let Some(rec) = self.direct_records.iter().find(|r| r.pid == key.0 && r.birth == key.1 && r.field == key.2).cloned() else {
                        continue;
                    };
                    name = rec.name.clone();
                    if let Ok(current) = winapi::read_current(rec.pid, rec.birth, &rec.field) {
                        if current == rec.applied {
                            if winapi::replace_field(rec.pid, rec.birth, &rec.field, &current, &rec.original).unwrap_or(false) {
                                restored += 1;
                            }
                        }
                    }
                    self.direct_records.retain(|r| !(r.pid == key.0 && r.birth == key.1 && r.field == key.2));
                }
                if restored > 0 {
                    self.log(&(if crate::i18n::en() { format!("Direct process control: reverted {restored} change(s) for {name}") } else { format!("直接进程控制：已撤销 {name} 的 {restored} 项调整") }), "info");
                    self.notify(&(if crate::i18n::en() { format!("Reverted {restored} change(s) for {name}") } else { format!("已撤销 {name} 的 {restored} 项调整") }));
                    self.force_tick = true;
                } else {
                    self.notify(crate::i18n::tr("没有可撤销的调整（或值已被外部修改）"));
                }
            }
            Cmd::SaveMask { name, description, tokens } => {
                let name = name.trim().to_string();
                if name.is_empty() || name.chars().count() > 80 {
                    self.notify(crate::i18n::tr("掩码名称应为 1 到 80 个字符"));
                } else if self.masks.iter().any(|m| m.name.eq_ignore_ascii_case(&name)) {
                    self.notify(crate::i18n::tr("已存在同名掩码"));
                } else {
                    let valid: Vec<String> = self.cores.iter().filter(|c| c.available()).map(|c| c.token()).collect();
                    let mut clean: Vec<String> = Vec::new();
                    for t in tokens {
                        let t = t.trim().to_uppercase();
                        if !t.is_empty() && !clean.contains(&t) {
                            clean.push(t);
                        }
                    }
                    if clean.is_empty() {
                        self.notify(crate::i18n::tr("掩码至少需要一个逻辑 CPU"));
                    } else if let Some(bad) = clean.iter().find(|t| !valid.contains(t)) {
                        self.notify(&(if crate::i18n::en() { format!("Logical CPU does not exist or is unavailable: {bad}") } else { format!("不存在或不可用的逻辑 CPU：{bad}") }));
                    } else {
                        let now = store::now_iso();
                        let mask = Mask {
                            id: store::new_id(),
                            name: name.clone(),
                            description: description.trim().chars().take(200).collect(),
                            tokens: clean,
                            is_default: false,
                            is_enabled: true,
                            topology_signature: store::mask_signature(&self.cores),
                            needs_review: false,
                            created_at: now.clone(),
                            updated_at: now,
                        };
                        let mut next = self.masks.clone();
                        next.push(mask);
                        match store::save_masks(&next) {
                            Ok(()) => {
                                self.masks = next;
                                self.log(&(if crate::i18n::en() { format!("Core mask saved: {name}") } else { format!("已保存核心掩码：{name}") }), "info");
                                self.notify(&(if crate::i18n::en() { format!("Core mask saved: {name}") } else { format!("已保存核心掩码：{name}") }));
                                self.force_tick = true;
                            }
                            Err(e) => self.notify(&(if crate::i18n::en() { format!("Failed to save mask: {e}") } else { format!("保存掩码失败：{e}") })),
                        }
                    }
                }
            }
            Cmd::DuplicateMask(id) => {
                if let Some(src) = self.masks.iter().find(|m| m.id == id).cloned() {
                    let base = if crate::i18n::en() { format!("{} (copy)", src.name) } else { format!("{} 副本", src.name) };
                    let mut name = base.clone();
                    let mut n = 2;
                    while self.masks.iter().any(|m| m.name.eq_ignore_ascii_case(&name)) {
                        name = format!("{base} {n}");
                        n += 1;
                    }
                    let now = store::now_iso();
                    let copy = Mask {
                        id: store::new_id(),
                        name: name.clone(),
                        description: src.description.clone(),
                        tokens: src.tokens.clone(),
                        is_default: false,
                        is_enabled: true,
                        topology_signature: store::mask_signature(&self.cores),
                        needs_review: false,
                        created_at: now.clone(),
                        updated_at: now,
                    };
                    let mut next = self.masks.clone();
                    next.push(copy);
                    match store::save_masks(&next) {
                        Ok(()) => {
                            self.masks = next;
                            self.log(&(if crate::i18n::en() { format!("Core mask duplicated: {name}") } else { format!("已复制核心掩码：{name}") }), "info");
                            self.notify(&(if crate::i18n::en() { format!("Mask duplicated: {name}") } else { format!("已复制掩码：{name}") }));
                            self.force_tick = true;
                        }
                        Err(e) => self.notify(&(if crate::i18n::en() { format!("Failed to save mask: {e}") } else { format!("保存掩码失败：{e}") })),
                    }
                }
            }
            Cmd::DeleteMask(id) => {
                if let Some(pos) = self.masks.iter().position(|m| m.id == id) {
                    let m = &self.masks[pos];
                    if m.name.eq_ignore_ascii_case("All Cores") || m.is_default {
                        self.notify(crate::i18n::tr("不能删除 All Cores 默认回退掩码"));
                    } else {
                        let name = m.name.clone();
                        let mut next = self.masks.clone();
                        next.remove(pos);
                        match store::save_masks(&next) {
                            Ok(()) => {
                                self.masks = next;
                                self.log(&(if crate::i18n::en() { format!("Core mask deleted: {name}") } else { format!("已删除核心掩码：{name}") }), "info");
                                self.notify(&(if crate::i18n::en() { format!("Core mask deleted: {name}") } else { format!("已删除核心掩码：{name}") }));
                            }
                            Err(e) => self.notify(&(if crate::i18n::en() { format!("Failed to delete mask: {e}") } else { format!("删除掩码失败：{e}") })),
                        }
                    }
                }
            }
            Cmd::SetDefaultMask(id) => {
                let mut next = self.masks.clone();
                let mut found = false;
                for m in next.iter_mut() {
                    m.is_default = m.id == id;
                    if m.is_default {
                        found = true;
                        m.updated_at = store::now_iso();
                    }
                }
                if !found {
                    self.notify(crate::i18n::tr("掩码不存在"));
                } else {
                    match store::save_masks(&next) {
                        Ok(()) => {
                            self.masks = next;
                            self.notify(crate::i18n::tr("已设为默认掩码"));
                        }
                        Err(e) => self.notify(&(if crate::i18n::en() { format!("Failed to save mask: {e}") } else { format!("保存掩码失败：{e}") })),
                    }
                }
            }
            Cmd::RefreshMasks => {
                let mut masks = store::load_masks();
                store::ensure_builtin_masks(&mut masks, &self.cores);
                self.masks = masks;
                self.notify(crate::i18n::tr("已刷新核心掩码"));
            }
            Cmd::ClearActivity => {
                self.activity.clear();
                let _ = store::save_activity(&self.activity);
                self.notify(crate::i18n::tr("活动记录已清空"));
            }
            Cmd::ResetSettings => match self.settings.reset() {
                Ok(()) => {
                    crate::i18n::apply_pref(&self.settings.str_of("language", "system"));
                    crate::tray::set_enabled(self.settings.bool_of("showTrayIcon", true));
                    self.update_tray_tip();
                    self.log(crate::i18n::tr("设置已恢复默认值。"), "info");
                    self.notify(crate::i18n::tr("设置已恢复默认值"));
                    self.force_tick = true;
                }
                Err(e) => self.notify(&(if crate::i18n::en() { format!("Reset failed: {e}") } else { format!("重置失败：{e}") })),
            },
            Cmd::ExportSettings => {
                let path = store::data_dir().join("settings-export.json");
                let payload = json!({
                    "format": "ygy-settings-v1", "application": "YGY Process Scheduler",
                    "version": store::APP_VERSION, "exportedAt": store::now_iso(), "settings": self.settings.data
                });
                match store::write_json(&path, &payload) {
                    Ok(()) => {
                        self.log(&if crate::i18n::en() { format!("Settings exported: {}", path.display()) } else { format!("设置已导出：{}", path.display()) }, "info");
                        self.notify(&if crate::i18n::en() { format!("Settings exported: {}", path.display()) } else { format!("设置已导出：{}", path.display()) });
                    }
                    Err(e) => self.notify(&(if crate::i18n::en() { format!("Export failed: {e}") } else { format!("导出失败：{e}") })),
                }
            }
            Cmd::OpenDataDir => {
                let dir = store::data_dir();
                let _ = std::fs::create_dir_all(&dir);
                winapi::shell_open(&dir.to_string_lossy());
            }
            Cmd::SetPollInterval(ms) => {
                let clamped = ms.clamp(500, 60000);
                match self.settings.set_values(&[("pollingIntervalMs", json!(clamped))]) {
                    Ok(()) => self.notify(&(if crate::i18n::en() { format!("Sampling interval set to {clamped} ms") } else { format!("采样间隔已设为 {clamped} ms") })),
                    Err(e) => self.notify(&(if crate::i18n::en() { format!("Save failed: {e}") } else { format!("保存失败：{e}") })),
                }
            }
            Cmd::HideToTray => {
                let text = crate::i18n::tr("主窗口已关闭，后台仍在托盘运行。");
                self.log(&text, "info");
                self.notify(text);
            }
            Cmd::SetTraySettings { close_to_tray, show_tray_icon } => {
                match self.settings.set_values(&[("closeToTray", json!(close_to_tray)), ("showTrayIcon", json!(show_tray_icon))]) {
                    Ok(()) => {
                        crate::tray::set_enabled(show_tray_icon);
                        let text = crate::i18n::tr("已更新托盘设置。");
                        self.log(&text, "info");
                        self.notify(text);
                    }
                    Err(e) => self.notify(&(if crate::i18n::en() { format!("Failed to save tray settings: {e}") } else { format!("保存托盘设置失败：{e}") })),
                }
            }
            Cmd::SetLanguage(pref) => {
                let normalized = crate::i18n::normalize_pref(&pref);
                match self.settings.set_values(&[("language", json!(normalized))]) {
                    Ok(()) => {
                        crate::i18n::apply_pref(normalized);
                        self.update_tray_tip();
                        self.force_tick = true;
                        let text = crate::i18n::tr("已切换界面语言。");
                        self.log(&text, "info");
                        self.notify(text);
                    }
                    Err(e) => self.notify(&(if crate::i18n::en() { format!("Failed to save language setting: {e}") } else { format!("保存语言设置失败：{e}") })),
                }
            }
            Cmd::RecordBaseline => {
                if self.samples.len() < 5 {
                    self.notify(crate::i18n::tr("至少积累 5 次采样后才能记录基线"));
                } else {
                    let start = self.samples.len().saturating_sub(60);
                    let view = baseline_view(&self.samples[start..]);
                    self.log(&if crate::i18n::en() { format!("Performance baseline recorded ({} samples).", view.count) } else { format!("已记录性能基线（{} 次采样）。", view.count) }, "info");
                    self.notify(&if crate::i18n::en() { format!("Baseline recorded ({} samples)", view.count) } else { format!("已记录基线（{} 次采样）", view.count) });
                    self.baseline = Some(view);
                    self.baseline_index = self.samples.len();
                }
            }
            Cmd::ClearBaseline => {
                self.baseline = None;
                self.baseline_index = self.samples.len();
                self.notify(crate::i18n::tr("已清除性能基线"));
            }
            Cmd::ExportMetrics => {
                let path = store::data_dir().join("YGY-performance.csv");
                let mut text = String::from(String::from(if crate::i18n::en() { "\u{feff}Time,Total CPU %,Memory %,DPC %,ISR %,Interrupts/sec\n" } else { "\u{feff}时间,总 CPU 百分比,内存百分比,DPC 百分比,ISR 百分比,中断每秒\n" }));
                for s in &self.samples {
                    text.push_str(&format!("{},{:.1},{:.1},{:.3},{:.3},{:.0}\n", s.time, s.cpu, s.memory, s.dpc, s.isr, s.rate));
                }
                if let Err(e) = std::fs::create_dir_all(store::data_dir()) {
                    self.notify(&(if crate::i18n::en() { format!("Export failed: {e}") } else { format!("导出失败：{e}") }));
                } else {
                    match std::fs::write(&path, text.as_bytes()) {
                        Ok(()) => {
                            self.log(&if crate::i18n::en() { format!("Performance metrics exported: {}", path.display()) } else { format!("性能指标已导出：{}", path.display()) }, "info");
                            self.notify(&if crate::i18n::en() { format!("Exported: {}", path.display()) } else { format!("已导出：{}", path.display()) });
                        }
                        Err(e) => self.notify(&(if crate::i18n::en() { format!("Export failed: {e}") } else { format!("导出失败：{e}") })),
                    }
                }
            }
            Cmd::ExportActivity => {
                let path = store::data_dir().join("YGY-audit-full.txt");
                let mut text = String::new();
                for e in &self.activity {
                    text.push_str(&format!("{}  [{}]  {}\n", if e.timestamp.is_empty() { e.time.clone() } else { e.timestamp.clone() }, e.level, crate::i18n::tr_log(&e.text)));
                }
                if let Err(e) = std::fs::create_dir_all(store::data_dir()) {
                    self.notify(&(if crate::i18n::en() { format!("Export failed: {e}") } else { format!("导出失败：{e}") }));
                } else {
                    match std::fs::write(&path, text.as_bytes()) {
                        Ok(()) => {
                            self.notify(&if crate::i18n::en() { format!("Full audit exported: {}", path.display()) } else { format!("已导出完整审计：{}", path.display()) });
                        }
                        Err(e) => self.notify(&(if crate::i18n::en() { format!("Export failed: {e}") } else { format!("导出失败：{e}") })),
                    }
                }
            }
            Cmd::SampleNow => {
                self.force_tick = true;
                self.notify(crate::i18n::tr("已触发立即采样"));
            }
            Cmd::ImportSettings(path) => {
                let Some(doc) = store::read_json(std::path::Path::new(&path)) else {
                    self.notify(crate::i18n::tr("导入失败：不是有效的 JSON 文件"));
                    return;
                };
                let obj = doc.get("settings").and_then(|v| v.as_object()).or_else(|| doc.as_object());
                match obj {
                    None => self.notify(crate::i18n::tr("导入失败：设置必须是 JSON 对象")),
                    Some(map) => {
                        let mut merged = self.settings.data.clone();
                        let mut applied = 0usize;
                        for (k, v) in map {
                            if merged.contains_key(k) {
                                merged.insert(k.clone(), v.clone());
                                applied += 1;
                            }
                        }
                        if applied == 0 {
                            self.notify(crate::i18n::tr("导入失败：没有可识别的设置项"));
                        } else {
                            self.settings.data = merged;
                            match self.settings.save() {
                                Ok(()) => {
                                    crate::i18n::apply_pref(&self.settings.str_of("language", "system"));
                                    crate::tray::set_enabled(self.settings.bool_of("showTrayIcon", true));
                                    self.update_tray_tip();
                                    self.log(&(if crate::i18n::en() { format!("Imported {applied} setting(s): {path}") } else { format!("已导入 {applied} 项设置：{path}") }), "info");
                                    self.notify(&(if crate::i18n::en() { format!("Imported {applied} setting(s)") } else { format!("已导入 {applied} 项设置") }));
                                    self.force_tick = true;
                                }
                                Err(e) => self.notify(&(if crate::i18n::en() { format!("Save failed: {e}") } else { format!("保存失败：{e}") })),
                            }
                        }
                    }
                }
            }
            Cmd::OpenSettingsFile => {
                let path = store::settings_path();
                let _ = self.settings.save();
                winapi::shell_open(&path.to_string_lossy());
            }
            Cmd::SetStartup { enabled, resume } => {
                match store::startup_set(enabled, enabled && resume) {
                    Ok(()) => {
                        self.startup = store::startup_status();
                        let text = if enabled { crate::i18n::tr("已启用登录启动") } else { crate::i18n::tr("已关闭登录启动") };
                        self.log(&(if crate::i18n::en() { format!("Startup settings: {text}") } else { format!("启动设置：{text}") }), "info");
                        self.notify(text);
                    }
                    Err(e) => {
                        self.log(&(if crate::i18n::en() { format!("Failed to apply startup settings: {e}") } else { format!("启动设置失败：{e}") }), "error");
                        self.notify(&(if crate::i18n::en() { format!("Failed to apply startup settings: {e}") } else { format!("启动设置失败：{e}") }));
                    }
                }
            }
            Cmd::QuitAndRestore => {
                crate::tray::shutdown();
                let mut logged = false;
                {
                    let activity = &mut self.activity;
                    let mut log = |t: &str, l: &str| {
                        push_log(activity, t, l);
                        logged = true;
                    };
                    self.engine.tick(&self.rows, winapi::foreground_pid(), &self.rules, &self.cores, &self.masks, false, &mut log);
                    self.gameboost.restore(crate::i18n::tr("程序退出"), &mut log);
                }
                self.undo_all_direct();
                if self.awake != "off" {
                    winapi::set_awake("off");
                }
                if let Some(back) = self.power_before.clone().or_else(|| self.power_owned.clone()) {
                    let _ = engine::set_plan(&back);
                    self.power_owned = None;
                    self.power_before = None;
                    self.prev_plan = Some(back);
                }
                let target = self.prev_plan.clone().or_else(|| {
                    if self.settings.bool_of("restoreDefaultPowerPlanOnExit", true) {
                        let id = self.settings.str_of("defaultPowerPlanId", "");
                        if id.is_empty() { None } else { Some(id) }
                    } else {
                        None
                    }
                });
                if let Some(guid) = target {
                    let _ = engine::set_plan(&guid);
                }
                if logged {
                    push_log(&mut self.activity, crate::i18n::tr("退出并恢复：已还原本会话调整。"), "info");
                }
                let _ = store::save_activity(&self.activity);
                std::process::exit(0);
            }
        }
    }

    fn finish_measure(&mut self) {
        let Some(run) = self.measure_run.take() else {
            return;
        };
        if run.samples.is_empty() {
            self.log(crate::i18n::tr("中断测量失败：没有采到样本。"), "error");
            self.notify(crate::i18n::tr("未能采集中断数据"));
            return;
        }
        let n = run.samples.len() as f32;
        let mut cpus: Vec<IntCpuRow> = Vec::new();
        for (i, core) in self.cores.iter().enumerate() {
            if !run.samples.iter().all(|s| s.get(i).is_some()) {
                continue;
            }
            let mut busy = 0.0f32;
            let mut dpc = 0.0f32;
            let mut isr = 0.0f32;
            let mut rate = 0.0f32;
            for s in &run.samples {
                let v = s[i];
                busy += v.0;
                dpc += v.1;
                isr += v.2;
                rate += v.3;
            }
            busy /= n;
            dpc /= n;
            isr /= n;
            rate /= n;
            let (program, driver_share) = cpu_driver_split(busy, isr, dpc);
            cpus.push(IntCpuRow {
                token: core.token(),
                cpu: core.logical as u32,
                isr,
                dpc,
                latency: isr + dpc,
                rate,
                busy,
                program,
                driver_share,
                delta: None,
                status: "flat".to_string(),
            });
        }
        let total_latency = if cpus.is_empty() { 0.0 } else { cpus.iter().map(|c| c.latency).sum::<f32>() / cpus.len() as f32 };
        let total_rate = if cpus.is_empty() { 0.0 } else { cpus.iter().map(|c| c.rate).sum::<f32>() / cpus.len() as f32 };
        let mut hot: Option<(String, f32, f32)> = None;
        let mut busiest_cpu: Option<String> = None;
        if !cpus.is_empty() {
            let avg = cpus.iter().map(|c| c.latency).sum::<f32>() / cpus.len() as f32;
            if let Some(h) = cpus.iter().max_by(|a, b| a.latency.partial_cmp(&b.latency).unwrap_or(std::cmp::Ordering::Equal)) {
                busiest_cpu = Some(h.token.clone());
                if h.latency > 2.0 * avg && h.latency > 1.0 {
                    hot = Some((h.token.clone(), h.latency, avg));
                }
            }
        }
        let has_baseline = self.int_baseline.is_some();
        let mut latency_delta = None;
        let mut latency_status = "flat".to_string();
        let mut rate_delta = None;
        let mut rate_status = "flat".to_string();
        if let Some(prev) = &self.int_baseline {
            for cpu in cpus.iter_mut() {
                if let Some(old) = prev.cpus.iter().find(|c| c.token == cpu.token) {
                    let delta = cpu.latency - old.latency;
                    cpu.delta = Some(delta);
                    cpu.status = if delta > 0.05 { "up" } else if delta < -0.05 { "down" } else { "flat" }.to_string();
                }
            }
            let dl = total_latency - prev.total_latency;
            latency_delta = Some(dl);
            latency_status = if dl > 0.05 { "up" } else if dl < -0.05 { "down" } else { "flat" }.to_string();
            let dr = total_rate - prev.total_rate;
            rate_delta = Some(dr);
            rate_status = if dr > 0.5 { "up" } else if dr < -0.5 { "down" } else { "flat" }.to_string();
        }
        let secs = run.seconds;
        let result = IntMeasure {
            time: store::now_iso(),
            seconds: secs,
            cpus,
            total_latency,
            total_rate,
            latency_delta,
            latency_status,
            rate_delta,
            rate_status,
            busiest_cpu,
            hot,
            has_baseline,
            top_driver: "—".to_string(),
            driver_error: crate::i18n::tr("未随包附带 ETW 驱动追踪器；逐核心计数器仍可用").to_string(),
        };
        let max_latency = result.cpus.iter().map(|c| c.latency).fold(0.0f32, f32::max);
        let text = if crate::i18n::en() { format!("Interrupt measurement complete: {}s; peak latency {:.2}%", secs.round() as u32, max_latency) } else { format!("中断测量完成：{} 秒；最高延迟 {:.2}%", secs.round() as u32, max_latency) };
        self.log(&text, "info");
        self.notify(&text);
        if self.int_baseline.is_none() {
            self.int_baseline = Some(result.clone());
        }
        self.int_measure = Some(result);
    }

    fn undo_all_direct(&mut self) {
        let records = std::mem::take(&mut self.direct_records);
        for rec in records {
            if let Ok(current) = winapi::read_current(rec.pid, rec.birth, &rec.field) {
                if current == rec.applied {
                    let _ = winapi::replace_field(rec.pid, rec.birth, &rec.field, &current, &rec.original);
                }
            }
        }
    }

    fn is_editable(&self, pid: u32, path: &str) -> bool {
        if pid == self.own_pid || self.own_session == 0 {
            return false;
        }
        if path.to_lowercase().starts_with(&self.windows_root) {
            return false;
        }
        winapi::process_session(pid) == self.own_session
    }

    fn tick(&mut self, dt: f32) {
        // system-wide CPU
        let (idle, kernel, user) = winapi::system_times();
        let mut cpu_total: Option<f32> = None;
        if let Some((pi, pk, pu)) = self.prev_sys {
            let d_idle = idle.wrapping_sub(pi) as f64;
            let d_kernel = kernel.wrapping_sub(pk) as f64;
            let d_user = user.wrapping_sub(pu) as f64;
            let total = d_kernel + d_user;
            if total > 0.0 {
                self.total_delta = total;
                cpu_total = Some((((total - d_idle) / total * 100.0).clamp(0.0, 100.0)) as f32);
            }
        }
        self.prev_sys = Some((idle, kernel, user));
        self.cpu_total = cpu_total;
        if let Some(v) = cpu_total {
            self.cpu_history.push_back(v);
            while self.cpu_history.len() > 120 {
                self.cpu_history.pop_front();
            }
        }
        let total_delta = self.total_delta;

        // processes
        let mut next_cpu: HashMap<(u32, u64), u64> = HashMap::new();
        let mut rows: Vec<ProcRow> = Vec::new();
        for (pid, snap_name, threads) in winapi::snapshot_pids() {
            match winapi::quick_info(pid) {
                Some(q) => {
                    let name = winapi::basename(&q.path);
                    let delta = self.prev_cpu.get(&(pid, q.birth)).map(|prev| q.cpu_time.saturating_sub(*prev)).unwrap_or(0);
                    let cpu = if total_delta > 0.0 && delta > 0 { (delta as f64 / total_delta * 100.0) as f32 } else { 0.0 };
                    let editable = self.is_editable(pid, &q.path);
                    next_cpu.insert((pid, q.birth), q.cpu_time);
                    rows.push(ProcRow {
                        pid,
                        name,
                        path: q.path,
                        birth: q.birth,
                        cpu,
                        memory_mb: q.working_set as f64 / 1_048_576.0,
                        private_mb: q.private as f64 / 1_048_576.0,
                        priority: q.priority,
                        efficiency: q.efficiency,
                        threads,
                        editable,
                    });
                }
                None => rows.push(ProcRow {
                    pid,
                    name: snap_name,
                    path: String::new(),
                    birth: 0,
                    cpu: 0.0,
                    memory_mb: 0.0,
                    private_mb: 0.0,
                    priority: 0,
                    efficiency: 0,
                    threads,
                    editable: false,
                }),
            }
        }
        self.prev_cpu = next_cpu;
        rows.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));

        // memory
        let (mem_pct, mem_used, mem_total) = winapi::memory_status();
        self.mem_percent = Some(mem_pct);
        self.mem_used_mb = mem_used;
        self.mem_total_mb = mem_total;
        self.mem_history.push_back(mem_pct);
        while self.mem_history.len() > 120 {
            self.mem_history.pop_front();
        }

        // interrupts / DPC per CPU
        let perf = winapi::query_processor_perf();
        let mut intr = Vec::new();
        if !perf.is_empty() && self.prev_perf.len() == perf.len() {
            for (i, (cur, prev)) in perf.iter().zip(self.prev_perf.iter()).enumerate() {
                let d_idle = (cur.idle - prev.idle) as f32;
                let d_kernel = (cur.kernel - prev.kernel) as f32;
                let d_user = (cur.user - prev.user) as f32;
                let d_dpc = (cur.dpc - prev.dpc) as f32;
                let d_int = (cur.interrupt - prev.interrupt) as f32;
                let d_cnt = cur.interrupt_count.wrapping_sub(prev.interrupt_count) as f32;
                let total = d_kernel + d_user;
                if total > 0.0 {
                    intr.push(InterruptRow {
                        cpu: i,
                        load: ((total - d_idle) / total * 100.0).clamp(0.0, 100.0),
                        dpc: (d_dpc / total * 100.0).clamp(0.0, 100.0),
                        isr: (d_int / total * 100.0).clamp(0.0, 100.0),
                        rate: d_cnt / dt.max(0.05),
                    });
                } else {
                    intr.push(InterruptRow { cpu: i, load: 0.0, dpc: 0.0, isr: 0.0, rate: 0.0 });
                }
            }
        }
        self.prev_perf = perf;
        self.interrupts = intr;

        if self.measure_run.is_some() {
            let sample: Vec<(f32, f32, f32, f32)> = self.interrupts.iter().map(|r| (r.load, r.dpc, r.isr, r.rate)).collect();
            let mut finish = false;
            if let Some(run) = self.measure_run.as_mut() {
                run.elapsed += dt;
                if !sample.is_empty() {
                    run.samples.push(sample);
                }
                if run.elapsed >= run.seconds {
                    finish = true;
                }
            }
            if finish {
                self.finish_measure();
            }
        }

        // metrics history for diagnostics baseline / CSV export
        {
            let n = self.interrupts.len().max(1) as f64;
            let dpc = self.interrupts.iter().map(|r| r.dpc as f64).sum::<f64>() / n;
            let isr = self.interrupts.iter().map(|r| r.isr as f64).sum::<f64>() / n;
            let rate = self.interrupts.iter().map(|r| r.rate as f64).sum::<f64>();
            self.samples.push(Sample {
                time: winapi::local_time_text(),
                cpu: cpu_total.unwrap_or(0.0) as f64,
                memory: mem_pct as f64,
                dpc,
                isr,
                rate,
            });
            if self.samples.len() > 4000 {
                let excess = self.samples.len() - 4000;
                self.samples.drain(0..excess);
                self.baseline_index = self.baseline_index.saturating_sub(excess);
            }
        }

        // rules + Game Boost
        let foreground = winapi::foreground_pid();
        self.foreground = foreground;
        let mut logged = false;
        {
            let activity = &mut self.activity;
            let mut log = |t: &str, l: &str| {
                push_log(activity, t, l);
                logged = true;
            };
            if self.running {
                self.engine.tick(&rows, foreground, &self.rules, &self.cores, &self.masks, true, &mut log);
            } else if self.engine.tracked() > 0 {
                self.engine.tick(&rows, foreground, &self.rules, &self.cores, &self.masks, false, &mut log);
            }
            self.gameboost.tick(&rows, foreground, &mut self.settings, &self.cores, &self.brand, &mut log);
        }
        let desired_awake = if self.awake == "display" {
            "display"
        } else if self.awake == "system" || self.engine.sleep_keep {
            "system"
        } else {
            "off"
        };
        if desired_awake != self.applied_awake {
            winapi::set_awake(desired_awake);
            self.applied_awake = desired_awake.to_string();
        }
        if logged {
            let _ = store::save_activity(&self.activity);
        }
        self.update_power_links(&rows);
        self.rows = rows;
        self.tick_count += 1;
        self.last_sample = winapi::local_time_text();
        self.dirty = true;
    }

    fn publish(&mut self) {
        self.update_tray_tip();
        self.seq += 1;
        let comp_slice: &[Sample] = if self.baseline.is_some() && self.baseline_index < self.samples.len() {
            let start = self.baseline_index.max(self.samples.len().saturating_sub(30));
            &self.samples[start..]
        } else {
            &[]
        };
        let comparison = baseline_view(comp_slice);
        let comparison_count = comparison.count;
        let snap = Snapshot {
            seq: self.seq,
            processes: self.rows.clone(),
            cores: self.cores.clone(),
            topology_error: self.topology_error.clone(),
            cpu_total: self.cpu_total,
            cpu_history: self.cpu_history.iter().cloned().collect(),
            mem_history: self.mem_history.iter().cloned().collect(),
            mem_percent: self.mem_percent,
            mem_used_mb: self.mem_used_mb,
            mem_total_mb: self.mem_total_mb,
            interrupts: self.interrupts.clone(),
            foreground: self.foreground,
            running: self.running,
            tracked: self.engine.tracked(),
            matched: self.engine.matched,
            rules: self.rules.clone(),
            rules_error: self.rules_error.clone(),
            masks: self.masks.clone(),
            tweaks: self.tweaks.clone(),
            tweaks_loading: self.tweaks_loading,
            pending_tweaks: self.pending_tweaks,
            pending_tweak_ids: self.pending_tweak_ids.clone(),
            awake: self.awake.clone(),
            gb: self.gameboost.view(&self.settings),
            activity: self.activity.clone(),
            plans: self.plans.clone(),
            prev_plan: self.prev_plan.clone(),
            power_error: self.power_error.clone(),
            embedded_plans: embedded_plan_views(&self.plans, &self.cpu_vendor),
            cpu_vendor: self.cpu_vendor.clone(),
            power_links: self.power_links.clone(),
            power_auto: self.power_auto,
            power_owned: self.power_owned.clone(),
            power_before: self.power_before.clone(),
            power_active_target: self.power_active_target.clone(),
            power_issue: self.power_issue.clone(),
            device_view: self.device_view.clone(),
            device_plan: self.device_plan.clone(),
            int_measure: self.int_measure.clone(),
            int_baseline: self.int_baseline.clone(),
            int_measuring: self.measure_run.as_ref().map(|r| (r.seconds - r.elapsed).max(0.0)),
            int_backups: self.device_view.backups,
            baseline: self.baseline.clone(),
            comparison,
            comparison_count,
            startup: self.startup.clone(),
            direct_count: self.direct_records.len(),
            toast: self.toast.clone(),
            toast_seq: self.toast_seq,
            admin: self.admin,
            settings: self.settings.clone(),
            data_dir: store::data_dir().to_string_lossy().to_string(),
            tick_count: self.tick_count,
            last_sample: self.last_sample.clone(),
        };
        if let Ok(mut guard) = self.shared.lock() {
            *guard = snap;
        }
    }
}

#[cfg(test)]
mod embedded_tests {
    use super::*;

    #[test]
    fn embedded_views_report_installed_active_and_legacy_alias() {
        let plans = vec![
            PowerPlan { guid: "381b4222-f694-41f0-9685-ff5bb260df2e".into(), name: "平衡".into(), active: false },
            PowerPlan { guid: "97e1cc2c-cf2c-4f17-b56b-0a537bd7d333".into(), name: "YGY（AMD）".into(), active: false },
            PowerPlan { guid: "1a90178b-aefa-49ba-8e4a-089b7d3f83e8".into(), name: "YGY1.1".into(), active: true },
        ];
        let views = embedded_plan_views(&plans, "intel");
        let amd = views.iter().find(|v| v.key == "amd").unwrap();
        assert!(amd.installed && !amd.active && !amd.recommended);
        let intel = views.iter().find(|v| v.key == "intel").unwrap();
        assert!(intel.installed && intel.active && intel.recommended, "legacy YGY1.1 must count as the Intel plan and be marked active");
        assert_eq!(intel.guid.as_deref(), Some("1a90178b-aefa-49ba-8e4a-089b7d3f83e8"));
    }
}
