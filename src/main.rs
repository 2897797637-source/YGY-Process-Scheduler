#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "512"]
//! YGY Process Scheduler 2.10.0 — native Rust rewrite.
//! One executable, one process: Win32 process/power/registry APIs + egui (glow) UI.

mod engine;
mod i18n;
mod interrupts;
mod log_i18n;
mod store;
mod tray;
mod tweaks;
mod ui;
mod winapi;
mod worker;

use std::io::Write;

#[link(name = "kernel32")]
extern "system" {
    fn AttachConsole(pid: u32) -> i32;
}

fn out(line: impl AsRef<str>) {
    let mut o = std::io::stdout();
    let _ = writeln!(o, "{}", line.as_ref());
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
            out(crate::i18n::tr("YGY Process Scheduler 2.10.0 — 原生 Rust 单进程版"));
            out(crate::i18n::tr("用法："));
            out(crate::i18n::tr("  ygy                         启动图形界面"));
            out(crate::i18n::tr("  ygy --version               显示版本"));
            out(crate::i18n::tr("  ygy --list-tweaks           列出 17 项系统微调及状态"));
            out(crate::i18n::tr("  ygy --tweak NAME on|off     设置系统微调（写入前自动备份）"));
            out(crate::i18n::tr("  ygy --restore-tweaks        还原全部未还原的微调"));
            out(crate::i18n::tr("  ygy --list-processes        列出进程（PID / 名称 / 优先级 / 效率模式）"));
            out(crate::i18n::tr("  ygy --list-rules            列出已保存规则"));
            out(crate::i18n::tr("  ygy --list-plans            列出电源计划"));
            out(crate::i18n::tr("  ygy --self-test             运行本机只读自检"));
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
                out(crate::i18n::tr("用法：ygy --tweak <名称> on|off"));
                return 2;
            }
            let on = matches!(args[2].to_lowercase().as_str(), "on" | "1" | "true" | "enable");
            match tweaks::set_tweak(&args[1], on) {
                Ok(st) => {
                    out(&format!("{} -> {}", st.name, if st.enabled { "on" } else { "off" }));
                    0
                }
                Err(e) => {
                    out(&(if crate::i18n::en() { format!("Failed: {e}") } else { format!("失败：{e}") }));
                    1
                }
            }
        }
        "--restore-tweaks" => match tweaks::restore(None) {
            Ok(n) => {
                out(&(if crate::i18n::en() { format!("Restored {n} system tweak(s)") } else { format!("已还原 {n} 项系统微调") }));
                0
            }
            Err(e) => {
                out(&(if crate::i18n::en() { format!("Failed: {e}") } else { format!("失败：{e}") }));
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
                        out(&if crate::i18n::en() { format!("{:<7} {:<28} thr={:<4} (cannot open)", pid, snap_name, threads) } else { format!("{:<7} {:<28} thr={:<4} (无法打开)", pid, snap_name, threads) });
                        count += 1;
                    }
                }
            }
            out(&(if crate::i18n::en() { format!("{count} processes") } else { format!("共 {count} 个进程") }));
            0
        }
        "--list-rules" => {
            let (rules, err) = engine::load_rules();
            if let Some(e) = err {
                out(&(if crate::i18n::en() { format!("Rules file error: {e}") } else { format!("规则文件错误：{e}") }));
                return 1;
            }
            for r in &rules {
                out(&format!(
                    "{:<40} scope={:<10} pri={:<6} cpu={:<11} sel={:<16} mem={:<8} io={:<8} eff={:<6} {}",
                    r.target, r.scope, r.priority, r.cpu, r.selection, r.memory_priority, r.io_priority, r.efficiency, if r.enabled { "enabled" } else { "disabled" }
                ));
            }
            out(&if crate::i18n::en() { format!("{} rule(s) · {}", rules.len(), store::rules_path().display()) } else { format!("共 {} 条规则 · {}", rules.len(), store::rules_path().display()) });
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
                out(&(if crate::i18n::en() { format!("Failed: {e}") } else { format!("失败：{e}") }));
                1
            }
        },
        "--self-test" => {
            let mut ok = true;
            let mut check = |name: String, pass: bool, detail: String| {
                out(&format!("[{}] {:<24} {}", if pass { "PASS" } else { "FAIL" }, name, detail));
                if !pass {
                    ok = false;
                }
            };
            let cores = winapi::query_topology();
            match &cores {
                Ok(c) => check(crate::i18n::tr("CPU 拓扑 (CPU Sets)"), !c.is_empty(), if crate::i18n::en() { format!("{} logical CPUs, {} available", c.len(), c.iter().filter(|x| x.available()).count()) } else { format!("{} 个逻辑 CPU，{} 个可用", c.len(), c.iter().filter(|x| x.available()).count()) }),
                Err(e) => check(crate::i18n::tr("CPU 拓扑 (CPU Sets)"), false, e.clone()),
            }
            let procs = winapi::snapshot_pids();
            check(crate::i18n::tr("进程枚举"), procs.len() > 5, if crate::i18n::en() { format!("{} processes", procs.len()) } else { format!("{} 个进程", procs.len()) });
            let (idle, kernel, user) = winapi::system_times();
            check(crate::i18n::tr("系统时间"), kernel > 0 && user > 0 && idle > 0, format!("idle={idle} kernel={kernel} user={user}"));
            let (mem_pct, used, total) = winapi::memory_status();
            check(crate::i18n::tr("内存状态"), total > 0.0, format!("{:.0}% · {:.0}/{:.0} MB", mem_pct, used, total));
            let perf = winapi::query_processor_perf();
            check(crate::i18n::tr("中断计数器"), !perf.is_empty(), if crate::i18n::en() { format!("{} CPUs", perf.len()) } else { format!("{} 个 CPU", perf.len()) });
            let ts = tweaks::list();
            check(crate::i18n::tr("系统微调"), ts.len() == 17, if crate::i18n::en() { format!("{} items · {} available", ts.len(), ts.iter().filter(|t| t.available).count()) } else { format!("{} 项 · {} 项可用", ts.len(), ts.iter().filter(|t| t.available).count()) });
            let mut masks = store::load_masks();
            if let Ok(c) = &cores {
                store::ensure_builtin_masks(&mut masks, c);
            }
            check(crate::i18n::tr("核心掩码"), masks.len() >= 2, if crate::i18n::en() { format!("{} masks", masks.len()) } else { format!("{} 个掩码", masks.len()) });
            let (rules, err) = engine::load_rules();
            check(crate::i18n::tr("规则文件"), err.is_none(), err.unwrap_or_else(|| if crate::i18n::en() { format!("{} rules", rules.len()) } else { format!("{} 条规则", rules.len()) }));
            match engine::list_plans() {
                Ok(p) => check(crate::i18n::tr("电源计划"), !p.is_empty(), if crate::i18n::en() { format!("{} plans, current {}", p.len(), p.iter().find(|x| x.active).map(|x| x.name.clone()).unwrap_or_default()) } else { format!("{} 个计划，当前 {}", p.len(), p.iter().find(|x| x.active).map(|x| x.name.clone()).unwrap_or_default()) }),
                Err(e) => check(crate::i18n::tr("电源计划"), false, e),
            }
            let settings = store::Settings::load(store::settings_path());
            check(crate::i18n::tr("设置文件"), settings.error.is_empty(), if crate::i18n::en() { format!("{} settings · {}", settings.data.len(), settings.path.display()) } else { format!("{} 项设置 · {}", settings.data.len(), settings.path.display()) });
            let pid = std::process::id();
            match winapi::quick_info(pid) {
                Some(q) => check(crate::i18n::tr("进程字段读取"), q.priority > 0, if crate::i18n::en() { format!("self pid={pid} pri={} eff={} ws={:.1}MB", engine::priority_label(q.priority), q.efficiency, q.working_set as f64 / 1_048_576.0) } else { format!("自身 pid={pid} pri={} eff={} ws={:.1}MB", engine::priority_label(q.priority), q.efficiency, q.working_set as f64 / 1_048_576.0) }),
                None => check(crate::i18n::tr("进程字段读取"), false, crate::i18n::tr("无法读取自身进程").to_string()),
            }
            let g1 = engine::is_game("Game-Win64-Shipping.exe", r"D:\Whatever\Binaries\Win64\Game-Win64-Shipping.exe", &[], &[]);
            let g2 = engine::is_game("Game.exe", r"D:\SteamLibrary\steamapps\common\Foo\Game.exe", &[], &[]);
            let n1 = !engine::is_game("steam.exe", r"C:\Program Files (x86)\Steam\steam.exe", &[], &[]);
            let n2 = !engine::is_game("UnityCrashHandler64.exe", r"D:\SteamLibrary\steamapps\common\Foo\UnityCrashHandler64.exe", &[], &[]);
            let e1 = !engine::is_game("Game.exe", r"D:\SteamLibrary\steamapps\common\Foo\Game.exe", &[], &["game.exe".to_string()]);
            let m1 = engine::is_game("MyTool.exe", r"C:\Tools\MyTool.exe", &["mytool.exe".to_string()], &[]);
            let gpass = g1 && g2 && n1 && n2 && e1 && m1;
            check(crate::i18n::tr("游戏检测"), gpass, if gpass { crate::i18n::tr("路径特征/可执行文件特征/排除与手动列表").to_string() } else { format!("g1={g1} g2={g2} n1={n1} n2={n2} e1={e1} m1={m1}") });
            if ok {
                out("SELF-TEST PASSED");
                0
            } else {
                out("SELF-TEST FAILED");
                1
            }
        }
        other => {
            out(&(if crate::i18n::en() { format!("Unknown argument: {other} (use --help for usage)") } else { format!("未知参数：{other}（使用 --help 查看用法）") }));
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
    let boot_settings = store::Settings::load(store::settings_path());
    crate::i18n::apply_pref(&boot_settings.str_of("language", "system"));
    // "--resume-rules" is kept as a recognized GUI flag for login-startup entries
    // created by older versions; scheduling is always active now, so it needs no handling.
    let gui_flags = ["--resume-rules", "--tray", "--minimized"];
    if args.len() > 1 && !gui_flags.contains(&args[1].as_str()) {
        let code = cli(&args[1..]);
        std::process::exit(code);
    }
    if tray::wake_existing() {
        return;
    }
    let start_hidden = args.iter().skip(1).any(|a| a == "--tray" || a == "--minimized");
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size([1080.0, 700.0])
        .with_title("YGY Process Scheduler 2.10.0");
    if start_hidden {
        viewport = viewport.with_visible(false);
    }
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
