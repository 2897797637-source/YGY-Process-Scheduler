//! egui front-end: charcoal VODKA-inspired dark UI, capsule navigation, hero home page
//! with the live scene + CPU emblem, tweak cards with switches and blue/grey
//! capsule scrollbars.

use crate::engine::{self, GbView, ProcRow, Rule, ASSIGNMENTS, CPU_KINDS, EFFICIENCY_MODES, IO_PRIORITIES, MEMORY_PRIORITIES, PRIORITIES, SCOPES};
use crate::tweaks::TweakStatus;
use crate::winapi;
use crate::worker::{Cmd, Snapshot};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontId, Frame, Layout, Margin, Rect, RichText, Rounding, Sense, Stroke, TextureHandle, TextureOptions, Ui};
use std::collections::HashSet;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BG: Color32 = Color32::from_rgb(0x10, 0x10, 0x11);
const PANEL: Color32 = Color32::from_rgb(0x1c, 0x1c, 0x1d);
const CARD: Color32 = Color32::from_rgb(0x23, 0x23, 0x26);
const CARD_LINE: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3f);
const FIELD: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2f);
const TEXT: Color32 = Color32::from_rgb(0xf3, 0xf3, 0xf4);
const MUTED: Color32 = Color32::from_rgb(0xaa, 0xaa, 0xb0);
const ACCENT: Color32 = Color32::from_rgb(0xb9, 0xdd, 0xf3);
const TRACK: Color32 = Color32::from_rgb(0x2f, 0x7d, 0xf6);
const THUMB: Color32 = Color32::from_rgb(0x8a, 0x8a, 0x8f);
const DOT_ON: Color32 = Color32::from_rgb(0x8f, 0xd6, 0xb0);
const DOT_OFF: Color32 = Color32::from_rgb(0x9a, 0x9a, 0xa2);
const DOT_NA: Color32 = Color32::from_rgb(0x66, 0x66, 0x6d);
const WARN: Color32 = Color32::from_rgb(0xf0, 0xa0, 0x8a);
const GOOD: Color32 = Color32::from_rgb(0x9c, 0xd8, 0xb7);

const PAGES: [&str; 10] = ["总览", "进程", "CPU 掩码", "规则", "电源", "诊断", "活动", "系统微调", "中断", "设置"];
const PAGE_COPY: [(&str, &str, &str); 9] = [
    ("01 / PROCESSES", "进程", "实时查看进程、CPU 占用、工作集与当前优先级。"),
    ("02 / CPU SETS", "CPU 掩码", "按 Windows 处理器组选择逻辑 CPU，并将选中的核心用于规则。"),
    ("03 / POLICIES", "规则", "按 EXE 精确匹配，支持始终、仅前台与仅后台。"),
    ("04 / POWER", "电源计划", "临时切换本机已有计划，不修改计划内容。"),
    ("05 / TELEMETRY", "性能诊断", "查看会话内的 CPU、内存趋势与性能基线。"),
    ("06 / ACTIVITY", "活动记录", "查看本会话的规则应用、跳过、失败和恢复。"),
    ("07 / SESSION", "系统微调", "调整本次会话的选项，或打开 Windows 系统设置。"),
    ("08 / INTERRUPTS", "中断监测", "查看 ISR、DPC 时间占比和硬件中断计数。"),
    ("09 / SETTINGS", "设置", "本机运行 · 深色主题 · 无云端连接"),
];

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("cjk".to_owned(), egui::FontData::from_owned(bytes));
            fonts.families.entry(egui::FontFamily::Proportional).or_default().push("cjk".to_owned());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("cjk".to_owned());
            break;
        }
    }
    ctx.set_fonts(fonts);
}

fn load_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<(TextureHandle, egui::Vec2)> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let color = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    let handle = ctx.load_texture(name, color, TextureOptions::LINEAR);
    Some((handle, vec2(w as f32, h as f32)))
}

// ---------------- custom widgets ----------------

fn toggle_switch(ui: &mut Ui, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(46.0, 26.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_with_time(resp.id, on, 0.10);
        let bg = lerp_color(Color32::from_rgb(0x26, 0x26, 0x2a), Color32::from_rgb(0x8a, 0x8a, 0x8f), t);
        let painter = ui.painter();
        painter.rect_filled(rect, Rounding::same(13.0), bg);
        if t < 0.5 {
            painter.rect_stroke(rect.shrink(0.7), Rounding::same(12.3), Stroke::new(1.0, Color32::from_rgb(0x6a, 0x6a, 0x70)));
        }
        let cx = rect.left() + 13.0 + t * (rect.width() - 26.0);
        painter.circle_filled(pos2(cx, rect.center().y), 10.0, Color32::from_rgb(0xf4, 0xf4, 0xf6));
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Flat single-colour grey capsule thumb (no inner core, no gloss).
fn paint_thumb(painter: &egui::Painter, rect: Rect) {
    let r = (rect.width() / 2.0).min(6.0);
    painter.rect_filled(rect, Rounding::same(r), THUMB);
}

/// Vertical scroll area with the custom blue capsule track and flat grey capsule thumb.
fn capsule_scroll(ui: &mut Ui, id: &'static str, offset: &mut f32, add: impl FnOnce(&mut Ui)) {
    let full = ui.available_rect_before_wrap();
    let bar_w = 14.0;
    let view_w = (full.width() - bar_w - 8.0).max(80.0);
    let out = egui::ScrollArea::vertical()
        .id_source(id)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false])
        .max_width(view_w)
        .max_height(full.height())
        .scroll_offset(vec2(0.0, *offset))
        .show(ui, |ui| {
            ui.set_width(view_w);
            add(ui);
        });
    let content_h = out.content_size.y;
    let view_h = out.inner_rect.height().max(1.0);
    let max_off = (content_h - view_h).max(0.0);
    *offset = out.state.offset.y.clamp(0.0, max_off);

    let bar_rect = Rect::from_min_max(pos2(full.right() - bar_w, full.top() + 2.0), pos2(full.right() - 2.0, full.bottom() - 2.0));
    let painter = ui.painter_at(full);
    painter.rect_filled(bar_rect, Rounding::same(bar_w / 2.0), TRACK);
    let span = (bar_rect.height() - 4.0).max(1.0);
    let thumb_h = if max_off > 0.5 { (span * (view_h / content_h.max(1.0))).clamp(40.0, span) } else { span };
    let frac = if max_off > 0.5 { (*offset / max_off).clamp(0.0, 1.0) } else { 0.0 };
    let top = bar_rect.top() + 2.0 + (span - thumb_h) * frac;
    let thumb_rect = Rect::from_min_size(pos2(bar_rect.left() + 1.5, top), vec2(bar_rect.width() - 3.0, thumb_h));
    paint_thumb(&painter, thumb_rect);

    if max_off > 0.5 {
        let hit = Rect::from_min_max(pos2(full.right() - bar_w - 3.0, full.top()), pos2(full.right(), full.bottom()));
        let resp = ui.interact(hit, ui.id().with((id, "capsule-bar")), Sense::click_and_drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.dragged() || resp.clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                let travel = (span - thumb_h).max(1.0);
                let rel = ((p.y - bar_rect.top() - 2.0 - thumb_h / 2.0) / travel).clamp(0.0, 1.0);
                *offset = rel * max_off;
                ui.ctx().request_repaint();
            }
        }
    }
}

fn card() -> Frame {
    Frame::none().fill(CARD).rounding(Rounding::same(10.0)).stroke(Stroke::new(1.0, CARD_LINE)).inner_margin(Margin::symmetric(16.0, 12.0))
}

fn small_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(12.0).color(TEXT))
        .fill(Color32::from_rgb(0x2c, 0x2c, 0x30))
        .rounding(Rounding::same(14.0))
        .min_size(vec2(64.0, 26.0))
}

fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(12.5).strong().color(Color32::from_rgb(0x10, 0x10, 0x12)))
        .fill(Color32::from_rgb(0xee, 0xee, 0xf0))
        .rounding(Rounding::same(15.0))
        .min_size(vec2(92.0, 30.0))
}

fn fmt_opt(v: Option<f32>, unit: &str, digits: usize) -> String {
    match v {
        Some(x) => format!("{:.*}{}", digits, x, unit),
        None => "—".to_string(),
    }
}

#[derive(Clone)]
enum Confirm {
    Tweak { name: String, label: String, enabled: bool },
    DeleteRule { index: usize, target: String },
    DeleteMask { id: String, name: String },
    DeletePowerPlan { guid: String, name: String },
    RuleSave { rule: Rule, index: Option<usize> },
    RestoreAllTweaks,
    Quit,
    ResetSettings,
    DeviceAffinity { instance_id: String, name: String, mask: u64 },
    DeviceMsi { instance_id: String, name: String, enabled: bool },
    DeviceEnabled { instance_id: String, name: String, enabled: bool },
    DeviceRestore { instance_id: String, name: String },
    DevicesRestoreAll,
    ApplyLayout { restart: bool },
    ApplyRss { adapter_id: String, name: String, base: i64, max: Option<i64> },
}

