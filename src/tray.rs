//! System tray icon, close-to-tray and single-instance wake-up (Win32, no external crates).
//!
//! The tray icon lives on its own thread with a hidden top-level window and a
//! classic message loop. The egui UI thread keeps running while the main window
//! is hidden; tray actions send `Cmd`s to the worker or viewport commands to egui.
#![allow(dead_code, non_snake_case)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use eframe::egui;
use crate::winapi::wide;
use crate::worker::{Cmd, Snapshot};

type Hwnd = isize;
type Hinstance = isize;

const SHOW_EVENT_NAME: &str = "Local\\YGY.ProcessScheduler.OpenDesktop.v1";
const TRAY_CLASS: &str = "YGYProcessSchedulerTrayClass";
const TRAY_TITLE: &str = "YGY Process Scheduler";

const WM_NULL: u32 = 0;
const WM_DESTROY: u32 = 0x0002;
const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_APP: u32 = 0x8000;
const WM_TRAY: u32 = WM_APP + 1;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;

const IMAGE_ICON: u32 = 1;
const LR_SHARED: u32 = 0x8000;
const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;

const MF_STRING: u32 = 0x0000;
const MF_GRAYED: u32 = 0x0001;
const MF_DISABLED: u32 = 0x0002;
const MF_POPUP: u32 = 0x0010;
const MF_SEPARATOR: u32 = 0x0800;
const TPM_RETURNCMD: u32 = 0x0100;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_BOTTOMALIGN: u32 = 0x0020;

const QS_ALLINPUT: u32 = 0x04FF;
const PM_REMOVE: u32 = 0x0001;
const INFINITE: u32 = 0xFFFF_FFFF;
const EVENT_MODIFY_STATE: u32 = 0x0002;
const ERROR_ALREADY_EXISTS: u32 = 183;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_FAILED: u32 = 0xFFFF_FFFF;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
    lprivate: u32,
}

#[repr(C)]
struct WndClassExW {
    cbSize: u32,
    style: u32,
    lpfnWndProc: Option<extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: Hinstance,
    hIcon: Hinstance,
    hCursor: Hinstance,
    hbrBackground: Hinstance,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
    hIconSm: Hinstance,
}

#[repr(C)]
struct NotifyIconDataW {
    cbSize: u32,
    hWnd: Hwnd,
    uID: u32,
    uFlags: u32,
    uCallbackMessage: u32,
    hIcon: Hinstance,
    szTip: [u16; 128],
    dwState: u32,
    dwStateMask: u32,
    szInfo: [u16; 256],
    uVersion: u32,
    szInfoTitle: [u16; 64],
    dwInfoFlags: u32,
    guidItem: [u8; 16],
    hBalloonIcon: Hinstance,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hinstance;
    fn CreateEventW(attrs: *const c_void, manual_reset: i32, initial: i32, name: *const u16) -> isize;
    fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> isize;
    fn SetEvent(h: isize) -> i32;
    fn ResetEvent(h: isize) -> i32;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: Hwnd,
        menu: isize,
        inst: Hinstance,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize;
    fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn MsgWaitForMultipleObjects(count: u32, handles: *const isize, wait_all: i32, millis: u32, wake_mask: u32) -> u32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn LoadImageW(inst: Hinstance, name: *const u16, typ: u32, cx: i32, cy: i32, flags: u32) -> Hinstance;
    fn LoadIconW(inst: Hinstance, name: *const u16) -> Hinstance;
    fn GetSystemMetrics(index: i32) -> i32;
    fn CreatePopupMenu() -> isize;
    fn AppendMenuW(menu: isize, flags: u32, id: usize, text: *const u16) -> i32;
    fn SetMenuDefaultItem(menu: isize, id: u32, by_pos: u32) -> i32;
    fn TrackPopupMenu(menu: isize, flags: u32, x: i32, y: i32, reserved: i32, hwnd: Hwnd, rect: *const c_void) -> i32;
    fn DestroyMenu(menu: isize) -> i32;
    fn GetCursorPos(pt: *mut Point) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn PostMessageW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> i32;
    fn PostQuitMessage(code: i32);
    fn EnumWindows(cb: EnumWindowsProc, lparam: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
    fn GetClassNameW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn GetWindowTextW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn IsIconic(hwnd: Hwnd) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
}

type EnumWindowsProc = extern "system" fn(Hwnd, isize) -> i32;

const SW_HIDE: i32 = 0;
const SW_SHOWNORMAL: i32 = 1;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *const NotifyIconDataW) -> i32;
}

