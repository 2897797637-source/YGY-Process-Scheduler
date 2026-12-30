#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "512"]
//! YGY Process Scheduler 2.0.5 — native Rust rewrite.
//! One executable, one process: Win32 process/power/registry APIs + egui (glow) UI.

mod engine;
mod interrupts;
mod store;
mod tweaks;
mod ui;
mod winapi;
mod worker;

use std::io::Write;

#[link(name = "kernel32")]
extern "system" {
    fn AttachConsole(pid: u32) -> i32;
}

fn out(line: &str) {
    let mut o = std::io::stdout();
    let _ = writeln!(o, "{line}");
}

fn cli(args: &[String]) -> i32 {
    unsafe {
        AttachConsole(0xFFFF_FFFF);
    }
    match args[0].as_str() {
        "--version" | "-V" => {
            out(&format!("YGY Process Scheduler {} (Rust native, Win32 + egui)", store::APP_VERSION));
            0
        }
        "--help" | "-h" => {
            out("YGY Process Scheduler 2.0.5 — 原生 Rust 单进程版");
            out("用法：");
            out("  ygy                         启动图形界面");
            out("  ygy --version               显示版本");
            out("  ygy --list-tweaks           列出 17 项系统微调及状态");
            out("  ygy --tweak NAME on|off     设置系统微调（写入前自动备份）");
            out("  ygy --restore-tweaks        还原全部未还原的微调");
            out("  ygy --list-processes        列出进程（PID / 名称 / 优先级 / 效率模式）");
            out("  ygy --list-rules            列出已保存规则");
            out("  ygy --list-plans            列出电源计划");
            out("  ygy --self-test             运行本机只读自检");
            0
        }
        "--list-tweaks" => {
            for t in tweaks::list() {
                let state = if t.guided { "guided" } else if t.enabled { "on" } else { "off" };
                let avail = if t.available { "ok" } else { "n/a" };
                let note = match &t.error {
                    Some(e) => e.clone(),
                    None => t.status_text.clone(),
                };
                out(&format!("{:<22} {:<6} {:<4} {}", t.name, state, avail, note));
            }
            0
        }
        "--tweak" => {
            if args.len() < 3 {
                out("用法：ygy --tweak <名称> on|off");
                return 2;
            }
            let on = matches!(args[2].to_lowercase().as_str(), "on" | "1" | "true" | "enable");
            match tweaks::set_tweak(&args[1], on) {
                Ok(st) => {
                    out(&format!("{} -> {}", st.name, if st.enabled { "on" } else { "off" }));
                    0
                }
                Err(e) => {
                    out(&format!("失败：{e}"));
                    1
                }
            }
        }
        "--restore-tweaks" => match tweaks::restore(None) {
            Ok(n) => {
                out(&format!("已还原 {n} 项系统微调"));
                0
            }
            Err(e) => {
                out(&format!("失败：{e}"));
                1
            }
        },
        "--list-processes" => {
            let own = std::process::id();
            let session = winapi::own_session();
            let root = winapi::windows_root();
            let mut count = 0usize;
            for (pid, snap_name, threads) in winapi::snapshot_pids() {
                match winapi::quick_info(pid) {
                    Some(q) => {
                        let name = winapi::basename(&q.path);
                        let editable = pid != own && session != 0 && !q.path.to_lowercase().starts_with(&root) && winapi::process_session(pid) == session;
                        out(&format!(
                            "{:<7} {:<28} thr={:<4} pri={:<6} eff={} ws={:.1}MB {}",
                            pid,
                            name,
                            threads,
                            engine::priority_label(q.priority),
                            q.efficiency,
                            q.working_set as f64 / 1_048_576.0,
                            if editable { "editable" } else { "-" }
                        ));
                        count += 1;
                    }
                    None => {
                        out(&format!("{:<7} {:<28} thr={:<4} (无法打开)", pid, snap_name, threads));
                        count += 1;
                    }
                }
            }
            out(&format!("共 {count} 个进程"));
            0
        }
        "--list-rules" => {
            let (rules, err) = engine::load_rules();
            if let Some(e) = err {
                out(&format!("规则文件错误：{e}"));
                return 1;
            }
            for r in &rules {
                out(&format!(
                    "{:<40} scope={:<10} pri={:<6} cpu={:<11} sel={:<16} mem={:<8} io={:<8} eff={:<6} {}",
                    r.target, r.scope, r.priority, r.cpu, r.selection, r.memory_priority, r.io_priority, r.efficiency, if r.enabled { "enabled" } else { "disabled" }
                ));
            }
            out(&format!("共 {} 条规则 · {}", rules.len(), store::rules_path().display()));
            0
        }
        "--list-plans" => match engine::list_plans() {
            Ok(plans) => {
                for p in plans {
                    out(&format!("{} {} {}", if p.active { "*" } else { " " }, p.guid, p.name));
                }
                0
            }
            Err(e) => {
                out(&format!("失败：{e}"));
                1
            }
        },
        "--self-test" => {
            let mut ok = true;
            let mut check = |name: &str, pass: bool, detail: String| {
                out(&format!("[{}] {:<24} {}", if pass { "PASS" } else { "FAIL" }, name, detail));
                if !pass {
                    ok = false;
                }
            };
            let cores = winapi::query_topology();
            match &cores {
                Ok(c) => check("CPU 拓扑 (CPU Sets)", !c.is_empty(), format!("{} 个逻辑 CPU，{} 个可用", c.len(), c.iter().filter(|x| x.available()).count())),
                Err(e) => check("CPU 拓扑 (CPU Sets)", false, e.clone()),
            }
            let procs = winapi::snapshot_pids();
            check("进程枚举", procs.len() > 5, format!("{} 个进程", procs.len()));
            let (idle, kernel, user) = winapi::system_times();
            check("系统时间", kernel > 0 && user > 0 && idle > 0, format!("idle={idle} kernel={kernel} user={user}"));
            let (mem_pct, used, total) = winapi::memory_status();
            check("内存状态", total > 0.0, format!("{:.0}% · {:.0}/{:.0} MB", mem_pct, used, total));
            let perf = winapi::query_processor_perf();
            check("中断计数器", !perf.is_empty(), format!("{} 个 CPU", perf.len()));
            let ts = tweaks::list();
            check("系统微调", ts.len() == 17, format!("{} 项 · {} 项可用", ts.len(), ts.iter().filter(|t| t.available).count()));
            let mut masks = store::load_masks();
            if let Ok(c) = &cores {
                store::ensure_builtin_masks(&mut masks, c);
            }
            check("核心掩码", masks.len() >= 2, format!("{} 个掩码", masks.len()));
            let (rules, err) = engine::load_rules();
            check("规则文件", err.is_none(), err.unwrap_or_else(|| format!("{} 条规则", rules.len())));
            match engine::list_plans() {
                Ok(p) => check("电源计划", !p.is_empty(), format!("{} 个计划，当前 {}", p.len(), p.iter().find(|x| x.active).map(|x| x.name.clone()).unwrap_or_default())),
                Err(e) => check("电源计划", false, e),
            }
            let settings = store::Settings::load(store::settings_path());
            check("设置文件", settings.error.is_empty(), format!("{} 项设置 · {}", settings.data.len(), settings.path.display()));
            let pid = std::process::id();
            match winapi::quick_info(pid) {
                Some(q) => check("进程字段读取", q.priority > 0, format!("自身 pid={pid} pri={} eff={} ws={:.1}MB", engine::priority_label(q.priority), q.efficiency, q.working_set as f64 / 1_048_576.0)),
                None => check("进程字段读取", false, "无法读取自身进程".to_string()),
            }
            if ok {
                out("SELF-TEST PASSED");
                0
            } else {
                out("SELF-TEST FAILED");
                1
            }
        }
        other => {
            out(&format!("未知参数：{other}（使用 --help 查看用法）"));
            2
        }
    }
}

fn load_icon() -> Option<eframe::egui::IconData> {
    let img = image::load_from_memory(include_bytes!("../assets/ygy-icon.png")).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(eframe::egui::IconData { rgba: img.into_raw(), width: w, height: h })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let gui_flags = ["--resume-rules", "--tray", "--minimized"];
    if args.len() > 1 && !gui_flags.contains(&args[1].as_str()) {
        let code = cli(&args[1..]);
        std::process::exit(code);
    }
    if args.iter().skip(1).any(|a| a == "--resume-rules") {
        std::env::set_var("YGY_RESUME_RULES", "1");
    }
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([1080.0, 700.0])
        .with_title("YGY Process Scheduler 2.0.5");
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    if let Err(err) = eframe::run_native("YGY Process Scheduler", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc))))) {
        let dir = store::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("rust-error.log"), format!("eframe error: {err}\n"));
    }
}