pub struct App {
    tx: Sender<Cmd>,
    shared: Arc<Mutex<Snapshot>>,
    snap: Snapshot,
    snap_seq: u64,
    page: usize,
    scene: Option<(TextureHandle, egui::Vec2)>,
    emblem: Option<(TextureHandle, egui::Vec2)>,
    icon: Option<TextureHandle>,
    toast_seen: u64,
    toast_until: f64,
    // per-page scroll offsets
    scroll_procs: f32,
    scroll_proc_side: f32,
    scroll_masks: f32,
    scroll_rules: f32,
    scroll_rule_side: f32,
    scroll_power: f32,
    scroll_diag: f32,
    scroll_activity: f32,
    scroll_tweaks: f32,
    scroll_interrupts: f32,
    scroll_settings: f32,
    // page-local state
    search: String,
    proc_filter: usize,
    proc_sort: usize,
    proc_selected: Option<(u32, u64)>,
    dp_priority: usize,
    dp_mem: usize,
    dp_io: usize,
    dp_eff: usize,
    dp_cpu: usize,
    dp_assign: usize,
    dp_selection: String,
    mask_name: String,
    mask_desc: String,
    mask_selected: HashSet<String>,
    mask_highlight: Option<String>,
    rule_target: String,
    rule_scope: usize,
    rule_priority: usize,
    rule_cpu: usize,
    rule_selection: String,
    rule_mem: usize,
    rule_io: usize,
    rule_eff: usize,
    rule_assign: usize,
    rule_pattern: bool,
    rule_enabled: bool,
    rule_prevent_sleep: bool,
    rule_editing: Option<usize>,
    rule_selected: Option<usize>,
    rule_error: String,
    power_selected: Option<String>,
    plink_target: String,
    plink_plan: usize,
    int_seconds: usize,
    int_mask: String,
    int_device: Option<String>,
    int_adapter: Option<String>,
    rss_base: String,
    rss_max: String,
    layout_restart: bool,
    gb_manual: String,
    gb_excluded: String,
    gb_bg: String,
    gb_apo: String,
    gb_sig: String,
    poll_text: String,
    poll_loaded: bool,
    startup_enabled: bool,
    startup_resume: bool,
    startup_sig: String,
    confirm: Option<Confirm>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        let ctx = &cc.egui_ctx;
        setup_fonts(ctx);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG;
        visuals.window_fill = PANEL;
        visuals.extreme_bg_color = FIELD;
        visuals.faint_bg_color = Color32::from_rgb(0x16, 0x16, 0x18);
        visuals.override_text_color = Some(TEXT);
        visuals.widgets.noninteractive.bg_fill = PANEL;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, CARD_LINE);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x28, 0x28, 0x2c);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x28, 0x28, 0x2c);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, CARD_LINE);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x34, 0x34, 0x3a);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x34, 0x34, 0x3a);
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x55, 0x55, 0x5c));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
        visuals.widgets.active.bg_fill = Color32::from_rgb(0x3a, 0x3a, 0x42);
        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0x3a, 0x3a, 0x42);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
        visuals.selection.bg_fill = Color32::from_rgb(0x30, 0x30, 0x35);
        visuals.selection.stroke = Stroke::new(1.0, ACCENT);
        visuals.window_rounding = Rounding::same(12.0);
        visuals.window_stroke = Stroke::new(1.0, CARD_LINE);
        visuals.window_shadow = egui::epaint::Shadow::NONE;
        visuals.popup_shadow = egui::epaint::Shadow::NONE;
        ctx.set_visuals(visuals);
        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 5.0);
        style.spacing.interact_size.y = 28.0;
        ctx.set_style(style);

        let scene = load_texture(ctx, "scene", include_bytes!("../assets/scene-native.png"));
        let emblem = load_texture(ctx, "emblem", include_bytes!("../assets/hero-emblem.png"));
        let icon = load_texture(ctx, "icon", include_bytes!("../assets/ygy-icon.png")).map(|(t, _)| t);

        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Arc::new(Mutex::new(Snapshot::empty()));
        crate::worker::spawn(ctx.clone(), rx, shared.clone());

        App {
            tx,
            shared,
            snap: Snapshot::empty(),
            snap_seq: u64::MAX,
            page: 0,
            scene,
            emblem,
            icon,
            toast_seen: 0,
            toast_until: 0.0,
            scroll_procs: 0.0,
            scroll_proc_side: 0.0,
            scroll_masks: 0.0,
            scroll_rules: 0.0,
            scroll_rule_side: 0.0,
            scroll_power: 0.0,
            scroll_diag: 0.0,
            scroll_activity: 0.0,
            scroll_tweaks: 0.0,
            scroll_interrupts: 0.0,
            scroll_settings: 0.0,
            search: String::new(),
            proc_filter: 0,
            proc_sort: 0,
            proc_selected: None,
            dp_priority: 0,
            dp_mem: 0,
            dp_io: 0,
            dp_eff: 0,
            dp_cpu: 0,
            dp_assign: 0,
            dp_selection: String::new(),
            mask_name: String::new(),
            mask_desc: String::new(),
            mask_selected: HashSet::new(),
            mask_highlight: None,
            rule_target: String::new(),
            rule_scope: 0,
            rule_priority: 0,
            rule_cpu: 0,
            rule_selection: String::new(),
            rule_mem: 0,
            rule_io: 0,
            rule_eff: 0,
            rule_assign: 0,
            rule_pattern: false,
            rule_enabled: true,
            rule_prevent_sleep: false,
            rule_editing: None,
            rule_selected: None,
            rule_error: String::new(),
            power_selected: None,
            plink_target: String::new(),
            plink_plan: 0,
            int_seconds: 0,
            int_mask: String::new(),
            int_device: None,
            int_adapter: None,
            rss_base: String::new(),
            rss_max: String::new(),
            layout_restart: true,
            gb_manual: String::new(),
            gb_excluded: String::new(),
            gb_bg: String::new(),
            gb_apo: String::new(),
            gb_sig: String::new(),
            poll_text: String::new(),
            poll_loaded: false,
            startup_enabled: false,
            startup_resume: false,
            startup_sig: String::new(),
            confirm: None,
        }
    }

    fn sync_snapshot(&mut self) {
        let guard = self.shared.lock().unwrap();
        if guard.seq != self.snap_seq {
            self.snap = guard.clone();
            self.snap_seq = self.snap.seq;
        }
    }

    fn page_header(&self, ui: &mut Ui, code: &str, title: &str, copy: &str) {
        ui.label(RichText::new(code).size(11.0).strong().color(MUTED));
        ui.add_space(2.0);
        ui.label(RichText::new(title).size(26.0).strong().color(TEXT));
        ui.label(RichText::new(copy).size(12.5).color(MUTED));
        ui.add_space(6.0);
    }

    // ---------------- home ----------------

    fn page_home(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        let rect = ui.max_rect();
        let (w, h) = (rect.width(), rect.height());
        let painter = ui.painter_at(rect);
        if let Some((scene, ssize)) = &self.scene {
            let fit = (w / ssize.x).max(h / ssize.y);
            let dw = ssize.x * fit;
            let dh = ssize.y * fit;
            let ox = (dw - w) / 2.0;
            let oy = (dh - h) / 2.0;
            let uv = Rect::from_min_max(pos2(ox / dw, oy / dh), pos2((ox + w) / dw, (oy + h) / dh));
            painter.image(scene.id(), rect, uv, Color32::WHITE);
            // darken the lower half so title + stat strip stay readable
            let top = rect.top() + h * 0.42;
            let span = (rect.bottom() - top).max(1.0);
            for i in 0..18 {
                let t0 = i as f32 / 18.0;
                let t1 = (i + 1) as f32 / 18.0;
                let tm = (t0 + t1) * 0.5;
                let a = (250.0 * tm.powf(1.35)) as u8;
                let band = Rect::from_min_max(pos2(rect.left(), top + span * t0), pos2(rect.right(), top + span * t1 + 1.0));
                painter.rect_filled(band, 0.0, Color32::from_rgba_unmultiplied(13, 13, 14, a));
            }
            if let Some((emblem, esize)) = &self.emblem {
                let cx = 737.0 * fit - ox + rect.left();
                let cy = 317.0 * fit - oy + rect.top();
                let radius = 187.0 * fit;
                let box_side = radius * 2.0 * 1.06;
                let scale = box_side / esize.x.max(esize.y);
                let ew = esize.x * scale;
                let eh = esize.y * scale;
                let ere = Rect::from_min_size(pos2(cx - ew / 2.0, cy - eh / 2.0), vec2(ew, eh));
                painter.image(emblem.id(), ere, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                painter.circle_stroke(pos2(cx, cy), radius, Stroke::new(2.2, Color32::from_rgba_unmultiplied(238, 238, 241, 150)));
            }
        } else {
            painter.rect_filled(rect, 0.0, Color32::from_rgb(0x25, 0x25, 0x26));
        }

        let gutter = (w * 0.036).max(29.0);
        let strip = 82.0;
        let top = rect.bottom() - strip;
        let heading = (w / 21.0).clamp(34.0, 58.0).min(h / 7.2);
        painter.text(pos2(rect.left() + gutter, rect.top() + 24.0), Align2::LEFT_CENTER, "YGY / 01", FontId::proportional(11.0), Color32::from_rgb(0xde, 0xde, 0xe3));
        painter.text(pos2(rect.right() - gutter, rect.top() + 24.0), Align2::RIGHT_CENTER, "本机调度控制台", FontId::proportional(11.0), Color32::from_rgb(0xde, 0xde, 0xe3));

        let enabled_rules = snap.rules.iter().filter(|r| r.enabled).count();
        let state_text = if snap.running {
            format!("●  调度运行中 · {} 个进程匹配", snap.matched)
        } else if snap.tracked > 0 {
            format!("●  尚有 {} 项待恢复", snap.tracked)
        } else {
            "●  调度已暂停".to_string()
        };
        painter.text(pos2(rect.left() + gutter, top - 55.0 - heading * 1.25), Align2::LEFT_CENTER, state_text, FontId::proportional(12.5), ACCENT);
        painter.text(pos2(rect.left() + gutter, top - 46.0), Align2::LEFT_BOTTOM, "进程调度", FontId::proportional(heading), TEXT);
        painter.text(pos2(rect.left() + gutter, top - 20.0), Align2::LEFT_BOTTOM, "为指定应用分配 CPU，未匹配的进程保持原样。", FontId::proportional(13.0), Color32::from_rgb(0xdd, 0xdd, 0xe0));

        // launch / stop button
        let can_launch = snap.running || snap.tracked > 0 || enabled_rules > 0;
        let (label, fill) = if snap.running {
            ("■   停止并恢复".to_string(), Color32::from_rgb(0xee, 0xee, 0xf0))
        } else if snap.tracked > 0 {
            ("↻   重试恢复".to_string(), Color32::from_rgb(0xee, 0xee, 0xf0))
        } else if can_launch {
            ("▶   启动调度".to_string(), Color32::from_rgb(0xee, 0xee, 0xf0))
        } else {
            ("▶   启动调度".to_string(), Color32::from_rgb(0xb7, 0xb7, 0xbc))
        };
        let btn_rect = Rect::from_min_size(pos2(rect.right() - gutter - 220.0, top - 29.0 - 58.0), vec2(220.0, 58.0));
        let btn = egui::Button::new(RichText::new(label).size(16.0).strong().color(Color32::from_rgb(0x10, 0x10, 0x12)))
            .fill(fill)
            .rounding(Rounding::same(29.0))
            .stroke(Stroke::NONE);
        let resp = ui.put(btn_rect, btn);
        if resp.clicked() && can_launch {
            let _ = tx.send(Cmd::ToggleRunning);
        }

        // stat strip
        painter.line_segment([pos2(rect.left() + gutter, top), pos2(rect.right() - gutter, top)], Stroke::new(1.0, Color32::from_rgb(0x2c, 0x2c, 0x30)));
        let captions = ["逻辑 CPU", "当前进程", "已启用规则", "总 CPU 负载"];
        let values = [
            snap.cores.len().to_string(),
            snap.processes.len().to_string(),
            enabled_rules.to_string(),
            fmt_opt(snap.cpu_total, "%", 0),
        ];
        let column = (w - 2.0 * gutter) / 4.0;
        for i in 0..4 {
            let x = rect.left() + gutter + i as f32 * column;
            painter.text(pos2(x, top + 22.0), Align2::LEFT_CENTER, captions[i], FontId::proportional(11.0), MUTED);
            painter.text(pos2(x, top + 52.0), Align2::LEFT_CENTER, &values[i], FontId::proportional(18.0), TEXT);
            if i > 0 {
                painter.line_segment([pos2(x - 18.0, top + 16.0), pos2(x - 18.0, rect.bottom() - 16.0)], Stroke::new(1.0, Color32::from_rgb(0x2c, 0x2c, 0x30)));
            }
        }
    }

    // ---------------- processes ----------------

    fn page_processes(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[0].0, PAGE_COPY[0].1, PAGE_COPY[0].2);
        let query = self.search.trim().to_lowercase();
        let mut rows: Vec<ProcRow> = snap
            .processes
            .iter()
            .filter(|p| {
                let ok_query = query.is_empty() || p.name.to_lowercase().contains(&query) || p.pid.to_string() == query || p.path.to_lowercase().contains(&query);
                let ok_filter = match self.proc_filter {
                    1 => p.editable,
                    2 => p.pid == snap.foreground,
                    _ => true,
                };
                ok_query && ok_filter
            })
            .cloned()
            .collect();
        match self.proc_sort {
            1 => rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            2 => rows.sort_by_key(|p| p.pid),
            3 => rows.sort_by(|a, b| b.memory_mb.partial_cmp(&a.memory_mb).unwrap_or(std::cmp::Ordering::Equal)),
            _ => rows.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal)),
        }
        let editable = snap.processes.iter().filter(|p| p.editable).count();
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("搜索进程名、PID 或路径").desired_width(220.0));
            ui.label(RichText::new("筛选").size(12.0).color(MUTED));
            egui::ComboBox::from_id_source("proc-filter").width(84.0).selected_text(["全部", "可编辑", "前台"][self.proc_filter]).show_ui(ui, |ui| {
                for (i, v) in ["全部", "可编辑", "前台"].iter().enumerate() {
                    ui.selectable_value(&mut self.proc_filter, i, *v);
                }
            });
            ui.label(RichText::new("排序").size(12.0).color(MUTED));
            egui::ComboBox::from_id_source("proc-sort").width(84.0).selected_text(["CPU", "名称", "PID", "内存"][self.proc_sort]).show_ui(ui, |ui| {
                for (i, v) in ["CPU", "名称", "PID", "内存"].iter().enumerate() {
                    ui.selectable_value(&mut self.proc_sort, i, *v);
                }
            });
            if ui.add(small_button("重采样")).clicked() {
                let _ = tx.send(Cmd::SampleNow);
            }
            ui.label(RichText::new(format!("共 {} 个 · 可调整 {} · 显示 {}", snap.processes.len(), editable, rows.len())).size(12.0).color(MUTED));
        });
        ui.add_space(4.0);

        let total_w = ui.available_width();
        let avail_h = ui.available_height().max(200.0);
        let side_w = 306.0_f32.min(total_w * 0.34);
        let main_w = (total_w - side_w - 12.0).max(320.0);
        let selected = self.proc_selected;
        let mut clicked: Option<(u32, u64)> = None;
        let mut side_action: Option<Cmd> = None;
        let mut open_rule_from: Option<String> = None;

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(main_w, avail_h), Layout::top_down(Align::LEFT), |ui| {
                Frame::none().fill(PANEL).rounding(Rounding::same(10.0)).inner_margin(Margin::symmetric(12.0, 7.0)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::Grid::new("proc-head").num_columns(6).spacing([10.0, 4.0]).show(ui, |ui| {
                        for (t, w) in [("PID", 50.0), ("进程", 190.0), ("CPU", 58.0), ("工作集", 74.0), ("优先级", 66.0), ("效率", 56.0)] {
                            ui.add_sized([w, 18.0], egui::Label::new(RichText::new(t).size(11.0).strong().color(MUTED)));
                        }
                        ui.end_row();
                    });
                });
                ui.add_space(4.0);
                let scroll = &mut self.scroll_procs;
                capsule_scroll(ui, "procs-scroll", scroll, |ui| {
                    Frame::none().fill(PANEL).rounding(Rounding::same(10.0)).inner_margin(Margin::symmetric(12.0, 7.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::Grid::new("proc-rows").num_columns(6).spacing([10.0, 3.0]).show(ui, |ui| {
                            for p in &rows {
                                let is_sel = selected == Some((p.pid, p.birth));
                                let dim = if p.editable { TEXT } else { Color32::from_rgb(0x8a, 0x8a, 0x90) };
                                ui.add_sized([50.0, 20.0], egui::Label::new(RichText::new(p.pid.to_string()).size(12.0).color(MUTED)));
                                let name_text = if p.pid == snap.foreground { format!("{} · 前台", p.name) } else { p.name.clone() };
                                let resp = ui.add_sized(
                                    [190.0, 20.0],
                                    egui::SelectableLabel::new(is_sel, RichText::new(name_text).size(12.5).color(if is_sel { Color32::from_rgb(0x10, 0x10, 0x12) } else { dim })),
                                );
                                if resp.clicked() {
                                    clicked = Some((p.pid, p.birth));
                                }
                                ui.add_sized([58.0, 20.0], egui::Label::new(RichText::new(format!("{:.1}%", p.cpu)).size(12.0).color(if p.cpu >= 1.0 { ACCENT } else { dim })));
                                ui.add_sized([74.0, 20.0], egui::Label::new(RichText::new(format!("{:.0} MB", p.memory_mb)).size(12.0).color(MUTED)));
                                let pri = if p.priority > 0 { engine::priority_label(p.priority) } else { "—" };
                                ui.add_sized([66.0, 20.0], egui::Label::new(RichText::new(pri).size(12.0).color(dim)));
                                let eco_txt = if p.efficiency == 1 { "Eco 开" } else { "—" };
                                ui.add_sized([56.0, 20.0], egui::Label::new(RichText::new(eco_txt).size(12.0).color(if p.efficiency == 1 { Color32::from_rgb(0x8f, 0xd6, 0xb0) } else { MUTED })));
                                ui.end_row();
                            }
                        });
                    });
                });
            });
            ui.allocate_ui_with_layout(vec2(side_w, avail_h), Layout::top_down(Align::LEFT), |ui| {
                let selected_row: Option<&ProcRow> = snap.processes.iter().find(|p| Some((p.pid, p.birth)) == selected);
                let mut off_side = self.scroll_proc_side;
                capsule_scroll(ui, "proc-side-scroll", &mut off_side, |ui| {
                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("进程详情").size(13.5).strong().color(TEXT));
                        match selected_row {
                            None => {
                                ui.label(RichText::new("从左侧选择一条进程以查看详情并直接调整。").size(12.0).color(MUTED));
                            }
                            Some(p) => {
                                ui.label(RichText::new(&p.name).size(14.5).strong().color(TEXT));
                                let eff = match p.efficiency {
                                    1 => "节能",
                                    2 => "关闭节能",
                                    0 => "系统管理",
                                    _ => "—",
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "PID {} · CPU {:.1}%\n工作集 {:.1} MB · 线程 {}\n优先级 {} · 效率 {}",
                                        p.pid,
                                        p.cpu,
                                        p.memory_mb,
                                        p.threads,
                                        engine::priority_label(p.priority),
                                        eff
                                    ))
                                    .size(12.0)
                                    .color(MUTED),
                                );
                                ui.add(egui::Label::new(RichText::new(if p.path.is_empty() { "路径不可读".to_string() } else { p.path.clone() }).size(11.0).color(MUTED)).wrap());
                                if ui.add_enabled(p.editable, small_button("从进程建立规则")).clicked() {
                                    open_rule_from = Some(if p.path.is_empty() { p.name.clone() } else { p.path.clone() });
                                }
                            }
                        }
                    });
                    ui.add_space(6.0);
                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("直接进程控制").size(13.5).strong().color(TEXT));
                        ui.label(RichText::new("只修改所选进程；外部改动会被保留。").size(11.0).color(MUTED));
                        let row = |ui: &mut Ui, label: &str, options: &[&str], idx: &mut usize| {
                            ui.horizontal(|ui| {
                                ui.add_sized([74.0, 22.0], egui::Label::new(RichText::new(label).size(12.0).color(MUTED)));
                                egui::ComboBox::from_id_source(format!("dp-{label}")).width(180.0).selected_text(options[*idx]).show_ui(ui, |ui| {
                                    for (i, v) in options.iter().enumerate() {
                                        ui.selectable_value(idx, i, *v);
                                    }
                                });
                            });
                        };
                        let pri_opts: Vec<&str> = std::iter::once("不改").chain(PRIORITIES.iter().map(|(l, _)| *l)).collect();
                        row(ui, "优先级", &pri_opts, &mut self.dp_priority);
                        let mem_opts: Vec<&str> = std::iter::once("不改").chain(MEMORY_PRIORITIES.iter().skip(1).map(|(_, l)| *l)).collect();
                        row(ui, "内存优先级", &mem_opts, &mut self.dp_mem);
                        let io_opts: Vec<&str> = std::iter::once("不改").chain(IO_PRIORITIES.iter().skip(1).map(|(_, l)| *l)).collect();
                        row(ui, "I/O 优先级", &io_opts, &mut self.dp_io);
                        let eff_opts: Vec<&str> = std::iter::once("不改").chain(EFFICIENCY_MODES.iter().skip(1).map(|(_, l)| *l)).collect();
                        row(ui, "效率模式", &eff_opts, &mut self.dp_eff);
                        let cpu_opts: Vec<&str> = CPU_KINDS.iter().map(|(_, l)| *l).collect();
                        row(ui, "CPU 策略", &cpu_opts, &mut self.dp_cpu);
                        let assign_opts: Vec<&str> = ASSIGNMENTS.iter().map(|(_, l)| *l).collect();
                        row(ui, "CPU 分配", &assign_opts, &mut self.dp_assign);
                        ui.horizontal(|ui| {
                            ui.add_sized([74.0, 22.0], egui::Label::new(RichText::new("核心/掩码").size(12.0).color(MUTED)));
                            ui.add(egui::TextEdit::singleline(&mut self.dp_selection).hint_text("G0:0,G0:1 / G0:L0 / 掩码名").desired_width(180.0));
                        });
                        ui.add_space(4.0);
                        let can_apply = selected_row.map(|p| p.editable).unwrap_or(false);
                        ui.horizontal(|ui| {
                            if ui.add_enabled(can_apply, primary_button("应用到进程")).clicked() {
                                if let Some(p) = selected_row {
                                    side_action = Some(Cmd::ApplyProcess {
                                        pid: p.pid,
                                        birth: p.birth,
                                        name: p.name.clone(),
                                        priority: if self.dp_priority > 0 { Some(PRIORITIES[self.dp_priority - 1].1) } else { None },
                                        memory_priority: if self.dp_mem > 0 { Some(self.dp_mem as i64) } else { None },
                                        io_priority: if self.dp_io > 0 { Some((self.dp_io - 1) as i64) } else { None },
                                        efficiency: if self.dp_eff > 0 { Some((self.dp_eff - 1) as i64) } else { None },
                                        cpu: CPU_KINDS[self.dp_cpu].0.to_string(),
                                        selection: self.dp_selection.trim().to_string(),
                                        assignment: ASSIGNMENTS[self.dp_assign].0.to_string(),
                                    });
                                }
                            }
                            if ui.add_enabled(can_apply && snap.direct_count > 0, small_button("撤销上次")).clicked() {
                                if let Some(p) = selected_row {
                                    side_action = Some(Cmd::UndoProcess { pid: p.pid, birth: p.birth });
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.add_enabled(can_apply, small_button("存为规则")).clicked() {
                                if let Some(p) = selected_row {
                                    let rule = Rule {
                                        target: if p.path.is_empty() { p.name.clone() } else { p.path.clone() },
                                        scope: "always".into(),
                                        priority: if self.dp_priority > 0 { PRIORITIES[self.dp_priority - 1].0.to_string() } else { "keep".into() },
                                        cpu: CPU_KINDS[self.dp_cpu].0.to_string(),
                                        selection: if matches!(CPU_KINDS[self.dp_cpu].0, "cache" | "logical" | "mask") { self.dp_selection.trim().to_string() } else { String::new() },
                                        enabled: true,
                                        memory_priority: if self.dp_mem > 0 { MEMORY_PRIORITIES[self.dp_mem].0.to_string() } else { "keep".into() },
                                        io_priority: if self.dp_io > 0 { IO_PRIORITIES[self.dp_io].0.to_string() } else { "keep".into() },
                                        efficiency: if self.dp_eff > 0 { EFFICIENCY_MODES[self.dp_eff].0.to_string() } else { "keep".into() },
                                        assignment: ASSIGNMENTS[self.dp_assign].0.to_string(),
                                        pattern: false,
                                        prevent_sleep: false,
                                    };
                                    match engine::validate_rule(&rule) {
                                        Ok(()) => {
                                            self.rule_error.clear();
                                            side_action = Some(Cmd::AddRule(rule));
                                        }
                                        Err(e) => {
                                            self.rule_error = format!("无法保存为规则：{}", e);
                                        }
                                    }
                                }
                            }
                            ui.label(RichText::new("保存为“始终”规则，作用于同名进程。").size(11.0).color(MUTED));
                        });
                        if !self.rule_error.is_empty() {
                            ui.label(RichText::new(&self.rule_error).size(11.5).color(WARN));
                        }
                    });
                });
                self.scroll_proc_side = off_side;
            });
        });
        if let Some(x) = clicked {
            self.proc_selected = Some(x);
        }
        if let Some(cmd) = side_action {
            let _ = tx.send(cmd);
        }
        if let Some(path) = open_rule_from {
            self.rule_target = path;
            self.rule_editing = None;
            self.page = 2;
        }
    }

    // ---------------- CPU masks ----------------

    fn page_masks(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[1].0, PAGE_COPY[1].1, PAGE_COPY[1].2);
        let tx2 = tx.clone();
        let mut goto_rule: Option<String> = None;
        let mut pending_cmd: Option<Cmd> = None;
        let mut pending_confirm: Option<Confirm> = None;
        let selected = &mut self.mask_selected;
        let mask_name = &mut self.mask_name;
        let mask_desc = &mut self.mask_desc;
        let highlight = &mut self.mask_highlight;
        let scroll = &mut self.scroll_masks;
        capsule_scroll(ui, "masks-scroll", scroll, |ui| {
            let available: Vec<&crate::winapi::CpuCore> = snap.cores.iter().filter(|c| c.available()).collect();
            selected.retain(|t| available.iter().any(|c| c.token() == *t));
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CPU Sets · 按缓存域与性能等级显示").size(14.0).strong().color(TEXT));
                    ui.label(RichText::new(format!("已选 {} / {} 个 · 点击行切换选择", selected.len(), available.len())).size(12.0).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add_enabled(!selected.is_empty(), primary_button("用于新建规则")).clicked() {
                            let mut tokens: Vec<String> = selected.iter().cloned().collect();
                            tokens.sort();
                            goto_rule = Some(tokens.join(","));
                        }
                    });
                });
                ui.horizontal(|ui| {
                    if ui.add(small_button("最高性能等级")).clicked() {
                        let levels: HashSet<u8> = available.iter().map(|c| c.efficiency).collect();
                        if let Some(max) = levels.iter().max() {
                            selected.clear();
                            for c in &available {
                                if c.efficiency == *max {
                                    selected.insert(c.token());
                                }
                            }
                        }
                    }
                    if ui.add(small_button("最低性能等级")).clicked() {
                        let levels: HashSet<u8> = available.iter().map(|c| c.efficiency).collect();
                        if let Some(min) = levels.iter().min() {
                            selected.clear();
                            for c in &available {
                                if c.efficiency == *min {
                                    selected.insert(c.token());
                                }
                            }
                        }
                    }
                    if ui.add(small_button("清空选择")).clicked() {
                        selected.clear();
                    }
                    ui.label(RichText::new("缓存域不代表 CCD 编号，不能据此识别 3D V-Cache。").size(11.5).color(MUTED));
                });
                if !snap.topology_error.is_empty() {
                    ui.label(RichText::new(&snap.topology_error).size(12.0).color(WARN));
                }
                ui.add_space(4.0);
                egui::Grid::new("cpu-grid").num_columns(6).spacing([12.0, 3.0]).show(ui, |ui| {
                    for (t, w) in [("逻辑 CPU", 90.0), ("物理核心", 76.0), ("缓存域", 84.0), ("性能等级", 76.0), ("CPU Set ID", 84.0), ("可选", 50.0)] {
                        ui.add_sized([w, 18.0], egui::Label::new(RichText::new(t).size(11.0).strong().color(MUTED)));
                    }
                    ui.end_row();
                    for c in &snap.cores {
                        let token = c.token();
                        let avail = c.available();
                        let on = selected.contains(&token);
                        let fg = if !avail { Color32::from_rgb(0x66, 0x66, 0x6d) } else if on { Color32::from_rgb(0x10, 0x10, 0x12) } else { TEXT };
                        let row_click = ui.add_enabled(avail, egui::SelectableLabel::new(on, RichText::new(&token).size(12.0).color(fg))).clicked();
                        ui.add_sized([76.0, 20.0], egui::Label::new(RichText::new(format!("C{}", c.core)).size(12.0).color(if on { TEXT } else { MUTED })));
                        ui.add_sized([84.0, 20.0], egui::Label::new(RichText::new(c.cache_token()).size(12.0).color(if on { TEXT } else { MUTED })));
                        ui.add_sized([76.0, 20.0], egui::Label::new(RichText::new(format!("等级 {}", c.efficiency)).size(12.0).color(if on { TEXT } else { MUTED })));
                        ui.add_sized([84.0, 20.0], egui::Label::new(RichText::new(c.id.to_string()).size(12.0).color(if on { TEXT } else { MUTED })));
                        ui.add_sized([50.0, 20.0], egui::Label::new(RichText::new(if avail { "是" } else { "否" }).size(12.0).color(if avail { DOT_ON } else { Color32::from_rgb(0x66, 0x66, 0x6d) })));
                        if row_click {
                            if on {
                                selected.remove(&token);
                            } else {
                                selected.insert(token.clone());
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("可复用命名核心掩码").size(14.0).strong().color(TEXT));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("名称").size(12.0).color(MUTED));
                    ui.add(egui::TextEdit::singleline(mask_name).hint_text("1–80 字符").desired_width(180.0));
                    ui.label(RichText::new("说明").size(12.0).color(MUTED));
                    ui.add(egui::TextEdit::singleline(mask_desc).hint_text("可选").desired_width(240.0));
                    let can_save = !selected.is_empty() && !mask_name.trim().is_empty();
                    if ui.add_enabled(can_save, primary_button("保存当前勾选")).clicked() {
                        let mut tokens: Vec<String> = selected.iter().cloned().collect();
                        tokens.sort();
                        pending_cmd = Some(Cmd::SaveMask { name: mask_name.trim().to_string(), description: mask_desc.trim().to_string(), tokens });
                        mask_name.clear();
                        mask_desc.clear();
                    }
                    if ui.add(small_button("刷新")).clicked() {
                        pending_cmd = Some(Cmd::RefreshMasks);
                    }
                });
                ui.add_space(4.0);
                egui::Grid::new("mask-rows").num_columns(5).spacing([12.0, 5.0]).show(ui, |ui| {
                    for (t, w) in [("名称", 150.0), ("核心数", 56.0), ("状态", 66.0), ("选择", 300.0), ("操作", 260.0)] {
                        ui.add_sized([w, 18.0], egui::Label::new(RichText::new(t).size(11.0).strong().color(MUTED)));
                    }
                    ui.end_row();
                    for m in &snap.masks {
                        let on = *highlight == Some(m.id.clone());
                        let resp = ui.add_sized(
                            [150.0, 20.0],
                            egui::SelectableLabel::new(on, RichText::new(&m.name).size(12.5).color(if on { Color32::from_rgb(0x10, 0x10, 0x12) } else { TEXT })),
                        );
                        if resp.clicked() {
                            *highlight = Some(m.id.clone());
                        }
                        ui.add_sized([56.0, 20.0], egui::Label::new(RichText::new(format!("{} 个", m.tokens.len())).size(12.0).color(MUTED)));
                        let state = if m.needs_review {
                            "需复核"
                        } else if m.is_default {
                            "默认"
                        } else if m.is_enabled {
                            "启用"
                        } else {
                            "停用"
                        };
                        ui.add_sized([66.0, 20.0], egui::Label::new(RichText::new(state).size(12.0).color(if m.is_default { DOT_ON } else if m.needs_review { WARN } else { MUTED })));
                        ui.add_sized([300.0, 20.0], egui::Label::new(RichText::new(m.tokens.join(",")).size(11.5).color(MUTED)).truncate());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let picked = *highlight == Some(m.id.clone());
                            if ui.add_enabled(picked, small_button("载入")).clicked() {
                                selected.clear();
                                for t in &m.tokens {
                                    selected.insert(t.clone());
                                }
                            }
                            if !m.is_default && ui.add_enabled(picked, small_button("设为默认")).clicked() {
                                pending_cmd = Some(Cmd::SetDefaultMask(m.id.clone()));
                            }
                            if ui.add_enabled(picked, small_button("复制")).clicked() {
                                pending_cmd = Some(Cmd::DuplicateMask(m.id.clone()));
                            }
                            let protected = m.name.eq_ignore_ascii_case("All Cores") || m.is_default;
                            if ui.add_enabled(picked && !protected, small_button("删除")).clicked() {
                                pending_confirm = Some(Confirm::DeleteMask { id: m.id.clone(), name: m.name.clone() });
                            }
                        });
                        ui.end_row();
                    }
                });
                ui.label(RichText::new("拓扑变化后自动标记“需复核”；All Cores 为不可删除的默认回退掩码。").size(11.5).color(MUTED));
            });
        });
        let _ = &tx2;
        if let Some(cmd) = pending_cmd {
            let _ = tx.send(cmd);
        }
        if let Some(c) = pending_confirm {
            self.confirm = Some(c);
        }
        if let Some(selection) = goto_rule {
            if let Some(idx) = CPU_KINDS.iter().position(|(k, _)| *k == "logical") {
                self.rule_cpu = idx;
            }
            self.rule_selection = selection;
            self.rule_editing = None;
            self.page = 2;
        }
    }

    // ---------------- rules ----------------

    fn reset_rule_form(&mut self) {
        self.rule_editing = None;
        self.rule_target.clear();
        self.rule_scope = 0;
        self.rule_priority = 0;
        self.rule_mem = 0;
        self.rule_io = 0;
        self.rule_eff = 0;
        self.rule_cpu = 0;
        self.rule_assign = 0;
        self.rule_selection.clear();
        self.rule_enabled = true;
        self.rule_pattern = false;
        self.rule_prevent_sleep = false;
        self.rule_error.clear();
    }

    fn load_rule_into_form(&mut self, r: &Rule) {
        self.rule_target = r.target.clone();
        self.rule_scope = SCOPES.iter().position(|(k, _)| *k == r.scope).unwrap_or(0);
        self.rule_priority = PRIORITIES.iter().position(|(k, _)| *k == r.priority).map(|i| i + 1).unwrap_or(0);
        self.rule_mem = MEMORY_PRIORITIES.iter().position(|(k, _)| *k == r.memory_priority).unwrap_or(0);
        self.rule_io = IO_PRIORITIES.iter().position(|(k, _)| *k == r.io_priority).unwrap_or(0);
        self.rule_eff = EFFICIENCY_MODES.iter().position(|(k, _)| *k == r.efficiency).unwrap_or(0);
        self.rule_cpu = CPU_KINDS.iter().position(|(k, _)| *k == r.cpu).unwrap_or(0);
        self.rule_assign = ASSIGNMENTS.iter().position(|(k, _)| *k == r.assignment).unwrap_or(0);
        self.rule_selection = r.selection.clone();
        self.rule_enabled = r.enabled;
        self.rule_pattern = r.pattern;
        self.rule_prevent_sleep = r.prevent_sleep;
        self.rule_error.clear();
    }

    fn build_rule_from_form(&mut self) -> Option<Rule> {
        let mut target = self.rule_target.trim().to_string();
        if !target.is_empty() && !target.contains('.') && !target.contains('\\') && !target.contains('/') && !target.contains('*') && !target.contains('?') {
            target.push_str(".exe");
        }
        let cpu = CPU_KINDS[self.rule_cpu].0;
        let rule = Rule {
            target,
            scope: SCOPES[self.rule_scope].0.to_string(),
            priority: if self.rule_priority == 0 { "keep".into() } else { PRIORITIES[self.rule_priority - 1].0.to_string() },
            cpu: cpu.to_string(),
            selection: if matches!(cpu, "cache" | "logical" | "mask") { self.rule_selection.trim().to_string() } else { String::new() },
            enabled: self.rule_enabled,
            memory_priority: MEMORY_PRIORITIES[self.rule_mem].0.to_string(),
            io_priority: IO_PRIORITIES[self.rule_io].0.to_string(),
            efficiency: EFFICIENCY_MODES[self.rule_eff].0.to_string(),
            assignment: ASSIGNMENTS[self.rule_assign].0.to_string(),
            pattern: self.rule_pattern,
            prevent_sleep: self.rule_prevent_sleep,
        };
        match engine::validate_rule(&rule) {
            Ok(()) => {
                self.rule_error.clear();
                Some(rule)
            }
            Err(e) => {
                self.rule_error = e;
                None
            }
        }
    }

    fn page_rules(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[2].0, PAGE_COPY[2].1, PAGE_COPY[2].2);
        let tx2 = tx.clone();
        if let Some(sel) = self.rule_selected {
            if sel >= snap.rules.len() {
                self.rule_selected = None;
            }
        }
        if let Some(ed) = self.rule_editing {
            if ed >= snap.rules.len() {
                self.rule_editing = None;
            }
        }
        let total_w = ui.available_width();
        let avail_h = ui.available_height().max(220.0);
        let side_w = 360.0_f32.min(total_w * 0.36);
        let main_w = (total_w - side_w - 12.0).max(320.0);
        let selected = self.rule_selected;
        let editing = self.rule_editing;
        let mut row_clicked: Option<usize> = None;
        let mut delete_req: Option<usize> = None;
        let mut browse_target: Option<String> = None;
        let mut save_req: Option<(Rule, Option<usize>)> = None;
        let mut reset_req = false;
        let tx_row = tx.clone();
        let tx_side = tx.clone();

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(main_w, avail_h), Layout::top_down(Align::LEFT), |ui| {
                card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("应用规则").size(14.0).strong().color(TEXT));
                        if ui.add_enabled(selected.is_some(), small_button("编辑选中")).clicked() {
                            if let Some(i) = selected {
                                if let Some(r) = snap.rules.get(i) {
                                    let r = r.clone();
                                    self.load_rule_into_form(&r);
                                    self.rule_editing = Some(i);
                                }
                            }
                        }
                        if ui.add_enabled(selected.is_some(), small_button("删除选中")).clicked() {
                            if let Some(i) = selected {
                                if snap.rules.get(i).is_some() {
                                    delete_req = Some(i);
                                }
                            }
                        }
                        if ui.add(small_button("重载规则")).clicked() {
                            let _ = tx2.send(Cmd::ReloadRules);
                        }
                        if ui.add_enabled(snap.running || snap.tracked > 0 || snap.rules.iter().any(|r| r.enabled), small_button(if snap.running { "暂停调度" } else { "启动调度" })).clicked() {
                            let _ = tx2.send(Cmd::ToggleRunning);
                        }
                        if ui.add(small_button("立即应用")).clicked() {
                            let _ = tx2.send(Cmd::ApplyRulesNow);
                        }
                    });
                    let hint = match &snap.rules_error {
                        Some(e) => format!("{} 条规则 · {}", snap.rules.len(), e),
                        None => format!("{} 条规则 · 完整路径优先于文件名 · 运行中匹配 {} 个进程", snap.rules.len(), snap.matched),
                    };
                    ui.label(RichText::new(hint).size(11.5).color(if snap.rules_error.is_some() { WARN } else { MUTED }));
                });
                ui.add_space(4.0);
                let scroll = &mut self.scroll_rules;
                capsule_scroll(ui, "rules-scroll", scroll, |ui| {
                    Frame::none().fill(PANEL).rounding(Rounding::same(10.0)).inner_margin(Margin::symmetric(12.0, 7.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::Grid::new("rule-rows").num_columns(9).spacing([10.0, 4.0]).show(ui, |ui| {
                            for (t, w) in [
                                ("目标", 170.0),
                                ("时机", 46.0),
                                ("优先级", 62.0),
                                ("CPU 策略", 92.0),
                                ("选择", 100.0),
                                ("效率", 76.0),
                                ("防睡眠", 46.0),
                                ("状态", 42.0),
                                ("操作", 50.0),
                            ] {
                                ui.add_sized([w, 18.0], egui::Label::new(RichText::new(t).size(11.0).strong().color(MUTED)));
                            }
                            ui.end_row();
                            for (i, r) in snap.rules.iter().enumerate() {
                                let is_sel = selected == Some(i);
                                let fg = if is_sel { Color32::from_rgb(0x10, 0x10, 0x12) } else { TEXT };
                                let resp = ui.add_sized([170.0, 20.0], egui::SelectableLabel::new(is_sel, RichText::new(&r.target).size(12.0).color(fg)));
                                if resp.clicked() {
                                    row_clicked = Some(i);
                                }
                                let scope_label = SCOPES.iter().find(|(k, _)| *k == r.scope).map(|(_, l)| *l).unwrap_or("—");
                                ui.add_sized([46.0, 20.0], egui::Label::new(RichText::new(scope_label).size(12.0).color(MUTED)));
                                let pri_label = if r.priority == "keep" { "不改".to_string() } else { PRIORITIES.iter().find(|(k, _)| *k == r.priority).map(|(_, l)| l.to_string()).unwrap_or_else(|| "—".into()) };
                                ui.add_sized([62.0, 20.0], egui::Label::new(RichText::new(pri_label).size(12.0).color(TEXT)));
                                let cpu_label = CPU_KINDS.iter().find(|(k, _)| *k == r.cpu).map(|(_, l)| *l).unwrap_or("—");
                                ui.add_sized([92.0, 20.0], egui::Label::new(RichText::new(cpu_label).size(12.0).color(TEXT)));
                                ui.add_sized([100.0, 20.0], egui::Label::new(RichText::new(if r.selection.is_empty() { "—".into() } else { r.selection.clone() }).size(12.0).color(MUTED)).truncate());
                                let eff_label = EFFICIENCY_MODES.iter().find(|(k, _)| *k == r.efficiency).map(|(_, l)| *l).unwrap_or("—");
                                ui.add_sized([76.0, 20.0], egui::Label::new(RichText::new(eff_label).size(12.0).color(MUTED)));
                                ui.add_sized([46.0, 20.0], egui::Label::new(RichText::new(if r.prevent_sleep { "是" } else { "—" }).size(12.0).color(MUTED)));
                                ui.add_sized([42.0, 20.0], egui::Label::new(RichText::new(if r.enabled { "启用" } else { "停用" }).size(12.0).color(if r.enabled { DOT_ON } else { MUTED })));
                                if ui.add(small_button("删除")).clicked() {
                                    delete_req = Some(i);
                                }
                                ui.end_row();
                            }
                        });
                        if snap.rules.is_empty() {
                            ui.label(RichText::new("尚未添加规则。右侧填写目标程序并保存规则。").size(12.0).color(MUTED));
                        }
                    });
                });
            });
            ui.allocate_ui_with_layout(vec2(side_w, avail_h), Layout::top_down(Align::LEFT), |ui| {
                let mut off_side = self.scroll_rule_side;
                capsule_scroll(ui, "rule-editor-scroll", &mut off_side, |ui| {
                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if editing.is_some() { "编辑规则" } else { "新建规则" }).size(14.0).strong().color(TEXT));
                            if editing.is_some() {
                                ui.label(RichText::new("修改后点击保存").size(11.5).color(ACCENT));
                            }
                        });
                        egui::Grid::new("rule-form").num_columns(2).spacing([10.0, 7.0]).show(ui, |ui| {
                            ui.label(RichText::new("目标 EXE").size(12.0).color(MUTED));
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.rule_target).hint_text("game.exe 或完整路径").desired_width(180.0));
                                if ui.add(small_button("浏览")).clicked() {
                                    browse_target = winapi::pick_file("选择目标程序", &[("Windows 程序", "*.exe"), ("所有文件", "*.*")], Some("exe"));
                                }
                            });
                            ui.end_row();
                            ui.label(RichText::new("应用时机").size(12.0).color(MUTED));
                            egui::ComboBox::from_id_source("rule-scope").width(200.0).selected_text(SCOPES[self.rule_scope].1).show_ui(ui, |ui| {
                                for (i, (_, label)) in SCOPES.iter().enumerate() {
                                    ui.selectable_value(&mut self.rule_scope, i, *label);
                                }
                            });
                            ui.end_row();
                            ui.label(RichText::new("优先级").size(12.0).color(MUTED));
                            egui::ComboBox::from_id_source("rule-priority").width(200.0).selected_text(prio_label(self.rule_priority)).show_ui(ui, |ui| {
                                for (i, (label, _)) in PRIORITIES.iter().enumerate() {
                                    ui.selectable_value(&mut self.rule_priority, i + 1, *label);
                                }
                                ui.selectable_value(&mut self.rule_priority, 0, "不改");
                            });
                            ui.end_row();
                            ui.label(RichText::new("内存优先级").size(12.0).color(MUTED));
                            egui::ComboBox::from_id_source("rule-mem").width(200.0).selected_text(MEMORY_PRIORITIES[self.rule_mem].1).show_ui(ui, |ui| {
                                for (i, (_, label)) in MEMORY_PRIORITIES.iter().enumerate() {
                                    ui.selectable_value(&mut self.rule_mem, i, *label);
                                }
                            });
                            ui.end_row();
                            ui.label(RichText::new("I/O 优先级").size(12.0).color(MUTED));
                            egui::ComboBox::from_id_source("rule-io").width(200.0).selected_text(IO_PRIORITIES[self.rule_io].1).show_ui(ui, |ui| {
                                for (i, (_, label)) in IO_PRIORITIES.iter().enumerate() {
                                    ui.selectable_value(&mut self.rule_io, i, *label);
                                }
                            });
                            ui.end_row();
                            ui.label(RichText::new("效率模式").size(12.0).color(MUTED));
                            egui::ComboBox::from_id_source("rule-eff").width(200.0).selected_text(EFFICIENCY_MODES[self.rule_eff].1).show_ui(ui, |ui| {
                                for (i, (_, label)) in EFFICIENCY_MODES.iter().enumerate() {
                                    ui.selectable_value(&mut self.rule_eff, i, *label);
                                }
                            });
                            ui.end_row();
                            ui.label(RichText::new("CPU 策略").size(12.0).color(MUTED));
                            egui::ComboBox::from_id_source("rule-cpu").width(200.0).selected_text(CPU_KINDS[self.rule_cpu].1).show_ui(ui, |ui| {
                                for (i, (_, label)) in CPU_KINDS.iter().enumerate() {
                                    ui.selectable_value(&mut self.rule_cpu, i, *label);
                                }
                            });
                            ui.end_row();
                            ui.label(RichText::new("CPU 分配").size(12.0).color(MUTED));
                            egui::ComboBox::from_id_source("rule-assign").width(200.0).selected_text(ASSIGNMENTS[self.rule_assign].1).show_ui(ui, |ui| {
                                for (i, (_, label)) in ASSIGNMENTS.iter().enumerate() {
                                    ui.selectable_value(&mut self.rule_assign, i, *label);
                                }
                            });
                            ui.end_row();
                            ui.label(RichText::new("CPU / 缓存域").size(12.0).color(MUTED));
                            ui.add(egui::TextEdit::singleline(&mut self.rule_selection).hint_text("G0:0,G0:1 / G0:L0 / 掩码名").desired_width(200.0));
                            ui.end_row();
                        });
                        ui.add_space(2.0);
                        ui.checkbox(&mut self.rule_enabled, "启用此规则");
                        ui.checkbox(&mut self.rule_pattern, "路径模式（支持 * / ?）");
                        ui.checkbox(&mut self.rule_prevent_sleep, "运行时阻止系统睡眠");
                        ui.label(RichText::new("CPU 示例：G0:0,G0:1、G0:L0 或掩码名。高优先级会先确认；实时优先级被禁止。").size(11.0).color(MUTED));
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.add(primary_button("保存规则")).clicked() {
                                if let Some(rule) = self.build_rule_from_form() {
                                    if rule.priority == "high" {
                                        self.confirm = Some(Confirm::RuleSave { rule, index: editing });
                                    } else {
                                        save_req = Some((rule, editing));
                                    }
                                }
                            }
                            if ui.add(small_button("新建")).clicked() {
                                reset_req = true;
                            }
                            if editing.is_some() && ui.add(small_button("取消编辑")).clicked() {
                                reset_req = true;
                            }
                        });
                        if !self.rule_error.is_empty() {
                            ui.label(RichText::new(&self.rule_error).size(12.0).color(WARN));
                        }
                    });
                });
                self.scroll_rule_side = off_side;
            });
        });
        let _ = &tx_row;
        let _ = &tx_side;
        if let Some(path) = browse_target {
            self.rule_target = path.replace('/', "\\");
        }
        if let Some(i) = row_clicked {
            self.rule_selected = Some(i);
        }
        if let Some(i) = delete_req {
            if let Some(r) = snap.rules.get(i) {
                self.confirm = Some(Confirm::DeleteRule { index: i, target: r.target.clone() });
            }
        }
        if let Some((rule, index)) = save_req {
            match index {
                Some(i) => {
                    let _ = tx.send(Cmd::UpdateRule { index: i, rule });
                    self.rule_editing = None;
                }
                None => {
                    let _ = tx.send(Cmd::AddRule(rule));
                }
            }
            self.rule_target.clear();
            self.rule_selection.clear();
            self.rule_pattern = false;
            self.rule_prevent_sleep = false;
        }
        if reset_req {
            self.reset_rule_form();
        }
    }

    // ---------------- power ----------------

    fn page_power(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[3].0, PAGE_COPY[3].1, PAGE_COPY[3].2);
        let mut import_path: Option<String> = None;
        ui.horizontal(|ui| {
            if ui.add(small_button("刷新")).clicked() {
                let _ = tx.send(Cmd::RefreshPower);
            }
            let active = snap.plans.iter().find(|p| p.active).map(|p| p.name.clone()).unwrap_or_else(|| "未知".into());
            ui.label(RichText::new(format!("当前计划：{active}")).size(12.5).color(TEXT));
            let default_name = snap.settings.str_of("defaultPowerPlanName", "Balanced");
            let default_id = snap.settings.str_of("defaultPowerPlanId", "");
            ui.label(RichText::new(format!("默认计划：{}{}", default_name, if default_id.is_empty() { "（未指定）" } else { "" })).size(12.0).color(MUTED));
            if let Some(err) = &snap.power_error {
                ui.label(RichText::new(err).size(12.0).color(WARN));
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let can_restore = snap.prev_plan.is_some() || !snap.settings.str_of("defaultPowerPlanId", "").is_empty() || snap.power_auto || snap.power_owned.is_some();
            if ui.add_enabled(can_restore, small_button("恢复上次计划")).clicked() {
                let _ = tx.send(Cmd::RestorePowerPlan);
            }
            if ui.add(small_button("导入 .pow")).clicked() {
                import_path = winapi::pick_file("选择 Windows 电源计划", &[("电源计划", "*.pow"), ("所有文件", "*.*")], Some("pow"));
            }
            let picked = self.power_selected.clone().filter(|g| snap.plans.iter().any(|p| &p.guid == g));
            if ui.add_enabled(picked.is_some(), small_button("设为默认计划")).clicked() {
                if let Some(g) = &picked {
                    let _ = tx.send(Cmd::SetDefaultPowerPlan(g.clone()));
                }
            }
            let picked_active = picked.as_ref().map(|g| snap.plans.iter().any(|p| &p.guid == g && p.active)).unwrap_or(false);
            if ui.add_enabled(picked.is_some() && !picked_active, small_button("删除所选计划")).clicked() {
                if let Some(g) = &picked {
                    let name = snap.plans.iter().find(|p| &p.guid == g).map(|p| p.name.clone()).unwrap_or_else(|| g.clone());
                    self.confirm = Some(Confirm::DeletePowerPlan { guid: g.clone(), name });
                }
            }
            if let Some(prev) = &snap.prev_plan {
                let name = snap.plans.iter().find(|p| &p.guid == prev).map(|p| p.name.clone()).unwrap_or_else(|| prev.clone());
                ui.label(RichText::new(format!("上次计划：{name}")).size(11.5).color(MUTED));
            }
        });
        ui.label(RichText::new("默认计划用于“退出并恢复”；不能删除当前正在使用的计划。导入的 .pow 与其他计划一样可切换、设默认或删除。").size(11.5).color(MUTED));
        ui.add_space(6.0);
        if let Some(path) = import_path {
            let _ = tx.send(Cmd::ImportPowerPlan(path));
        }
        let tx2 = tx.clone();
        let picked = self.power_selected.clone();
        let mut select_req: Option<String> = None;
        let mut plink_target = self.plink_target.clone();
        let mut plink_plan = self.plink_plan;
        let scroll = &mut self.scroll_power;
        capsule_scroll(ui, "power-scroll", scroll, |ui| {
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("内置电源计划").size(14.0).strong().color(TEXT));
                    ui.label(RichText::new(format!("按本机 CPU 厂商推荐（检测到 {}）", if snap.cpu_vendor == "amd" { "AMD" } else { "Intel" })).size(11.5).color(MUTED));
                });
                for m in &snap.embedded_plans {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&m.name).size(13.0).strong().color(TEXT));
                        ui.label(RichText::new(if m.installed { "已在本机" } else { "未导入" }).size(11.5).color(if m.installed { DOT_ON } else { MUTED }));
                        if m.recommended {
                            ui.label(RichText::new("推荐").size(11.5).color(ACCENT));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = if m.installed { "启用" } else { "导入并启用" };
                            if ui.add_enabled(!snap.power_auto, small_button(label)).clicked() {
                                let _ = tx2.send(Cmd::EmbeddedPlan(m.key.clone()));
                            }
                        });
                    });
                    ui.label(RichText::new(&m.description).size(11.5).color(MUTED));
                }
                ui.label(RichText::new("导入后与其他计划一样可临时启用、删除或导入自己的 .pow；启用联动时需先停用联动。").size(11.5).color(MUTED));
            });
            ui.add_space(6.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("应用电源联动 · 按列表顺序匹配").size(14.0).strong().color(TEXT));
                    let status = if snap.power_auto {
                        match &snap.power_active_target {
                            Some(t) => format!("已启用 · 命中 {t}"),
                            None => "已启用 · 当前无匹配（保持原计划）".to_string(),
                        }
                    } else {
                        "未启用".to_string()
                    };
                    ui.label(RichText::new(status).size(11.5).color(if snap.power_auto { DOT_ON } else { MUTED }));
                    if let Some(issue) = &snap.power_issue {
                        ui.label(RichText::new(issue).size(11.5).color(WARN));
                    }
                });
                ui.label(RichText::new("联动只在本次会话生效。目标可填进程名（如 game.exe）或完整路径；没有匹配时恢复原计划；外部改动优先。").size(11.5).color(MUTED));
                let editable = !snap.power_auto && snap.power_owned.is_none();
                egui::Grid::new("power-links").num_columns(4).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
                    ui.label(RichText::new("目标 EXE").size(11.5).color(MUTED));
                    ui.label(RichText::new("电源计划").size(11.5).color(MUTED));
                    ui.label("");
                    ui.label("");
                    ui.end_row();
                    for (i, link) in snap.power_links.iter().enumerate() {
                        ui.label(RichText::new(&link.target).size(12.0).color(TEXT));
                        let plan_name = snap.plans.iter().find(|p| p.guid == link.plan).map(|p| p.name.clone()).unwrap_or_else(|| link.plan.clone());
                        ui.label(RichText::new(plan_name).size(12.0).color(TEXT));
                        ui.horizontal(|ui| {
                            if ui.add_enabled(editable && i > 0, small_button("上移")).clicked() {
                                let _ = tx2.send(Cmd::MovePowerLink { index: i, up: true });
                            }
                            if ui.add_enabled(editable && i + 1 < snap.power_links.len(), small_button("下移")).clicked() {
                                let _ = tx2.send(Cmd::MovePowerLink { index: i, up: false });
                            }
                        });
                        if ui.add_enabled(editable, small_button("移除")).clicked() {
                            let _ = tx2.send(Cmd::RemovePowerLink(i));
                        }
                        ui.end_row();
                    }
                });
                if snap.power_links.is_empty() {
                    ui.label(RichText::new("尚未配置联动条目。").size(11.5).color(MUTED));
                }
                if plink_plan >= snap.plans.len() {
                    plink_plan = 0;
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new("目标 EXE").size(11.5).color(MUTED));
                    ui.add_enabled(editable, egui::TextEdit::singleline(&mut plink_target).desired_width(200.0).hint_text("game.exe 或完整路径"));
                    let plan_label = snap.plans.get(plink_plan).map(|p| p.name.clone()).unwrap_or_else(|| "无可用计划".into());
                    ui.add_enabled_ui(editable && !snap.plans.is_empty(), |ui| {
                        egui::ComboBox::from_id_source("plink-plan").selected_text(plan_label).width(190.0).show_ui(ui, |ui| {
                            for (i, p) in snap.plans.iter().enumerate() {
                                ui.selectable_value(&mut plink_plan, i, &p.name);
                            }
                        });
                    });
                    if ui.add_enabled(editable && !snap.plans.is_empty(), small_button("添加")).clicked() {
                        if let Some(p) = snap.plans.get(plink_plan) {
                            let _ = tx2.send(Cmd::AddPowerLink { target: plink_target.trim().to_string(), plan: p.guid.clone() });
                            plink_target.clear();
                        }
                    }
                    if snap.power_auto || snap.power_owned.is_some() {
                        if ui.add(small_button("停用并恢复")).clicked() {
                            let _ = tx2.send(Cmd::StopPowerLinks);
                        }
                    } else if ui.add_enabled(!snap.power_links.is_empty(), small_button("启用联动")).clicked() {
                        let _ = tx2.send(Cmd::StartPowerLinks);
                    }
                });
                if !editable {
                    ui.label(RichText::new("编辑前请先停用联动并恢复电源计划。").size(11.5).color(MUTED));
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new(format!("本机电源计划（{}）", snap.plans.len())).size(13.0).strong().color(TEXT));
            for p in &snap.plans {
                let is_picked = picked.as_deref() == Some(p.guid.as_str());
                card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let dot_color = if p.active { DOT_ON } else { DOT_OFF };
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.5, dot_color);
                        let resp = ui.add(egui::SelectableLabel::new(is_picked, RichText::new(&p.name).size(14.0).strong().color(if is_picked { Color32::from_rgb(0x10, 0x10, 0x12) } else { TEXT })));
                        if resp.clicked() {
                            select_req = Some(p.guid.clone());
                        }
                        if p.active {
                            ui.label(RichText::new("当前使用").size(11.5).color(DOT_ON));
                        }
                        if snap.settings.str_of("defaultPowerPlanId", "") == p.guid {
                            ui.label(RichText::new("默认").size(11.5).color(ACCENT));
                        }
                        if snap.power_owned.as_deref() == Some(p.guid.as_str()) {
                            ui.label(RichText::new("联动中").size(11.5).color(ACCENT));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if p.active {
                                ui.label(RichText::new("已激活").size(12.0).color(MUTED));
                            } else if ui.add_enabled(!snap.power_auto, small_button("切换")).clicked() {
                                let _ = tx2.send(Cmd::SetPowerPlan(p.guid.clone()));
                            }
                        });
                    });
                    ui.label(RichText::new(format!("GUID {}", p.guid)).size(11.0).color(MUTED));
                });
                ui.add_space(6.0);
            }
            if snap.plans.is_empty() {
                ui.label(RichText::new("尚未读取到电源计划，点击“刷新”重试。").size(12.5).color(MUTED));
            }
        });
        self.plink_target = plink_target;
        self.plink_plan = plink_plan;
        if let Some(g) = select_req {
            self.power_selected = Some(g);
        }
    }

    // ---------------- diagnostics ----------------

    fn page_diag(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[4].0, PAGE_COPY[4].1, PAGE_COPY[4].2);
        let threads: u32 = snap.processes.iter().map(|p| p.threads).sum();
        let editable = snap.processes.iter().filter(|p| p.editable).count();
        let scroll = &mut self.scroll_diag;
        capsule_scroll(ui, "diag-scroll", scroll, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (caption, value) in [
                    ("CPU 总负载", fmt_opt(snap.cpu_total, "%", 1)),
                    ("内存占用", fmt_opt(snap.mem_percent, "%", 1)),
                    ("内存用量", format!("{:.0} / {:.0} MB", snap.mem_used_mb, snap.mem_total_mb)),
                    ("进程数", snap.processes.len().to_string()),
                    ("可调整进程", editable.to_string()),
                    ("线程数", threads.to_string()),
                ] {
                    Frame::none().fill(CARD).rounding(Rounding::same(10.0)).stroke(Stroke::new(1.0, CARD_LINE)).inner_margin(Margin::symmetric(16.0, 10.0)).show(ui, |ui| {
                        ui.set_min_width(150.0);
                        ui.label(RichText::new(caption).size(11.0).color(MUTED));
                        ui.label(RichText::new(value).size(19.0).strong().color(TEXT));
                    });
                }
            });
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CPU 与内存 · 最近 120 个采样").size(14.0).strong().color(TEXT));
                    ui.label(RichText::new(format!("采样 {} 次 · 最后采样 {}", snap.tick_count, snap.last_sample)).size(11.5).color(MUTED));
                });
                ui.add_space(6.0);
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 160.0), Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, Rounding::same(8.0), Color32::from_rgb(0x17, 0x17, 0x19));
                for g in 0..=4 {
                    let y = rect.top() + rect.height() * g as f32 / 4.0;
                    painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, Color32::from_rgb(0x2a, 0x2a, 0x2e)));
                    painter.text(pos2(rect.left() + 6.0, y + 2.0), Align2::LEFT_TOP, format!("{}%", 100 - g * 25), FontId::proportional(9.5), Color32::from_rgb(0x6f, 0x6f, 0x77));
                }
                let cpu_color = Color32::from_rgb(0xa9, 0xdb, 0xff);
                let mem_color = Color32::from_rgb(0xe0, 0xb9, 0xf5);
                let plot = Rect::from_min_max(pos2(rect.left() + 34.0, rect.top() + 6.0), pos2(rect.right() - 8.0, rect.bottom() - 18.0));
                let draw_series = |values: &[f32], color: Color32| {
                    if values.len() < 2 {
                        return;
                    }
                    let n = values.len();
                    let mut pts: Vec<egui::Pos2> = Vec::with_capacity(n);
                    for (i, v) in values.iter().enumerate() {
                        let x = plot.left() + plot.width() * (i as f32 / (n - 1) as f32);
                        let y = plot.bottom() - plot.height() * (v.clamp(0.0, 100.0) / 100.0);
                        pts.push(pos2(x, y));
                    }
                    for w in pts.windows(2) {
                        painter.line_segment([w[0], w[1]], Stroke::new(1.7, color));
                    }
                };
                draw_series(&snap.cpu_history, cpu_color);
                draw_series(&snap.mem_history, mem_color);
                painter.text(pos2(plot.left(), rect.bottom() - 6.0), Align2::LEFT_CENTER, "CPU", FontId::proportional(10.0), cpu_color);
                painter.text(pos2(plot.left() + 34.0, rect.bottom() - 6.0), Align2::LEFT_CENTER, "内存", FontId::proportional(10.0), mem_color);
                if snap.cpu_history.len() < 2 {
                    painter.text(plot.center(), Align2::CENTER_CENTER, "正在采集样本…", FontId::proportional(12.0), MUTED);
                }
            });
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("会话性能基线").size(14.0).strong().color(TEXT));
                    if ui.add_enabled(snap.cpu_history.len() >= 5, small_button("记录基线")).clicked() {
                        let _ = tx.send(Cmd::RecordBaseline);
                    }
                    if ui.add_enabled(snap.baseline.is_some(), small_button("清除基线")).clicked() {
                        let _ = tx.send(Cmd::ClearBaseline);
                    }
                    if ui.add(small_button("导出 CSV")).clicked() {
                        let _ = tx.send(Cmd::ExportMetrics);
                    }
                });
                let info = match &snap.baseline {
                    Some(b) => format!("基线 {} – {}（{} 次采样） · 对比采样 {}/30 次", b.from, b.to, b.count, snap.comparison_count),
                    None => "至少积累 5 次采样后可记录基线；之后的新采样用于对比。".to_string(),
                };
                ui.label(RichText::new(info).size(11.5).color(MUTED));
                ui.add_space(4.0);
                if let Some(base) = &snap.baseline {
                    let comp = &snap.comparison;
                    egui::Grid::new("baseline-rows").num_columns(4).spacing([16.0, 4.0]).show(ui, |ui| {
                        for t in ["指标", "基线均值 / 峰值", "对比均值 / 峰值", "均值差"] {
                            ui.add_sized([110.0, 18.0], egui::Label::new(RichText::new(t).size(11.0).strong().color(MUTED)));
                        }
                        ui.end_row();
                        let rows: [(&str, &crate::worker::MetricStats, &crate::worker::MetricStats, &str, usize); 5] = [
                            ("CPU 总负载", &base.cpu, &comp.cpu, "%", 1),
                            ("内存占用", &base.memory, &comp.memory, "%", 1),
                            ("DPC 时间", &base.dpc, &comp.dpc, "%", 3),
                            ("ISR 时间", &base.isr, &comp.isr, "%", 3),
                            ("硬件中断", &base.rate, &comp.rate, " 次/秒", 0),
                        ];
                        for (label, a, b, unit, digits) in rows {
                            ui.add_sized([110.0, 20.0], egui::Label::new(RichText::new(label).size(12.0).color(TEXT)));
                            let pair = |x: &crate::worker::MetricStats| {
                                if x.count == 0 {
                                    "—".to_string()
                                } else {
                                    format!("{:.*}{} / {:.*}{}", digits, x.mean, unit, digits, x.peak, unit)
                                }
                            };
                            ui.add_sized([150.0, 20.0], egui::Label::new(RichText::new(pair(a)).size(12.0).color(MUTED)));
                            ui.add_sized([150.0, 20.0], egui::Label::new(RichText::new(pair(b)).size(12.0).color(TEXT)));
                            let delta = if a.count >= 5 && b.count >= 5 {
                                format!("{:.*}{}", digits, b.mean - a.mean, if unit == "%" { " 个百分点" } else { unit })
                            } else {
                                "—".to_string()
                            };
                            ui.add_sized([120.0, 20.0], egui::Label::new(RichText::new(delta).size(12.0).color(ACCENT)));
                            ui.end_row();
                        }
                    });
                }
            });
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("CPU 占用最高的进程").size(14.0).strong().color(TEXT));
                ui.add_space(4.0);
                egui::Grid::new("diag-top").num_columns(4).spacing([16.0, 4.0]).show(ui, |ui| {
                    for t in ["进程", "PID", "CPU", "工作集"] {
                        ui.add_sized([90.0, 18.0], egui::Label::new(RichText::new(t).size(11.0).strong().color(MUTED)));
                    }
                    ui.end_row();
                    for p in snap.processes.iter().take(8) {
                        ui.add_sized([240.0, 20.0], egui::Label::new(RichText::new(&p.name).size(12.5).color(TEXT)).truncate());
                        ui.add_sized([70.0, 20.0], egui::Label::new(RichText::new(p.pid.to_string()).size(12.0).color(MUTED)));
                        ui.add_sized([80.0, 20.0], egui::Label::new(RichText::new(format!("{:.1}%", p.cpu)).size(12.0).color(ACCENT)));
                        ui.add_sized([90.0, 20.0], egui::Label::new(RichText::new(format!("{:.0} MB", p.memory_mb)).size(12.0).color(MUTED)));
                        ui.end_row();
                    }
                });
            });
        });
    }

    // ---------------- activity ----------------

    fn page_activity(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[5].0, PAGE_COPY[5].1, PAGE_COPY[5].2);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} 条记录 · 最新在前", snap.activity.len())).size(12.0).color(MUTED));
            if ui.add(small_button("导出完整审计")).clicked() {
                let _ = tx.send(Cmd::ExportActivity);
            }
            if ui.add(small_button("清空记录")).clicked() {
                let _ = tx.send(Cmd::ClearActivity);
            }
        });
        ui.add_space(4.0);
        let scroll = &mut self.scroll_activity;
        capsule_scroll(ui, "activity-scroll", scroll, |ui| {
            Frame::none().fill(PANEL).rounding(Rounding::same(10.0)).inner_margin(Margin::symmetric(14.0, 8.0)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if snap.activity.is_empty() {
                    ui.label(RichText::new("暂无活动记录。").size(12.5).color(MUTED));
                }
                for e in snap.activity.iter().rev() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized([66.0, 18.0], egui::Label::new(RichText::new(&e.time).size(11.5).color(MUTED)));
                        let color = match e.level.as_str() {
                            "error" => WARN,
                            "warning" => Color32::from_rgb(0xf0, 0xc8, 0x8a),
                            _ => DOT_ON,
                        };
                        let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 3.0, color);
                        ui.add(egui::Label::new(RichText::new(&e.text).size(12.5).color(if e.level == "error" { WARN } else { TEXT })));
                    });
                }
            });
        });
    }

    // ---------------- tweaks + Game Boost ----------------

    fn page_tweaks(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[6].0, PAGE_COPY[6].1, PAGE_COPY[6].2);
        // sync Game Boost editable buffers when settings change elsewhere
        let sig = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}",
            snap.settings.list_of("gameBoostManualGames").join(","),
            snap.settings.list_of("gameBoostExcludedGames").join(","),
            snap.settings.list_of("gameBoostBackgroundProcesses").join(","),
            snap.settings.list_of("gameBoostApoGames").join(","),
            snap.settings.bool_of("gameBoostEnabled", false),
            snap.settings.bool_of("gameBoostAutoEnable", true),
            snap.settings.bool_of("gameBoostAboveNormalPriority", false),
            snap.settings.bool_of("gameBoostBackgroundSuppression", true),
            snap.settings.str_of("gameBoostMode", "Automatic")
        );
        if sig != self.gb_sig {
            self.gb_sig = sig;
            self.gb_manual = snap.settings.list_of("gameBoostManualGames").join(", ");
            self.gb_excluded = snap.settings.list_of("gameBoostExcludedGames").join(", ");
            self.gb_bg = snap.settings.list_of("gameBoostBackgroundProcesses").join(", ");
            self.gb_apo = snap.settings.list_of("gameBoostApoGames").join(", ");
        }
        let tx2 = tx.clone();
        ui.horizontal(|ui| {
            card().show(ui, |ui| {
                ui.set_min_width(300.0);
                ui.label(RichText::new("睡眠抑制").size(13.5).strong().color(TEXT));
                let awake_label = match snap.awake.as_str() {
                    "system" => "系统保持唤醒",
                    "display" => "系统及显示器保持唤醒",
                    _ => "关闭",
                };
                ui.label(RichText::new(format!("当前：{awake_label}")).size(12.0).color(ACCENT));
                ui.horizontal(|ui| {
                    for (label, mode) in [("关闭", "off"), ("系统保持唤醒", "system"), ("系统及显示器唤醒", "display")] {
                        let active = snap.awake == mode;
                        let b = egui::Button::new(RichText::new(label).size(12.0).color(if active { Color32::from_rgb(0x10, 0x10, 0x12) } else { TEXT }))
                            .fill(if active { Color32::from_rgb(0xb9, 0xdd, 0xf3) } else { Color32::from_rgb(0x2c, 0x2c, 0x30) })
                            .rounding(Rounding::same(13.0))
                            .min_size(vec2(0.0, 26.0));
                        if ui.add(b).clicked() && !active {
                            let _ = tx2.send(Cmd::SetAwake(mode.to_string()));
                        }
                    }
                });
            });
            card().show(ui, |ui| {
                ui.set_min_width(280.0);
                ui.label(RichText::new("Windows 图形设置").size(13.5).strong().color(TEXT));
                ui.label(RichText::new("打开系统图形设置页，为应用选择 GPU 偏好。").size(11.5).color(MUTED));
                ui.horizontal(|ui| {
                    if ui.add(small_button("图形设置")).clicked() {
                        winapi::shell_open("ms-settings:display-advancedgraphics");
                    }
                    if ui.add(small_button("默认图形设置")).clicked() {
                        winapi::shell_open("ms-settings:display-advancedgraphics-default");
                    }
                });
            });
        });
        ui.add_space(8.0);
        // Game Boost card
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let gb: &GbView = &snap.gb;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Game Boost").size(15.0).strong().color(TEXT));
                let state = if gb.enabled {
                    "运行中"
                } else if gb.auto_enable && !gb.auto_suppressed {
                    "待机（检测到游戏自动开启）"
                } else {
                    "关闭"
                };
                ui.label(RichText::new(format!("{state} · {} · 活动游戏 {} · 影响 {} 进程", gb.mode, gb.active_game.clone().unwrap_or_else(|| "无".into()), gb.adjustments)).size(12.0).color(ACCENT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if snap.pending_tweaks > 0 && ui.add(small_button(&format!("还原全部微调 ({})", snap.pending_tweaks))).clicked() {
                        self.confirm = Some(Confirm::RestoreAllTweaks);
                    }
                });
            });
            ui.label(RichText::new(format!("判定：{} · {}", gb.kind, gb.reason)).size(11.5).color(MUTED));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.label(RichText::new("启用 Game Boost").size(12.5).color(TEXT));
                if toggle_switch(ui, gb.enabled).clicked() {
                    let _ = tx2.send(Cmd::SetGameBoost { enabled: Some(!gb.enabled), auto_enable: None, mode: None, above_normal: None, suppress: None, manual: None, excluded: None, background: None, apo: None });
                }
                ui.add_space(8.0);
                ui.label(RichText::new("检测到游戏自动开启").size(12.5).color(TEXT));
                if toggle_switch(ui, gb.auto_enable).clicked() {
                    let _ = tx2.send(Cmd::SetGameBoost { enabled: None, auto_enable: Some(!gb.auto_enable), mode: None, above_normal: None, suppress: None, manual: None, excluded: None, background: None, apo: None });
                }
                ui.add_space(8.0);
                ui.label(RichText::new("高于正常优先级").size(12.5).color(TEXT));
                let above = snap.settings.bool_of("gameBoostAboveNormalPriority", false);
                if toggle_switch(ui, above).clicked() {
                    let _ = tx2.send(Cmd::SetGameBoost { enabled: None, auto_enable: None, mode: None, above_normal: Some(!above), suppress: None, manual: None, excluded: None, background: None, apo: None });
                }
                ui.add_space(8.0);
                ui.label(RichText::new("后台抑制").size(12.5).color(TEXT));
                let suppress = snap.settings.bool_of("gameBoostBackgroundSuppression", true);
                if toggle_switch(ui, suppress).clicked() {
                    let _ = tx2.send(Cmd::SetGameBoost { enabled: None, auto_enable: None, mode: None, above_normal: None, suppress: Some(!suppress), manual: None, excluded: None, background: None, apo: None });
                }
                ui.add_space(8.0);
                ui.label(RichText::new("模式").size(12.5).color(TEXT));
                let mut mode_idx = match snap.settings.str_of("gameBoostMode", "Automatic").as_str() {
                    "Isolation" => 1,
                    "IntelApo" => 2,
                    _ => 0,
                };
                let modes = ["Automatic", "Isolation", "IntelApo"];
                egui::ComboBox::from_id_source("gb-mode").width(120.0).selected_text(modes[mode_idx]).show_ui(ui, |ui| {
                    for (i, m) in modes.iter().enumerate() {
                        ui.selectable_value(&mut mode_idx, i, *m);
                    }
                });
                if modes[mode_idx] != snap.settings.str_of("gameBoostMode", "Automatic") {
                    let _ = tx2.send(Cmd::SetGameBoost { enabled: None, auto_enable: None, mode: Some(modes[mode_idx].to_string()), above_normal: None, suppress: None, manual: None, excluded: None, background: None, apo: None });
                }
            });
            ui.add_space(2.0);
            egui::Grid::new("gb-lists").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label(RichText::new("后台列表").size(12.0).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut self.gb_bg).hint_text("逗号分隔，如 chrome, msedge").desired_width(560.0));
                ui.end_row();
                ui.label(RichText::new("手动游戏").size(12.0).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut self.gb_manual).hint_text("逗号分隔，如 game.exe, MyGame").desired_width(560.0));
                ui.end_row();
                ui.label(RichText::new("排除游戏").size(12.0).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut self.gb_excluded).desired_width(560.0));
                ui.end_row();
                ui.label(RichText::new("APO 游戏").size(12.0).color(MUTED));
                ui.add(egui::TextEdit::singleline(&mut self.gb_apo).hint_text("IntelApo 模式下交给 Intel APO 的游戏").desired_width(560.0));
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if ui.add(primary_button("保存并应用")).clicked() {
                    let _ = tx2.send(Cmd::SetGameBoost {
                        enabled: None,
                        auto_enable: None,
                        mode: None,
                        above_normal: None,
                        suppress: None,
                        manual: Some(self.gb_manual.clone()),
                        excluded: Some(self.gb_excluded.clone()),
                        background: Some(self.gb_bg.clone()),
                        apo: Some(self.gb_apo.clone()),
                    });
                }
                ui.label(RichText::new("检测到前台游戏自动开启；手动关闭后不会立即被同一游戏重新打开。").size(11.5).color(MUTED));
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} 项系统微调", snap.tweaks.len())).size(14.0).strong().color(TEXT));
            if ui.add(small_button("刷新状态")).clicked() {
                let _ = tx.send(Cmd::RefreshTweaks);
            }
        });
        ui.add_space(4.0);
        let tx3 = tx.clone();
        let mut off = self.scroll_tweaks;
        let mut local_confirm: Option<Confirm> = None;
        let mut local_cmd: Option<Cmd> = None;
        let pending_ids = &snap.pending_tweak_ids;
        capsule_scroll(ui, "tweaks-scroll", &mut off, |ui| {
            if snap.tweaks.is_empty() {
                ui.add_space(20.0);
                let msg = if snap.tweaks_loading { "正在读取系统微调状态…" } else { "暂无系统微调数据，点击“刷新状态”重试。" };
                ui.label(RichText::new(msg).size(13.0).color(MUTED));
            }
            for t in &snap.tweaks {
                let pending_id = pending_ids.iter().find(|(n, _)| n == &t.name).map(|(_, id)| id.clone());
                match tweak_card(ui, t, pending_id.as_deref()) {
                    Some(TweakAction::Toggle(enabled)) => {
                        let risky = ["Hags", "CoreParking", "CStates", "GpuMsiMode", "EthernetPowerSaving", "InterruptModeration", "SysMain"].contains(&t.name.as_str());
                        if risky {
                            local_confirm = Some(Confirm::Tweak { name: t.name.clone(), label: t.label.clone(), enabled });
                        } else {
                            local_cmd = Some(Cmd::SetTweak { name: t.name.clone(), enabled });
                        }
                    }
                    Some(TweakAction::Open) => {
                        local_cmd = Some(Cmd::OpenTweakSettings(t.name.clone()));
                    }
                    Some(TweakAction::Restore(id)) => {
                        local_cmd = Some(Cmd::RestoreTweaks(Some(id)));
                    }
                    None => {}
                }
                ui.add_space(6.0);
            }
            ui.add_space(2.0);
            ui.label(RichText::new("所有写入先备份；内存完整性与后台录制只读并打开 Windows 设置页。HAGS/GPU 更改可能需要重启。").size(11.5).color(MUTED));
        });
        self.scroll_tweaks = off;
        let _ = &tx3;
        if let Some(cmd) = local_cmd {
            let _ = tx.send(cmd);
        }
        if let Some(c) = local_confirm {
            self.confirm = Some(c);
        }
    }

    // ---------------- interrupts ----------------

    fn page_interrupts(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[7].0, PAGE_COPY[7].1, PAGE_COPY[7].2);
        let rows = &snap.interrupts;
        let avg_dpc = if rows.is_empty() { 0.0 } else { rows.iter().map(|r| r.dpc).sum::<f32>() / rows.len() as f32 };
        let avg_isr = if rows.is_empty() { 0.0 } else { rows.iter().map(|r| r.isr).sum::<f32>() / rows.len() as f32 };
        let total_rate: f32 = rows.iter().map(|r| r.rate).sum();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("CPU {} 个 · 平均 DPC {:.2}% · 平均 ISR {:.2}% · 硬件中断 {:.0} 次/秒", rows.len(), avg_dpc, avg_isr, total_rate)).size(12.5).color(ACCENT));
            if let Some(rem) = snap.int_measuring {
                ui.label(RichText::new(format!("测量中… 剩余 {:.0} 秒", rem.max(0.0))).size(12.0).color(WARN));
            }
        });
        ui.add_space(4.0);
        let tx2 = tx.clone();
        let mut int_seconds = self.int_seconds;
        let mut int_mask = self.int_mask.clone();
        let mut rss_base = self.rss_base.clone();
        let mut rss_max = self.rss_max.clone();
        let mut int_device = self.int_device.clone();
        let mut int_adapter = self.int_adapter.clone();
        let mut layout_restart = self.layout_restart;
        let mut local_confirm: Option<Confirm> = None;
        let mut mask_err: Option<String> = None;
        let mut rss_err: Option<String> = None;
        let scroll = &mut self.scroll_interrupts;
        capsule_scroll(ui, "interrupts-scroll", scroll, |ui| {
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("按需中断测量").size(14.0).strong().color(TEXT));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("秒").size(11.5).color(MUTED));
                    let secs = [5usize, 10, 15];
                    egui::ComboBox::from_id_source("int-secs").selected_text(format!("{}", secs[int_seconds.min(2)])).width(64.0).show_ui(ui, |ui| {
                        for (i, s) in secs.iter().enumerate() {
                            ui.selectable_value(&mut int_seconds, i, s.to_string());
                        }
                    });
                    let measuring = snap.int_measuring.is_some();
                    if ui.add_enabled(!measuring, small_button("开始测量")).clicked() {
                        let _ = tx2.send(Cmd::MeasureInterrupts([5.0f32, 10.0, 15.0][int_seconds.min(2)]));
                    }
                    if ui.add_enabled(snap.int_measure.is_some(), small_button("设为基准")).clicked() {
                        let _ = tx2.send(Cmd::SetInterruptBaseline);
                    }
                    if let Some(b) = &snap.int_baseline {
                        ui.label(RichText::new(format!("基准：{} 秒测量", b.seconds.round() as u32)).size(11.5).color(MUTED));
                    }
                });
                if let Some(m) = &snap.int_measure {
                    let busiest = m.busiest_cpu.clone().unwrap_or_else(|| "—".into());
                    ui.label(RichText::new(format!("最忙 CPU {busiest} · 平均驱动时间 {:.2}% · 平均中断 {:.0} /秒", m.total_latency, m.total_rate)).size(12.5).color(TEXT));
                    if let Some((tok, pct, avg)) = &m.hot {
                        ui.label(RichText::new(format!("热点：{tok} 延迟 {pct:.2}%（平均 {avg:.2}%）")).size(12.0).color(WARN));
                    }
                    ui.label(RichText::new(format!("{} 秒 · {} 个 CPU · {}", m.seconds.round() as u32, m.cpus.len(), if m.has_baseline { "相对基准的变化见最后一列" } else { "首次测量已自动成为基准" })).size(11.5).color(MUTED));
                    egui::Grid::new("int-measure-grid").num_columns(7).spacing(vec2(18.0, 4.0)).show(ui, |ui| {
                        for t in ["CPU", "程序 %", "驱动 %", "ISR %", "DPC %", "中断/秒", "变化"] {
                            ui.label(RichText::new(t).size(11.0).strong().color(MUTED));
                        }
                        ui.end_row();
                        for c in &m.cpus {
                            ui.label(RichText::new(format!("CPU {}", c.cpu)).size(12.0).color(TEXT));
                            ui.label(RichText::new(format!("{:.1}", c.program)).size(12.0).color(MUTED));
                            ui.label(RichText::new(format!("{:.2}", c.driver_share)).size(12.0).color(if c.driver_share >= 1.0 { WARN } else { TEXT }));
                            ui.label(RichText::new(format!("{:.2}", c.isr)).size(12.0).color(TEXT));
                            ui.label(RichText::new(format!("{:.2}", c.dpc)).size(12.0).color(TEXT));
                            ui.label(RichText::new(format!("{:.0}", c.rate)).size(12.0).color(MUTED));
                            let (txt, col) = match c.delta {
                                Some(d) => (format!("{:+.2}", d), if d > 0.05 { WARN } else if d < -0.05 { GOOD } else { MUTED }),
                                None => ("—".to_string(), MUTED),
                            };
                            ui.label(RichText::new(txt).size(12.0).color(col));
                            ui.end_row();
                        }
                    });
                } else if snap.int_measuring.is_none() {
                    ui.label(RichText::new("点击“开始测量”采集指定秒数的每核心中断延迟；首次测量自动作为基准。").size(11.5).color(MUTED));
                }
            });
            ui.add_space(6.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("设备中断布局 · MSI · 设备开关 · 网络 RSS").size(14.0).strong().color(TEXT));
                ui.horizontal_wrapped(|ui| {
                    if ui.add(small_button("刷新设备")).clicked() {
                        let _ = tx2.send(Cmd::RefreshDevices);
                    }
                    if ui.add_enabled(snap.device_view.loaded, small_button("预览建议布局")).clicked() {
                        let _ = tx2.send(Cmd::PreviewDeviceLayout);
                    }
                    if ui.add_enabled(snap.device_view.loaded, small_button("应用布局并重启")).clicked() {
                        local_confirm = Some(Confirm::ApplyLayout { restart: true });
                    }
                    if ui.add_enabled(snap.int_backups > 0, small_button("还原全部")).clicked() {
                        local_confirm = Some(Confirm::DevicesRestoreAll);
                    }
                    ui.label(RichText::new(format!("设备 {} 个 · 已备份 {} 项{}", snap.device_view.devices.len(), snap.int_backups, if snap.admin { "" } else { " · 需要管理员权限写入" })).size(11.5).color(MUTED));
                });
                if !snap.device_view.error.is_empty() {
                    ui.label(RichText::new(&snap.device_view.error).size(11.5).color(WARN));
                }
                if let Some(plan) = &snap.device_plan {
                    ui.add_space(4.0);
                    Frame::none().fill(FIELD).rounding(Rounding::same(8.0)).inner_margin(Margin::symmetric(10.0, 8.0)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("建议布局").size(12.5).strong().color(TEXT));
                        ui.label(RichText::new("每个角色（显卡、USB、网络、音频）分配独立核心，绝不用 CPU 0，并避开 Game Boost 分配给游戏的核心。").size(11.5).color(MUTED));
                        if !plan.available {
                            ui.label(RichText::new(&plan.reason).size(12.0).color(WARN));
                        } else {
                            egui::Grid::new("layout-plan-grid").num_columns(4).spacing(vec2(16.0, 4.0)).show(ui, |ui| {
                                for t in ["设备", "当前", "之后", "状态"] {
                                    ui.label(RichText::new(t).size(11.0).strong().color(MUTED));
                                }
                                ui.end_row();
                                for r in &plan.rows {
                                    ui.label(RichText::new(&r.name).size(12.0).color(TEXT));
                                    ui.label(RichText::new(&r.current_label).size(12.0).color(MUTED));
                                    ui.label(RichText::new(&r.after_label).size(12.0).color(TEXT));
                                    ui.label(RichText::new(&r.status_label).size(12.0).color(if r.needs_change && r.skip.is_none() { ACCENT } else { MUTED }));
                                    ui.end_row();
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut layout_restart, RichText::new("立即重启已更改的设备并重新测量").size(12.0).color(TEXT));
                                if ui.add(small_button("应用布局")).clicked() {
                                    local_confirm = Some(Confirm::ApplyLayout { restart: layout_restart });
                                }
                            });
                            ui.label(RichText::new("显卡可能黑屏几秒，USB 设备和网络可能会中断几秒钟。如果不勾选，更改将在下次 Windows 重启后生效。").size(11.5).color(MUTED));
                        }
                    });
                }
                ui.add_space(4.0);
                if snap.device_view.devices.is_empty() {
                    ui.label(RichText::new(if snap.device_view.loaded { "未发现可管理的设备。" } else { "正在读取设备列表…" }).size(12.0).color(MUTED));
                } else {
                    egui::Grid::new("int-device-grid").num_columns(5).spacing(vec2(14.0, 4.0)).show(ui, |ui| {
                        for t in ["设备", "类型", "状态", "中断核心", "MSI"] {
                            ui.label(RichText::new(t).size(11.0).strong().color(MUTED));
                        }
                        ui.end_row();
                        for d in &snap.device_view.devices {
                            let picked = int_device.as_deref() == Some(d.instance_id.as_str());
                            if ui
                                .add(egui::SelectableLabel::new(picked, RichText::new(&d.name).size(12.0).color(if picked { Color32::from_rgb(0x10, 0x10, 0x12) } else { TEXT })))
                                .clicked()
                            {
                                int_device = Some(d.instance_id.clone());
                            }
                            ui.label(RichText::new(Self::role_label(&d.class, d.role.as_deref())).size(12.0).color(MUTED));
                            ui.label(RichText::new(if d.disabled { "已禁用".to_string() } else if d.working { "正常".to_string() } else { d.status.clone() }).size(12.0).color(if d.working { TEXT } else { WARN }));
                            let core_txt = if d.has_affinity {
                                format!("CPU {}", 63 - d.affinity_mask.leading_zeros())
                            } else if d.spread_policy {
                                "分散".to_string()
                            } else {
                                "默认".to_string()
                            };
                            ui.label(RichText::new(core_txt).size(12.0).color(TEXT));
                            ui.label(RichText::new(if d.msi_enabled { "开" } else if d.msi_capable { "关" } else { "—" }).size(12.0).color(MUTED));
                            ui.end_row();
                        }
                    });
                }
                let picked_dev = snap.device_view.devices.iter().find(|d| int_device.as_deref() == Some(d.instance_id.as_str())).cloned();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("中断核心 G0:n 或掩码").size(11.5).color(MUTED));
                    ui.add(egui::TextEdit::singleline(&mut int_mask).desired_width(110.0).hint_text("G0:3 / 0x8 / 0"));
                    if ui.add_enabled(picked_dev.is_some(), small_button("设中断核心")).clicked() {
                        if let Some(d) = &picked_dev {
                            match Self::parse_int_mask(int_mask.trim()) {
                                Some(mask) => local_confirm = Some(Confirm::DeviceAffinity { instance_id: d.instance_id.clone(), name: d.name.clone(), mask }),
                                None => mask_err = Some("掩码格式示例：G0:3 或 0x8 或 0（0 表示恢复默认）".to_string()),
                            }
                        }
                    }
                    if ui.add_enabled(picked_dev.is_some(), small_button("切换 MSI")).clicked() {
                        if let Some(d) = &picked_dev {
                            local_confirm = Some(Confirm::DeviceMsi { instance_id: d.instance_id.clone(), name: d.name.clone(), enabled: !d.msi_enabled });
                        }
                    }
                    if ui.add_enabled(picked_dev.is_some(), small_button("启用 / 禁用")).clicked() {
                        if let Some(d) = &picked_dev {
                            local_confirm = Some(Confirm::DeviceEnabled { instance_id: d.instance_id.clone(), name: d.name.clone(), enabled: d.disabled });
                        }
                    }
                    if ui.add_enabled(picked_dev.is_some(), small_button("还原所选")).clicked() {
                        if let Some(d) = &picked_dev {
                            local_confirm = Some(Confirm::DeviceRestore { instance_id: d.instance_id.clone(), name: d.name.clone() });
                        }
                    }
                    if let Some(e) = &mask_err {
                        ui.label(RichText::new(e).size(11.5).color(WARN));
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new("网络 RSS").size(13.0).strong().color(TEXT));
                if snap.device_view.adapters.is_empty() {
                    ui.label(RichText::new("未发现支持 RSS 的网络适配器。").size(11.5).color(MUTED));
                } else {
                    egui::Grid::new("int-rss-grid").num_columns(4).spacing(vec2(14.0, 4.0)).show(ui, |ui| {
                        for t in ["适配器", "状态", "起始核心", "最大处理器"] {
                            ui.label(RichText::new(t).size(11.0).strong().color(MUTED));
                        }
                        ui.end_row();
                        for a in &snap.device_view.adapters {
                            let picked = int_adapter.as_deref() == Some(a.id.as_str());
                            if ui
                                .add(egui::SelectableLabel::new(picked, RichText::new(&a.name).size(12.0).color(if picked { Color32::from_rgb(0x10, 0x10, 0x12) } else { TEXT })))
                                .clicked()
                            {
                                int_adapter = Some(a.id.clone());
                            }
                            ui.label(RichText::new(if a.connected { "已连接" } else { "未连接" }).size(12.0).color(if a.connected { TEXT } else { MUTED }));
                            ui.label(RichText::new(a.base_processor.map(|v| v.to_string()).unwrap_or_else(|| "—".into())).size(12.0).color(TEXT));
                            ui.label(RichText::new(a.max_processors.map(|v| v.to_string()).unwrap_or_else(|| "—".into())).size(12.0).color(TEXT));
                            ui.end_row();
                        }
                    });
                }
                let picked_ad = snap.device_view.adapters.iter().find(|a| int_adapter.as_deref() == Some(a.id.as_str())).cloned();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("RSS 起始").size(11.5).color(MUTED));
                    ui.add(egui::TextEdit::singleline(&mut rss_base).desired_width(52.0));
                    ui.label(RichText::new("最大").size(11.5).color(MUTED));
                    ui.add(egui::TextEdit::singleline(&mut rss_max).desired_width(52.0));
                    if ui.add_enabled(picked_ad.is_some(), small_button("应用 RSS 到所选")).clicked() {
                        if let Some(a) = &picked_ad {
                            match rss_base.trim().parse::<i64>() {
                                Ok(base) => {
                                    let max_txt = rss_max.trim();
                                    let max = if max_txt.is_empty() { None } else { max_txt.parse::<i64>().ok() };
                                    if !max_txt.is_empty() && max.is_none() {
                                        rss_err = Some("RSS 起始核心与最大处理器必须是整数。".to_string());
                                    } else {
                                        local_confirm = Some(Confirm::ApplyRss { adapter_id: a.id.clone(), name: a.name.clone(), base, max });
                                    }
                                }
                                Err(_) => rss_err = Some("RSS 起始核心与最大处理器必须是整数。".to_string()),
                            }
                        }
                    }
                    if let Some(e) = &rss_err {
                        ui.label(RichText::new(e).size(11.5).color(WARN));
                    }
                });
                ui.label(RichText::new("存储控制器始终只读。外部写入的中断/MSI 值不会被删除；设备变更会自动保存备份。").size(11.5).color(MUTED));
            });
            ui.add_space(6.0);
            ui.label(RichText::new("实时每核心计数（随采样刷新）").size(13.0).strong().color(TEXT));
            Frame::none().fill(PANEL).rounding(Rounding::same(10.0)).inner_margin(Margin::symmetric(14.0, 8.0)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if rows.is_empty() {
                    ui.label(RichText::new("尚未采集到中断数据，等待下一次采样…").size(12.5).color(MUTED));
                }
                egui::Grid::new("intr-rows").num_columns(5).spacing([22.0, 4.0]).show(ui, |ui| {
                    for t in ["CPU", "负载", "DPC 时间", "ISR 时间", "中断 / 秒"] {
                        ui.add_sized([90.0, 18.0], egui::Label::new(RichText::new(t).size(11.0).strong().color(MUTED)));
                    }
                    ui.end_row();
                    for r in rows {
                        ui.add_sized([90.0, 20.0], egui::Label::new(RichText::new(format!("CPU {}", r.cpu)).size(12.0).color(TEXT)));
                        ui.add_sized([90.0, 20.0], egui::Label::new(RichText::new(format!("{:.1}%", r.load)).size(12.0).color(MUTED)));
                        ui.add_sized([90.0, 20.0], egui::Label::new(RichText::new(format!("{:.2}%", r.dpc)).size(12.0).color(if r.dpc >= 1.0 { WARN } else { TEXT })));
                        ui.add_sized([90.0, 20.0], egui::Label::new(RichText::new(format!("{:.2}%", r.isr)).size(12.0).color(TEXT)));
                        ui.add_sized([90.0, 20.0], egui::Label::new(RichText::new(format!("{:.0}", r.rate)).size(12.0).color(MUTED)));
                        ui.end_row();
                    }
                });
            });
        });
        self.int_seconds = int_seconds;
        self.int_mask = int_mask;
        self.rss_base = rss_base;
        self.rss_max = rss_max;
        self.int_device = int_device;
        self.int_adapter = int_adapter;
        self.layout_restart = layout_restart;
        if let Some(c) = local_confirm {
            self.confirm = Some(c);
        }
    }

    fn parse_int_mask(text: &str) -> Option<u64> {
        let t = text.trim();
        if t.is_empty() || t == "0" || t == "默认" {
            return Some(0);
        }
        let upper = t.to_uppercase();
        if let Some(rest) = upper.strip_prefix("G0:") {
            let n: u32 = rest.trim().parse().ok()?;
            if n >= 64 {
                return None;
            }
            return Some(1u64 << n);
        }
        if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            return u64::from_str_radix(hex, 16).ok();
        }
        t.parse::<u64>().ok()
    }

    fn role_label(class: &str, role: Option<&str>) -> String {
        match role {
            Some("Gpu") => "显卡".to_string(),
            Some("Usb") => "USB".to_string(),
            Some("Network") => "网络".to_string(),
            Some("Audio") => "音频".to_string(),
            _ => class.to_string(),
        }
    }

    // ---------------- settings ----------------

    fn page_settings(&mut self, ui: &mut Ui, snap: &Snapshot, tx: &Sender<Cmd>) {
        self.page_header(ui, PAGE_COPY[8].0, PAGE_COPY[8].1, PAGE_COPY[8].2);
        if !self.poll_loaded {
            self.poll_loaded = true;
            let poll = snap.settings.data.get("pollingIntervalMs").and_then(|v| v.as_u64()).unwrap_or(1200);
            self.poll_text = poll.to_string();
        }
        let startup_sig = format!("{}|{}|{}", snap.startup.enabled, snap.startup.resume, snap.startup.other);
        if startup_sig != self.startup_sig {
            self.startup_sig = startup_sig;
            self.startup_enabled = snap.startup.enabled;
            self.startup_resume = snap.startup.resume;
        }
        let tx2 = tx.clone();
        let mut off = self.scroll_settings;
        let mut poll_text = self.poll_text.clone();
        let mut startup_enabled = self.startup_enabled;
        let mut startup_resume = self.startup_resume;
        let mut import_req: Option<String> = None;
        let mut local_confirm: Option<Confirm> = None;
        let mut poll_apply: Option<u32> = None;
        let mut startup_apply = false;
        capsule_scroll(ui, "settings-scroll", &mut off, |ui| {
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("关于").size(14.0).strong().color(TEXT));
                egui::Grid::new("about-grid").num_columns(2).spacing([18.0, 5.0]).show(ui, |ui| {
                    for (k, v) in [
                        ("版本", format!("YGY Process Scheduler {}", crate::store::APP_VERSION)),
                        ("权限", if snap.admin { "管理员：是".to_string() } else { "管理员：否（部分微调与规则需要以管理员身份运行）".to_string() }),
                        ("数据目录", snap.data_dir.clone()),
                    ] {
                        ui.label(RichText::new(k).size(12.0).color(MUTED));
                        ui.add(egui::Label::new(RichText::new(v).size(12.5).color(TEXT)).wrap());
                        ui.end_row();
                    }
                });
            });
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("当前用户登录后启动").size(14.0).strong().color(TEXT));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("登录 Windows 后自动启动 YGY").size(12.5).color(TEXT));
                    if toggle_switch(ui, startup_enabled).clicked() {
                        startup_enabled = !startup_enabled;
                        if !startup_enabled {
                            startup_resume = false;
                        }
                    }
                    ui.add_space(14.0);
                    ui.label(RichText::new("同时启用已保存的调度规则").size(12.5).color(if startup_enabled { TEXT } else { Color32::from_rgb(0x6f, 0x6f, 0x76) }));
                    let resp = ui.add_enabled_ui(startup_enabled, |ui| toggle_switch(ui, startup_resume)).inner;
                    if resp.clicked() {
                        startup_resume = !startup_resume;
                    }
                    ui.add_space(10.0);
                    if ui.add(primary_button("应用启动设置")).clicked() {
                        startup_apply = true;
                    }
                });
                let note = if snap.startup.other {
                    "启动项当前指向其他位置，应用后更新为当前程序。".to_string()
                } else if snap.startup.enabled {
                    "已登记登录启动；Windows 可能在“启动应用”设置里单独禁用它。".to_string()
                } else {
                    "当前未登记登录启动。".to_string()
                };
                ui.label(RichText::new(note).size(11.5).color(MUTED));
            });
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("采样与数据").size(14.0).strong().color(TEXT));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("采样间隔 (ms)").size(12.5).color(TEXT));
                    ui.add(egui::TextEdit::singleline(&mut poll_text).desired_width(90.0));
                    if ui.add(small_button("应用")).clicked() {
                        if let Ok(ms) = poll_text.trim().parse::<u32>() {
                            poll_apply = Some(ms);
                        }
                    }
                    if ui.add(small_button("立即采样")).clicked() {
                        let _ = tx2.send(Cmd::SampleNow);
                    }
                    ui.label(RichText::new("实际采样 700–2000 ms，界面每 250 ms 刷新。").size(11.5).color(MUTED));
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.add(small_button("打开数据目录")).clicked() {
                        let _ = tx2.send(Cmd::OpenDataDir);
                    }
                    if ui.add(small_button("编辑设置文件")).clicked() {
                        let _ = tx2.send(Cmd::OpenSettingsFile);
                    }
                    if ui.add(small_button("导出设置")).clicked() {
                        let _ = tx2.send(Cmd::ExportSettings);
                    }
                    if ui.add(small_button("导入设置")).clicked() {
                        import_req = winapi::pick_file("选择 YGY 设置备份", &[("JSON", "*.json"), ("所有文件", "*.*")], Some("json"));
                    }
                    if ui.add(small_button("刷新微调状态")).clicked() {
                        let _ = tx2.send(Cmd::RefreshTweaks);
                    }
                    if ui.add(small_button("重置设置")).clicked() {
                        local_confirm = Some(Confirm::ResetSettings);
                    }
                    if ui.add(small_button("退出并恢复")).clicked() {
                        local_confirm = Some(Confirm::Quit);
                    }
                });
                ui.label(RichText::new("退出并恢复会停止调度、还原全部由 YGY 写入的进程/微调/电源/睡眠设置后退出。").size(11.5).color(MUTED));
            });
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("调度说明").size(14.0).strong().color(TEXT));
                ui.label(RichText::new("• 规则按 EXE 精确匹配或通配符匹配；完整路径优先于文件名，“始终”优先于前台/后台。").size(12.0).color(MUTED));
                ui.label(RichText::new("• CPU 分配使用 Windows CPU Sets（软）或亲和性掩码（硬）；优先级、内存优先级、I/O 优先级、效率模式均通过 Win32 进程 API 设置。").size(12.0).color(MUTED));
                ui.label(RichText::new("• 停止调度、退出程序或规则失效时，YGY 会把仍保持 YGY 写入值的字段恢复为原值。").size(12.0).color(MUTED));
            });
        });
        self.scroll_settings = off;
        self.poll_text = poll_text;
        self.startup_enabled = startup_enabled;
        self.startup_resume = startup_resume;
        if let Some(ms) = poll_apply {
            let _ = tx.send(Cmd::SetPollInterval(ms));
        }
        if startup_apply {
            let _ = tx.send(Cmd::SetStartup { enabled: startup_enabled, resume: startup_enabled && startup_resume });
        }
        if let Some(path) = import_req {
            let _ = tx.send(Cmd::ImportSettings(path));
        }
        if let Some(c) = local_confirm {
            self.confirm = Some(c);
        }
    }

    fn confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(confirm) = self.confirm.clone() else {
            return;
        };
        let (title, body, ok_label) = match &confirm {
            Confirm::Tweak { label, enabled, .. } => (
                label.clone(),
                format!("此项会修改系统或驱动设置，可能需要重启设备或系统。\n确定要{}“{}”吗？", if *enabled { "开启" } else { "关闭" }, label),
                if *enabled { "确认开启".to_string() } else { "确认关闭".to_string() },
            ),
            Confirm::DeleteRule { target, .. } => ("删除规则".to_string(), format!("删除 {} 的规则？", target), "删除".to_string()),
            Confirm::DeleteMask { name, .. } => ("删除掩码".to_string(), format!("删除核心掩码 {}？", name), "删除".to_string()),
            Confirm::DeletePowerPlan { name, .. } => ("删除电源计划".to_string(), format!("删除电源计划 {}？此操作不可撤销。", name), "删除".to_string()),
            Confirm::RuleSave { rule, .. } => ("高优先级".to_string(), format!("高优先级可能影响系统响应。\n确定保存 {} 的高优先级规则吗？", rule.target), "保存".to_string()),
            Confirm::RestoreAllTweaks => ("还原全部微调".to_string(), "还原所有由 YGY 写入且尚未还原的系统微调？".to_string(), "还原".to_string()),
            Confirm::Quit => ("退出并恢复".to_string(), "退出 YGY 并还原本会话所做的调整？".to_string(), "退出".to_string()),
            Confirm::ResetSettings => ("重置设置".to_string(), "重置所有设置为默认值？不会删除规则或掩码。".to_string(), "重置".to_string()),
            Confirm::DeviceAffinity { name, mask, .. } => (
                "设置中断核心".to_string(),
                if *mask == 0 {
                    format!("清除 {} 的固定中断核心（恢复驱动默认）并重启设备？", name)
                } else {
                    format!("修改 {} 的中断核心（掩码 0x{:X}）并重启设备？", name, mask)
                },
                "应用".to_string(),
            ),
            Confirm::DeviceMsi { name, enabled, .. } => (
                "切换 MSI".to_string(),
                format!("{} {} 的 MSI 并重启设备？", if *enabled { "开启" } else { "关闭" }, name),
                "应用".to_string(),
            ),
            Confirm::DeviceEnabled { name, enabled, .. } => (
                "设备开关".to_string(),
                format!("{} {}？", if *enabled { "启用" } else { "禁用" }, name),
                if *enabled { "启用".to_string() } else { "禁用".to_string() },
            ),
            Confirm::DeviceRestore { name, .. } => ("还原设备".to_string(), format!("还原 {} 的中断/MSI 设置？", name), "还原".to_string()),
            Confirm::DevicesRestoreAll => ("还原全部".to_string(), "还原所有由 YGY 写入的设备中断/RSS 设置？".to_string(), "还原".to_string()),
            Confirm::ApplyLayout { restart } => (
                "应用建议布局".to_string(),
                if *restart {
                    "写入设备中断配置并重启受影响设备？显卡可能黑屏几秒，USB 设备和网络可能会中断几秒钟。".to_string()
                } else {
                    "写入设备中断配置？更改将在下次 Windows 重启后生效。".to_string()
                },
                "应用布局".to_string(),
            ),
            Confirm::ApplyRss { name, .. } => ("应用 RSS".to_string(), format!("修改 {} 的 RSS 并重启网卡？", name), "应用".to_string()),
        };
        let mut decision: Option<bool> = None;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_min_width(360.0);
                ui.label(RichText::new(body).size(12.5).color(TEXT));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.add(primary_button(&ok_label)).clicked() {
                        decision = Some(true);
                    }
                    if ui.add(small_button("取消")).clicked() {
                        decision = Some(false);
                    }
                });
            });
        match decision {
            None => {}
            Some(false) => self.confirm = None,
            Some(true) => {
                self.confirm = None;
                match confirm {
                    Confirm::Tweak { name, enabled, .. } => {
                        let _ = self.tx.send(Cmd::SetTweak { name, enabled });
                    }
                    Confirm::DeleteRule { index, .. } => {
                        let _ = self.tx.send(Cmd::DeleteRule(index));
                    }
                    Confirm::DeleteMask { id, .. } => {
                        let _ = self.tx.send(Cmd::DeleteMask(id));
                    }
                    Confirm::DeletePowerPlan { guid, .. } => {
                        let _ = self.tx.send(Cmd::DeletePowerPlan(guid));
                    }
                    Confirm::RuleSave { rule, index } => {
                        match index {
                            Some(i) => {
                                let _ = self.tx.send(Cmd::UpdateRule { index: i, rule });
                                self.rule_editing = None;
                            }
                            None => {
                                let _ = self.tx.send(Cmd::AddRule(rule));
                            }
                        }
                        self.rule_target.clear();
                        self.rule_selection.clear();
                        self.rule_pattern = false;
                        self.rule_prevent_sleep = false;
                    }
                    Confirm::RestoreAllTweaks => {
                        let _ = self.tx.send(Cmd::RestoreTweaks(None));
                    }
                    Confirm::Quit => {
                        let _ = self.tx.send(Cmd::QuitAndRestore);
                    }
                    Confirm::ResetSettings => {
                        let _ = self.tx.send(Cmd::ResetSettings);
                    }
                    Confirm::DeviceAffinity { instance_id, mask, .. } => {
                        let _ = self.tx.send(Cmd::DeviceSetAffinity { instance_id, mask });
                    }
                    Confirm::DeviceMsi { instance_id, .. } => {
                        let _ = self.tx.send(Cmd::DeviceToggleMsi { instance_id });
                    }
                    Confirm::DeviceEnabled { instance_id, .. } => {
                        let _ = self.tx.send(Cmd::DeviceToggleEnabled { instance_id });
                    }
                    Confirm::DeviceRestore { instance_id, .. } => {
                        let _ = self.tx.send(Cmd::DeviceRestore(instance_id));
                    }
                    Confirm::DevicesRestoreAll => {
                        let _ = self.tx.send(Cmd::DevicesRestoreAll);
                    }
                    Confirm::ApplyLayout { restart } => {
                        let _ = self.tx.send(Cmd::ApplyDeviceLayout { restart });
                    }
                    Confirm::ApplyRss { adapter_id, base, max, .. } => {
                        let _ = self.tx.send(Cmd::ApplyRss { adapter_id, base, max });
                    }
                }
            }
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        egui::TopBottomPanel::top("top-bar")
            .frame(Frame::none().fill(BG).inner_margin(Margin::symmetric(22.0, 0.0)))
            .exact_height(58.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if let Some(icon) = &self.icon {
                        let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                        ui.painter().image(icon.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    } else if let Some((emblem, _)) = &self.emblem {
                        let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                        ui.painter().image(emblem.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    ui.label(RichText::new("YGY").size(15.0).strong().color(TEXT));
                    // centered capsule nav
                    let avail = ui.available_width();
                    let nav_w: f32 = PAGES.iter().map(|p| p.chars().count() as f32 * 12.0 + 24.0).sum::<f32>() + 12.0;
                    let right_w = 130.0;
                    let left_w = 74.0;
                    let pad = ((avail - nav_w - right_w - left_w) / 2.0 + left_w).max(6.0);
                    ui.add_space(pad.min(avail * 0.5));
                    Frame::none().fill(Color32::from_rgb(0x0c, 0x0c, 0x0d)).rounding(Rounding::same(18.0)).inner_margin(Margin::symmetric(5.0, 4.0)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (i, name) in PAGES.iter().enumerate() {
                                let active = self.page == i;
                                let btn = egui::Button::new(RichText::new(*name).size(12.0).color(if active { Color32::from_rgb(0x11, 0x11, 0x12) } else { Color32::from_rgb(0xdd, 0xdd, 0xe2) }))
                                    .fill(if active { Color32::from_rgb(0xf1, 0xf1, 0xf2) } else { Color32::TRANSPARENT })
                                    .rounding(Rounding::same(14.0))
                                    .stroke(Stroke::NONE)
                                    .min_size(vec2(0.0, 28.0));
                                if ui.add(btn).clicked() && !active {
                                    self.page = i;
                                }
                            }
                        });
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        Frame::none().fill(Color32::from_rgb(0x10, 0x10, 0x11)).rounding(Rounding::same(16.0)).inner_margin(Margin::symmetric(12.0, 6.0)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                                let live = snap.tick_count > 0;
                                ui.painter().circle_filled(r.center(), 3.2, if live { GOOD } else { Color32::from_rgb(0x77, 0x77, 0x7e) });
                                ui.label(RichText::new(if live { "本机已连接" } else { "准备连接" }).size(11.0).strong().color(if live { TEXT } else { MUTED }));
                            });
                        });
                    });
                });
            });
    }

    fn footer(&self, ctx: &egui::Context, snap: &Snapshot) {
        let now = ctx.input(|i| i.time);
        let toast_active = now < self.toast_until && !snap.toast.is_empty();
        let right = if toast_active {
            let t = &snap.toast;
            if t.chars().count() > 26 {
                format!("{}…", t.chars().take(24).collect::<String>())
            } else {
                t.clone()
            }
        } else {
            "LOCAL / WINDOWS".to_string()
        };
        egui::TopBottomPanel::bottom("footer")
            .frame(Frame::none().fill(Color32::from_rgb(0x0e, 0x0e, 0x0f)).inner_margin(Margin::symmetric(24.0, 0.0)))
            .exact_height(32.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("YGY PROCESS SCHEDULER").size(10.0).strong().color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(right).size(10.0).strong().color(if toast_active { ACCENT } else { MUTED }));
                    });
                });
            });
    }
}