struct Shared {
    ctx: egui::Context,
    tx: Sender<Cmd>,
    shared: Arc<Mutex<Snapshot>>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();
static HWND: AtomicIsize = AtomicIsize::new(0);
static ICON_ON: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static TIP: OnceLock<Mutex<String>> = OnceLock::new();

fn tip_slot() -> &'static Mutex<String> {
    TIP.get_or_init(|| Mutex::new(TRAY_TITLE.to_string()))
}

/// Ask an already running instance to show its main window.
/// Returns true when another instance was found and signaled.
pub fn wake_existing() -> bool {
    unsafe {
        let name = wide(SHOW_EVENT_NAME);
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if h != 0 {
            SetEvent(h);
            CloseHandle(h as *mut c_void);
            true
        } else {
            false
        }
    }
}

/// Start the tray thread. Must be called once from the UI thread.
pub fn start(ctx: egui::Context, tx: Sender<Cmd>, show_icon: bool, shared: Arc<Mutex<Snapshot>>) {
    let _ = SHARED.set(Shared { ctx, tx, shared });
    unsafe {
        let name = wide(SHOW_EVENT_NAME);
        let ev = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
        if ev == 0 {
            return;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Lost the race against another instance: wake it and leave.
            SetEvent(ev);
            CloseHandle(ev as *mut c_void);
            std::process::exit(0);
        }
        let _ = std::thread::Builder::new().name("ygy-tray".into()).spawn(move || tray_thread(ev, show_icon));
    }
}

/// True while the tray icon is registered.
pub fn icon_active() -> bool {
    ICON_ON.load(Ordering::SeqCst)
}

/// Update the tray tooltip text.
pub fn set_tip(text: &str) {
    if let Ok(mut slot) = tip_slot().lock() {
        *slot = text.to_string();
    }
    let hwnd = HWND.load(Ordering::SeqCst);
    if hwnd == 0 || !ICON_ON.load(Ordering::SeqCst) {
        return;
    }
    unsafe {
        let mut nid: NotifyIconDataW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NotifyIconDataW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_TIP;
        fill_tip(&mut nid.szTip);
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Show or hide the tray icon at runtime (follows the showTrayIcon setting).
pub fn set_enabled(on: bool) {
    let hwnd = HWND.load(Ordering::SeqCst);
    if hwnd == 0 {
        ICON_ON.store(false, Ordering::SeqCst);
        return;
    }
    unsafe {
        if on && !ICON_ON.load(Ordering::SeqCst) {
            add_icon(hwnd);
        } else if !on && ICON_ON.load(Ordering::SeqCst) {
            let mut nid: NotifyIconDataW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NotifyIconDataW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            ICON_ON.store(false, Ordering::SeqCst);
        }
    }
}

/// Remove the icon before the process exits (used by Quit & Restore).
pub fn shutdown() {
    set_enabled(false);
}

/// Bring the main window back from the tray.
///
/// A hidden window does not receive paint events, so egui frames may not run while
/// minimized to tray; the queued `ViewportCommand::Visible(true)` would then never
/// be processed. Show the top-level HWND directly first, then sync egui's state.
pub fn show_window() {
    let h = main_hwnd();
    if h != 0 {
        unsafe {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            } else {
                ShowWindow(h, SW_SHOWNORMAL);
            }
            ShowWindow(h, SW_SHOW);
            SetForegroundWindow(h);
        }
    }
    let Some(shared) = SHARED.get() else { return };
    let ctx = &shared.ctx;
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.request_repaint();
}

/// Hide the main window to the tray (used for `--tray` / `--minimized` startup).
pub fn hide_window() {
    let h = main_hwnd();
    if h != 0 {
        unsafe {
            ShowWindow(h, SW_HIDE);
        }
    }
    if let Some(shared) = SHARED.get() {
        shared.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        shared.ctx.request_repaint();
    }
}

extern "system" fn enum_main_window(hwnd: Hwnd, lp: isize) -> i32 {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd as *mut c_void, &mut pid);
        if pid != GetCurrentProcessId() {
            return 1;
        }
        if hwnd == HWND.load(Ordering::SeqCst) {
            return 1;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(hwnd, cls.as_mut_ptr(), 64).max(0) as usize;
        let class = String::from_utf16_lossy(&cls[..n]);
        if class == TRAY_CLASS {
            return 1;
        }
        let mut title = [0u16; 128];
        let m = GetWindowTextW(hwnd, title.as_mut_ptr(), 128).max(0) as usize;
        let title = String::from_utf16_lossy(&title[..m]);
        if title.starts_with(TRAY_TITLE) {
            *(lp as *mut isize) = hwnd;
            return 0;
        }
        1
    }
}