fn prio_label(index: usize) -> &'static str {
    if index == 0 {
        "不改"
    } else {
        PRIORITIES[index - 1].0
    }
}

enum TweakAction {
    Toggle(bool),
    Open,
    Restore(String),
}

fn tweak_card(ui: &mut Ui, t: &TweakStatus, pending_id: Option<&str>) -> Option<TweakAction> {
    let mut action: Option<TweakAction> = None;
    Frame::none()
        .fill(CARD)
        .rounding(Rounding::same(10.0))
        .stroke(Stroke::new(1.0, CARD_LINE))
        .inner_margin(Margin::symmetric(18.0, 12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let left_w = (ui.available_width() - 220.0).max(220.0);
                ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::LEFT), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let color = if !t.available { DOT_NA } else if t.enabled { DOT_ON } else { DOT_OFF };
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.5, color);
                        ui.label(RichText::new(&t.label).size(14.0).strong().color(TEXT));
                        if pending_id.is_some() {
                            ui.label(RichText::new("已写入 · 可还原").size(11.0).color(ACCENT));
                        }
                    });
                    ui.add_space(1.0);
                    ui.add(egui::Label::new(RichText::new(&t.description).size(12.0).color(MUTED)).wrap());
                    if let Some(err) = &t.error {
                        ui.add(egui::Label::new(RichText::new(err).size(11.5).color(WARN)).wrap());
                    } else if !t.status_text.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&t.status_text).size(11.5).color(MUTED)).wrap());
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if t.guided {
                        let btn = egui::Button::new(RichText::new("打开设置").size(12.5).strong().color(TEXT))
                            .fill(Color32::from_rgb(0x2c, 0x2c, 0x30))
                            .rounding(Rounding::same(15.0))
                            .min_size(vec2(92.0, 30.0));
                        if ui.add(btn).clicked() {
                            action = Some(TweakAction::Open);
                        }
                    } else {
                        let sw = toggle_switch(ui, t.enabled);
                        ui.label(RichText::new(if t.enabled { "开" } else { "关" }).size(12.0).color(MUTED));
                        ui.add_space(4.0);
                        if let Some(id) = pending_id {
                            if ui.add(small_button("还原")).clicked() {
                                action = Some(TweakAction::Restore(id.to_string()));
                            }
                            ui.add_space(4.0);
                        }
                        if sw.clicked() {
                            action = Some(TweakAction::Toggle(!t.enabled));
                        }
                    }
                });
            });
        });
    action
}


impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_snapshot();
        let now = ctx.input(|i| i.time);
        if self.snap.toast_seq != self.toast_seen {
            self.toast_seen = self.snap.toast_seq;
            self.toast_until = now + 4.0;
        }
        let snap = self.snap.clone();
        let tx = self.tx.clone();
        self.top_bar(ctx, &snap);
        self.footer(ctx, &snap);
        let is_home = self.page == 0;
        let frame = if is_home { Frame::none().fill(BG) } else { Frame::none().fill(BG).inner_margin(Margin::symmetric(22.0, 14.0)) };
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| match self.page {
            0 => self.page_home(ui, &snap, &tx),
            1 => self.page_processes(ui, &snap, &tx),
            2 => self.page_masks(ui, &snap, &tx),
            3 => self.page_rules(ui, &snap, &tx),
            4 => self.page_power(ui, &snap, &tx),
            5 => self.page_diag(ui, &snap, &tx),
            6 => self.page_activity(ui, &snap, &tx),
            7 => self.page_tweaks(ui, &snap, &tx),
            8 => self.page_interrupts(ui, &snap, &tx),
            _ => self.page_settings(ui, &snap, &tx),
        });
        self.confirm_modal(ctx);
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}