fn main_hwnd() -> isize {
    let mut found: isize = 0;
    unsafe {
        EnumWindows(enum_main_window, &mut found as *mut isize as isize);
    }
    found
}

fn fill_tip(buf: &mut [u16; 128]) {
    let text = tip_slot().lock().map(|s| s.clone()).unwrap_or_else(|_| TRAY_TITLE.to_string());
    buf.fill(0);
    let max = buf.len() - 1;
    for (dst, ch) in buf.iter_mut().zip(text.encode_utf16().take(max)) {
        *dst = ch;
    }
}

unsafe fn add_icon(hwnd: Hwnd) {
    let hinst = GetModuleHandleW(std::ptr::null());
    let mut hicon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_SHARED);
    if hicon == 0 {
        hicon = LoadIconW(hinst, 1 as *const u16);
    }
    let mut nid: NotifyIconDataW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NotifyIconDataW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = hicon;
    fill_tip(&mut nid.szTip);
    if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
        ICON_ON.store(true, Ordering::SeqCst);
    }
}

unsafe fn send_cmd(cmd: Cmd) {
    if let Some(shared) = SHARED.get() {
        let _ = shared.tx.send(cmd);
        shared.ctx.request_repaint();
    }
}

/// Telemetry + plan list shown in the tray context menu (pure data, unit-tested).
fn menu_data(shared: &Arc<Mutex<Snapshot>>) -> (String, String, Vec<(String, String, bool)>) {
    match shared.lock().ok() {
        Some(snap) => (
            snap.cpu_total.map(|v| format!("{:.1}%", v)).unwrap_or_else(|| "—".to_string()),
            snap.mem_percent.map(|v| format!("{:.1}%", v)).unwrap_or_else(|| "—".to_string()),
            snap.plans.iter().map(|p| (p.guid.clone(), p.name.clone(), p.active)).collect(),
        ),
        None => ("—".to_string(), "—".to_string(), Vec::new()),
    }
}

fn plan_menu_label(name: &str, active: bool) -> String {
    if active {
        format!("● {}", name)
    } else {
        format!("   {}", name)
    }
}

unsafe fn show_menu(hwnd: Hwnd) {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return;
    }
    // Live telemetry from the worker snapshot (the same numbers as the diagnostics page).
    let (cpu_txt, mem_txt, plans) = match SHARED.get() {
        Some(s) => menu_data(&s.shared),
        None => ("—".to_string(), "—".to_string(), Vec::new()),
    };
    let cpu_line = wide(&format!("{}  {}", crate::i18n::tr("CPU 总负载"), cpu_txt).replace('&', "&&"));
    let mem_line = wide(&format!("{}  {}", crate::i18n::tr("内存占用"), mem_txt).replace('&', "&&"));
    AppendMenuW(menu, MF_STRING | MF_DISABLED, 0, cpu_line.as_ptr());
    AppendMenuW(menu, MF_STRING | MF_DISABLED, 0, mem_line.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    // Quick power-plan switching: one submenu entry per plan, the active one is checked.
    let sub = CreatePopupMenu();
    let base_id: u32 = 1000;
    for (i, (_, name, active)) in plans.iter().enumerate() {
        let label = plan_menu_label(name, *active);
        let flags = if *active { MF_STRING | MF_GRAYED } else { MF_STRING };
        let item = wide(&label.replace('&', "&&"));
        AppendMenuW(sub, flags, (base_id + i as u32) as usize, item.as_ptr());
    }
    if plans.is_empty() {
        AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, wide("—").as_ptr());
    }
    let plans_cap = wide(&crate::i18n::tr("电源计划").replace('&', "&&"));
    AppendMenuW(menu, MF_POPUP, sub as usize, plans_cap.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    let actions = footer_actions();
    let open = wide(&crate::i18n::tr(actions[0].1).replace('&', "&&"));
    let quit = wide(&crate::i18n::tr(actions[1].1).replace('&', "&&"));
    AppendMenuW(menu, MF_STRING, actions[0].0 as usize, open.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(menu, MF_STRING, actions[1].0 as usize, quit.as_ptr());
    SetMenuDefaultItem(menu, actions[0].0 as u32, 0);
    let mut pt = Point::default();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    match cmd {
        ID_OPEN => show_window(),
        ID_QUIT => send_cmd(Cmd::QuitAndRestore),
        c if c >= base_id as i32 && (c as usize) < base_id as usize + plans.len() => {
            let idx = c as usize - base_id as usize;
            if let Some((guid, _, active)) = plans.get(idx) {
                if !*active {
                    send_cmd(Cmd::SetPowerPlan(guid.clone()));
                }
            }
        }
        _ => {}
    }
}

/// Menu command ids. Scheduling is always active (rules stay enabled until deleted),
/// so the former "start / pause scheduling" item is intentionally gone.
const ID_OPEN: i32 = 1;
const ID_QUIT: i32 = 3;

/// Footer actions shown after the power-plan submenu, in order: (command id, zh label).
fn footer_actions() -> [(i32, &'static str); 2] {
    [(ID_OPEN, "打开主窗口"), (ID_QUIT, "退出并恢复")]
}

extern "system" fn wndproc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        if msg == WM_TRAY {
            match lp as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_window(),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            return 0;
        }
        let taskbar = TASKBAR_CREATED.load(Ordering::Relaxed);
        if taskbar != 0 && msg == taskbar {
            // Explorer restarted: register the icon again.
            if ICON_ON.load(Ordering::SeqCst) {
                add_icon(hwnd);
            }
            return 0;
        }
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

fn tray_thread(show_event: isize, show_icon: bool) {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide(TRAY_CLASS);
        let title = wide(TRAY_TITLE);
        let wc = WndClassExW {
            cbSize: std::mem::size_of::<WndClassExW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc);
        let taskbar_name = wide("TaskbarCreated");
        TASKBAR_CREATED.store(RegisterWindowMessageW(taskbar_name.as_ptr()), Ordering::Relaxed);
        let hwnd = CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, 0, 0, hinst, std::ptr::null_mut());
        if hwnd == 0 {
            return;
        }
        HWND.store(hwnd, Ordering::SeqCst);
        if show_icon {
            add_icon(hwnd);
        }
        let mut msg: Msg = std::mem::zeroed();
        loop {
            let r = MsgWaitForMultipleObjects(1, &show_event, 0, INFINITE, QS_ALLINPUT);
            if r == WAIT_OBJECT_0 {
                ResetEvent(show_event);
                show_window();
            } else if r == WAIT_OBJECT_0 + 1 {
                while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            } else if r == WAIT_FAILED {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;
    use crate::engine::PowerPlan;

    #[test]
    fn tray_menu_shows_cpu_memory_and_power_plans() {
        let shared = Arc::new(Mutex::new(Snapshot::empty()));
        let (cpu, mem, plans) = menu_data(&shared);
        assert_eq!(cpu, "—");
        assert_eq!(mem, "—");
        assert!(plans.is_empty());
        {
            let mut snap = shared.lock().unwrap();
            snap.cpu_total = Some(35.2);
            snap.mem_percent = Some(59.0);
            snap.plans = vec![
                PowerPlan { guid: "381b4222-f694-41f0-9685-ff5bb260df2e".into(), name: "平衡".into(), active: false },
                PowerPlan { guid: "1a90178b-aefa-49ba-8e4a-089b7d3f83e8".into(), name: "YGY（Intel）".into(), active: true },
                PowerPlan { guid: "97e1cc2c-cf2c-4f17-b56b-0a537bd7d333".into(), name: "YGY（AMD）".into(), active: false },
            ];
        }
        let (cpu, mem, plans) = menu_data(&shared);
        assert_eq!(cpu, "35.2%");
        assert_eq!(mem, "59.0%");
        assert_eq!(plans.len(), 3);
        assert!(plans[1].2 && !plans[0].2 && !plans[2].2);
        assert_eq!(plan_menu_label(&plans[1].1, true), "● YGY（Intel）");
        assert_eq!(plan_menu_label(&plans[0].1, false), "   平衡");
        assert_eq!(plans[2].0, "97e1cc2c-cf2c-4f17-b56b-0a537bd7d333");
    }

    #[test]
    fn tray_footer_has_no_scheduling_toggle() {
        let actions = footer_actions();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0], (ID_OPEN, "打开主窗口"));
        assert_eq!(actions[1], (ID_QUIT, "退出并恢复"));
        assert!(actions.iter().all(|(_, label)| !label.contains("调度") && !label.contains("暂停")));
        // ids used by the menu handler are unique and never collide with the plan range
        assert!(actions.iter().all(|(id, _)| *id < 1000));
    }
}
