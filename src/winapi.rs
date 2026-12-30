//! Thin, dependency-free Win32 bindings used by the scheduler.
#![allow(dead_code, non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;

pub type Handle = *mut c_void;
pub type Bool = i32;
pub type Dword = u32;

pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const PROCESS_SET_INFORMATION: u32 = 0x0200;
pub const PROCESS_SET_LIMITED_INFORMATION: u32 = 0x2000;
pub const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub const ERROR_NO_MORE_FILES: u32 = 18;
pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
pub const PROCESS_MEMORY_PRIORITY: i32 = 0;
pub const PROCESS_POWER_THROTTLING: i32 = 4;
pub const PROCESS_IO_PRIORITY: u32 = 33;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FileTime {
    pub low: u32,
    pub high: u32,
}
impl FileTime {
    pub fn value(&self) -> u64 {
        ((self.high as u64) << 32) | self.low as u64
    }
}

#[repr(C)]
pub struct ProcessEntry32W {
    pub size: u32,
    pub usage: u32,
    pub pid: u32,
    pub heap: usize,
    pub module: u32,
    pub threads: u32,
    pub parent: u32,
    pub pri: i32,
    pub flags: u32,
    pub exe: [u16; 260],
}

#[repr(C)]
#[derive(Default)]
pub struct MemoryStatusEx {
    pub length: u32,
    pub memory_load: u32,
    pub total_phys: u64,
    pub avail_phys: u64,
    pub total_page: u64,
    pub avail_page: u64,
    pub total_virtual: u64,
    pub avail_virtual: u64,
    pub avail_ext: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct ProcessMemoryCounters {
    pub cb: u32,
    pub page_faults: u32,
    pub peak_working_set: usize,
    pub working_set: usize,
    pub quota_peak_paged: usize,
    pub quota_paged: usize,
    pub quota_peak_nonpaged: usize,
    pub quota_nonpaged: usize,
    pub pagefile: usize,
    pub peak_pagefile: usize,
    pub private_usage: usize,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct PowerThrottlingState {
    pub version: u32,
    pub control: u32,
    pub state: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SystemTime {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub ms: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProcessorPerf {
    pub idle: i64,
    pub kernel: i64,
    pub user: i64,
    pub dpc: i64,
    pub interrupt: i64,
    pub interrupt_count: u32,
    pub _pad: u32,
}

#[repr(C)]
pub struct Luid {
    pub low: u32,
    pub high: i32,
}

#[repr(C)]
pub struct TokenPrivileges {
    pub count: u32,
    pub luid: Luid,
    pub attributes: u32,
}

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    pub fn Process32FirstW(h: Handle, entry: *mut ProcessEntry32W) -> Bool;
    pub fn Process32NextW(h: Handle, entry: *mut ProcessEntry32W) -> Bool;
    pub fn OpenProcess(access: u32, inherit: Bool, pid: u32) -> Handle;
    pub fn CloseHandle(h: Handle) -> Bool;
    pub fn QueryFullProcessImageNameW(h: Handle, flags: u32, buf: *mut u16, size: *mut u32) -> Bool;
    pub fn GetProcessTimes(h: Handle, creation: *mut FileTime, exit: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> Bool;
    pub fn GetPriorityClass(h: Handle) -> u32;
    pub fn SetPriorityClass(h: Handle, class: u32) -> Bool;
    pub fn GetProcessAffinityMask(h: Handle, process: *mut usize, system: *mut usize) -> Bool;
    pub fn SetProcessAffinityMask(h: Handle, mask: usize) -> Bool;
    pub fn GetSystemCpuSetInformation(info: *mut c_void, len: u32, returned: *mut u32, process: Handle, flags: u32) -> Bool;
    pub fn GetProcessDefaultCpuSets(h: Handle, sets: *mut u32, count: u32, required: *mut u32) -> Bool;
    pub fn SetProcessDefaultCpuSets(h: Handle, sets: *const u32, count: u32) -> Bool;
    pub fn GetProcessInformation(h: Handle, class: i32, info: *mut c_void, len: u32) -> Bool;
    pub fn SetProcessInformation(h: Handle, class: i32, info: *const c_void, len: u32) -> Bool;
    pub fn GetCurrentProcess() -> Handle;
    pub fn GetCurrentProcessId() -> u32;
    pub fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> Bool;
    pub fn GetWindowsDirectoryW(buf: *mut u16, len: u32) -> u32;
    pub fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> Bool;
    pub fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> Bool;
    pub fn K32GetProcessMemoryInfo(h: Handle, counters: *mut ProcessMemoryCounters, cb: u32) -> Bool;
    pub fn GetLastError() -> u32;
    pub fn MultiByteToWideChar(cp: u32, flags: u32, src: *const u8, src_len: i32, dst: *mut u16, dst_len: i32) -> i32;
    pub fn GetTickCount64() -> u64;
    pub fn SetThreadExecutionState(flags: u32) -> u32;
}

#[link(name = "comdlg32")]
extern "system" {
    pub fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> Bool;
}

#[repr(C)]
pub struct OpenFileNameW {
    pub l_struct_size: u32,
    pub hwnd_owner: *mut c_void,
    pub h_instance: *mut c_void,
    pub lpstr_filter: *const u16,
    pub lpstr_file: *mut u16,
    pub n_max_file: u32,
    pub lpstr_file_title: *mut u16,
    pub n_max_file_title: u32,
    pub lpstr_initial_dir: *const u16,
    pub lpstr_title: *const u16,
    pub flags: u32,
    pub n_file_offset: u16,
    pub n_file_extension: u16,
    pub lpstr_def_ext: *const u16,
    pub l_cust_data: usize,
    pub lpfn_hook: *mut c_void,
    pub lp_template_name: *const u16,
    pub pv_reserved: *mut c_void,
    pub dw_reserved: u32,
    pub flags_ex: u32,
}

/// Native "open file" dialog. `filter` is a list of (label, pattern) pairs.
pub fn pick_file(title: impl AsRef<str>, filter: &[(impl AsRef<str>, impl AsRef<str>)], def_ext: Option<&str>) -> Option<String> {
    let mut filter_utf16: Vec<u16> = Vec::new();
    for (label, pattern) in filter {
        filter_utf16.extend(label.as_ref().encode_utf16());
        filter_utf16.push(0);
        filter_utf16.extend(pattern.as_ref().encode_utf16());
        filter_utf16.push(0);
    }
    filter_utf16.push(0);
    let wtitle = wide(title.as_ref());
    let wext = def_ext.map(wide);
    let mut file_buf = vec![0u16; 32768];
    let mut title_buf = vec![0u16; 1024];
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: std::ptr::null_mut(),
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter_utf16.as_ptr(),
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: title_buf.as_mut_ptr(),
        n_max_file_title: title_buf.len() as u32,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: wtitle.as_ptr(),
        flags: 0x0000_1000 | 0x0000_0800 | 0x0000_0008 | 0x0008_0000,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: wext.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null_mut(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        None
    } else {
        Some(from_wide(&file_buf))
    }
}

/// Keep the system / display awake while `mode` is "system" or "display".
pub fn set_awake(mode: &str) {
    let flags = match mode {
        "system" => 0x8000_0001u32,
        "display" => 0x8000_0003u32,
        _ => 0x8000_0000u32,
    };
    unsafe {
        SetThreadExecutionState(flags);
    }
}

#[link(name = "user32")]
extern "system" {
    pub fn GetForegroundWindow() -> *mut c_void;
    pub fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
    pub fn SystemParametersInfoW(action: u32, param: u32, data: *mut c_void, win_ini: u32) -> Bool;
    pub fn GetLocalTime(st: *mut SystemTime);
}

#[link(name = "shell32")]
extern "system" {
    pub fn IsUserAnAdmin() -> Bool;
    pub fn ShellExecuteW(hwnd: *mut c_void, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
}

#[link(name = "advapi32")]
extern "system" {
    pub fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> Bool;
    pub fn LookupPrivilegeValueW(system: *const u16, name: *const u16, luid: *mut Luid) -> Bool;
    pub fn AdjustTokenPrivileges(token: Handle, disable_all: Bool, new_state: *const c_void, len: u32, prev: *mut c_void, ret_len: *mut u32) -> Bool;
}

#[link(name = "ntdll")]
extern "system" {
    pub fn NtQueryInformationProcess(h: Handle, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
    pub fn NtSetInformationProcess(h: Handle, class: u32, info: *const c_void, len: u32) -> i32;
    pub fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

pub struct OwnedHandle(pub Handle);

impl OwnedHandle {
    pub fn raw(&self) -> Handle {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn open_process(pid: u32, access: u32) -> Result<OwnedHandle, u32> {
    let h = unsafe { OpenProcess(access, 0, pid) };
    if h.is_null() {
        Err(unsafe { GetLastError() })
    } else {
        Ok(OwnedHandle(h))
    }
}

pub fn snapshot_pids() -> Vec<(u32, String, u32)> {
    let mut rows = Vec::new();
    unsafe {
        let snap = OwnedHandle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
        if snap.raw().is_null() || snap.raw() == INVALID_HANDLE_VALUE {
            return rows;
        }
        let mut entry: ProcessEntry32W = std::mem::zeroed();
        entry.size = std::mem::size_of::<ProcessEntry32W>() as u32;
        if Process32FirstW(snap.raw(), &mut entry) == 0 {
            return rows;
        }
        loop {
            if entry.pid > 4 {
                rows.push((entry.pid, from_wide(&entry.exe), entry.threads));
            }
            if Process32NextW(snap.raw(), &mut entry) == 0 {
                break;
            }
        }
    }
    rows
}

pub fn process_session(pid: u32) -> u32 {
    let mut s: u32 = 0;
    unsafe {
        ProcessIdToSessionId(pid, &mut s);
    }
    s
}

pub fn own_session() -> u32 {
    process_session(unsafe { GetCurrentProcessId() })
}

pub fn windows_root() -> String {
    let mut buf = [0u16; 520];
    let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    let s = from_wide(&buf[..n as usize]);
    format!("{}\\", s.to_lowercase())
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

pub fn foreground_pid() -> u32 {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid: u32 = 0;
        if !hwnd.is_null() {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            GetCurrentProcessId()
        } else {
            pid
        }
    }
}

pub fn local_hms() -> String {
    let mut st = SystemTime::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    format!("{:02}:{:02}:{:02}", st.hour, st.minute, st.second)
}

pub fn local_time_text() -> String {
    let mut st = SystemTime::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        st.year, st.month, st.day, st.hour, st.minute, st.second
    )
}

pub fn decode_oem(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    unsafe {
        let need = MultiByteToWideChar(1, 0, bytes.as_ptr(), bytes.len() as i32, std::ptr::null_mut(), 0);
        if need <= 0 {
            return String::from_utf8_lossy(bytes).to_string();
        }
        let mut buf = vec![0u16; need as usize];
        let n = MultiByteToWideChar(1, 0, bytes.as_ptr(), bytes.len() as i32, buf.as_mut_ptr(), need);
        if n <= 0 {
            return String::from_utf8_lossy(bytes).to_string();
        }
        buf.truncate(n as usize);
        String::from_utf16_lossy(&buf)
    }
}

pub fn shell_open(uri: &str) -> bool {
    let op = wide("open");
    let file = wide(uri);
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
    r > 32
}

// ---------------- process details ----------------

#[derive(Clone)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub birth: u64,
}

pub fn basename(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

pub fn process_info(pid: u32) -> Result<ProcessInfo, String> {
    let h = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).map_err(|e| (if crate::i18n::en() { format!("OpenProcess({pid}) failed: {e}") } else { format!("OpenProcess({pid}) 失败：{e}") }))?;
    let mut buf = vec![0u16; 32768];
    let mut size = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(h.raw(), 0, buf.as_mut_ptr(), &mut size) };
    if ok == 0 {
        return Err((if crate::i18n::en() { format!("Cannot read the path of process {pid}") } else { format!("无法读取进程 {pid} 的路径") }));
    }
    let path = from_wide(&buf[..size as usize]);
    let mut creation = FileTime::default();
    let mut exit = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    let ok = unsafe { GetProcessTimes(h.raw(), &mut creation, &mut exit, &mut kernel, &mut user) };
    if ok == 0 {
        return Err((if crate::i18n::en() { format!("Cannot read the creation time of process {pid}") } else { format!("无法读取进程 {pid} 的创建时间") }));
    }
    Ok(ProcessInfo { pid, name: basename(&path), path, birth: creation.value() })
}

pub fn cpu_time_of(pid: u32) -> Option<u64> {
    let h = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut creation = FileTime::default();
    let mut exit = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    let ok = unsafe { GetProcessTimes(h.raw(), &mut creation, &mut exit, &mut kernel, &mut user) };
    if ok == 0 {
        return None;
    }
    Some(kernel.value().wrapping_add(user.value()))
}

pub fn working_set_of(pid: u32) -> (u64, u64) {
    let Ok(h) = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        return (0, 0);
    };
    let mut counters = ProcessMemoryCounters::default();
    counters.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(h.raw(), &mut counters, counters.cb) };
    if ok == 0 {
        return (0, 0);
    }
    (counters.working_set as u64, counters.private_usage as u64)
}

pub fn system_times() -> (u64, u64, u64) {
    let mut idle = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    unsafe {
        GetSystemTimes(&mut idle, &mut kernel, &mut user);
    }
    (idle.value(), kernel.value(), user.value())
}

pub fn memory_status() -> (f32, f64, f64) {
    let mut st = MemoryStatusEx::default();
    st.length = std::mem::size_of::<MemoryStatusEx>() as u32;
    let ok = unsafe { GlobalMemoryStatusEx(&mut st) };
    if ok == 0 {
        return (0.0, 0.0, 0.0);
    }
    let used = st.total_phys.saturating_sub(st.avail_phys) as f64 / 1_048_576.0;
    (st.memory_load as f32, used, st.total_phys as f64 / 1_048_576.0)
}

// ---------------- CPU topology ----------------

#[derive(Clone, Debug, Default)]
pub struct CpuCore {
    pub id: u32,
    pub group: u8,
    pub logical: u8,
    pub core: u8,
    pub cache: u8,
    pub efficiency: u8,
    pub flags: u8,
}

impl CpuCore {
    pub fn token(&self) -> String {
        format!("G{}:{}", self.group, self.logical)
    }
    pub fn cache_token(&self) -> String {
        format!("G{}:L{}", self.group, self.cache)
    }
    pub fn available(&self) -> bool {
        !((self.flags & 8) != 0 || ((self.flags & 2) != 0 && (self.flags & 4) == 0))
    }
}

pub fn query_topology() -> Result<Vec<CpuCore>, String> {
    unsafe {
        let mut required: u32 = 0;
        let ok = GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut required, std::ptr::null_mut(), 0);
        if ok == 0 && GetLastError() != ERROR_INSUFFICIENT_BUFFER {
            return Err(crate::i18n::tr("当前系统未提供 CPU Sets 接口").to_string());
        }
        if required == 0 || required > 16 * 1024 * 1024 {
            return Err(crate::i18n::tr("CPU Sets 缓冲区尺寸不合理").to_string());
        }
        for _ in 0..3 {
            let mut buf = vec![0u8; required as usize];
            let mut returned = required;
            let ok = GetSystemCpuSetInformation(buf.as_mut_ptr() as *mut c_void, required, &mut returned, std::ptr::null_mut(), 0);
            if ok != 0 {
                let raw = &buf[..(returned as usize).min(buf.len())];
                let mut rows = Vec::new();
                let mut offset = 0usize;
                while offset + 8 <= raw.len() {
                    let size = u32::from_le_bytes([raw[offset], raw[offset + 1], raw[offset + 2], raw[offset + 3]]) as usize;
                    let kind = u32::from_le_bytes([raw[offset + 4], raw[offset + 5], raw[offset + 6], raw[offset + 7]]);
                    if size < 8 || offset + size > raw.len() {
                        break;
                    }
                    if kind == 0 && size >= 32 {
                        let id = u32::from_le_bytes([raw[offset + 8], raw[offset + 9], raw[offset + 10], raw[offset + 11]]);
                        rows.push(CpuCore {
                            id,
                            group: raw[offset + 12],
                            logical: raw[offset + 14],
                            core: raw[offset + 15],
                            cache: raw[offset + 16],
                            efficiency: raw[offset + 18],
                            flags: raw[offset + 19],
                        });
                    }
                    offset += size;
                }
                rows.sort_by_key(|c| (c.group, c.logical));
                return Ok(rows);
            }
            if GetLastError() != ERROR_INSUFFICIENT_BUFFER {
                return Err(crate::i18n::tr("读取 CPU Sets 失败").to_string());
            }
            required = required.max(returned);
        }
    }
    Err(crate::i18n::tr("CPU 拓扑正在变化，请重新启动调度器").to_string())
}

// ---------------- process field read / write ----------------

#[derive(Clone, Debug, PartialEq)]
pub enum FieldValue {
    Int(i64),
    Ids(Vec<u32>),
}

fn birth_of(h: Handle) -> Result<u64, String> {
    let mut creation = FileTime::default();
    let mut exit = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    let ok = unsafe { GetProcessTimes(h, &mut creation, &mut exit, &mut kernel, &mut user) };
    if ok == 0 {
        return Err(crate::i18n::tr("GetProcessTimes 失败").to_string());
    }
    Ok(creation.value())
}

pub fn read_field(h: Handle, field: &str) -> Result<FieldValue, String> {
    unsafe {
        match field {
            "priority" => Ok(FieldValue::Int(GetPriorityClass(h) as i64)),
            "memory_priority" => {
                let mut value: u32 = 0;
                if GetProcessInformation(h, PROCESS_MEMORY_PRIORITY, &mut value as *mut u32 as *mut c_void, 4) == 0 {
                    return Err(crate::i18n::tr("读取内存优先级失败").to_string());
                }
                Ok(FieldValue::Int(value as i64))
            }
            "io_priority" => {
                let mut value: i32 = 0;
                let mut ret: u32 = 0;
                let status = NtQueryInformationProcess(h, PROCESS_IO_PRIORITY, &mut value as *mut i32 as *mut c_void, 4, &mut ret);
                if status < 0 || !(0..=3).contains(&value) {
                    return Err(if crate::i18n::en() { format!("Failed to read process I/O priority: NTSTATUS 0x{:08X}", status as u32) } else { format!("读取进程 I/O 优先级失败：NTSTATUS 0x{:08X}", status as u32) });
                }
                Ok(FieldValue::Int(value as i64))
            }
            "efficiency" => {
                let mut state = PowerThrottlingState { version: 1, control: 0, state: 0 };
                if GetProcessInformation(h, PROCESS_POWER_THROTTLING, &mut state as *mut PowerThrottlingState as *mut c_void, 12) == 0 {
                    return Err(crate::i18n::tr("读取效率模式失败").to_string());
                }
                if state.control & 1 == 0 {
                    Ok(FieldValue::Int(0))
                } else if state.state & 1 != 0 {
                    Ok(FieldValue::Int(1))
                } else {
                    Ok(FieldValue::Int(2))
                }
            }
            "affinity" => {
                let mut process_mask: usize = 0;
                let mut system_mask: usize = 0;
                if GetProcessAffinityMask(h, &mut process_mask, &mut system_mask) == 0 {
                    return Err(crate::i18n::tr("读取亲和性失败").to_string());
                }
                Ok(FieldValue::Int(process_mask as i64))
            }
            "cpu" => {
                let mut count: u32 = 0;
                if GetProcessDefaultCpuSets(h, std::ptr::null_mut(), 0, &mut count) != 0 {
                    if count == 0 {
                        return Ok(FieldValue::Ids(Vec::new()));
                    }
                    return Err(crate::i18n::tr("CPU Sets 返回数量异常").to_string());
                }
                if GetLastError() != ERROR_INSUFFICIENT_BUFFER {
                    return Err(crate::i18n::tr("系统不支持 CPU Sets").to_string());
                }
                for _ in 0..3 {
                    let capacity = count.max(1);
                    let mut data = vec![0u32; capacity as usize];
                    let mut written = capacity;
                    if GetProcessDefaultCpuSets(h, data.as_mut_ptr(), capacity, &mut written) != 0 {
                        if written > capacity {
                            return Err(crate::i18n::tr("进程 CPU Sets 返回长度无效").to_string());
                        }
                        data.truncate(written as usize);
                        data.sort_unstable();
                        return Ok(FieldValue::Ids(data));
                    }
                    if GetLastError() != ERROR_INSUFFICIENT_BUFFER {
                        return Err(crate::i18n::tr("读取进程 CPU Sets 失败").to_string());
                    }
                    count = written.max(1);
                }
                Err(crate::i18n::tr("进程的 CPU Sets 正在变化").to_string())
            }
            other => Err((if crate::i18n::en() { format!("Unknown field: {other}") } else { format!("未知字段：{other}") })),
        }
    }
}

pub fn write_field(h: Handle, field: &str, value: &FieldValue) -> Result<(), String> {
    unsafe {
        match (field, value) {
            ("priority", FieldValue::Int(v)) => {
                if SetPriorityClass(h, *v as u32) == 0 {
                    return Err(if crate::i18n::en() { format!("SetPriorityClass failed: {}", GetLastError()) } else { format!("SetPriorityClass 失败：{}", GetLastError()) });
                }
                Ok(())
            }
            ("memory_priority", FieldValue::Int(v)) => {
                if !(1..=5).contains(v) {
                    return Err(crate::i18n::tr("不支持此内存优先级").to_string());
                }
                let data = *v as u32;
                if SetProcessInformation(h, PROCESS_MEMORY_PRIORITY, &data as *const u32 as *const c_void, 4) == 0 {
                    return Err(if crate::i18n::en() { format!("Failed to set memory priority: {}", GetLastError()) } else { format!("设置内存优先级失败：{}", GetLastError()) });
                }
                Ok(())
            }
            ("io_priority", FieldValue::Int(v)) => {
                if !(0..=3).contains(v) {
                    return Err(crate::i18n::tr("不支持此 I/O 优先级").to_string());
                }
                if *v == 3 {
                    enable_privilege("SeIncreaseBasePriorityPrivilege");
                }
                let data = *v as i32;
                let status = NtSetInformationProcess(h, PROCESS_IO_PRIORITY, &data as *const i32 as *const c_void, 4);
                if status < 0 {
                    return Err(if crate::i18n::en() { format!("Failed to set process I/O priority: NTSTATUS 0x{:08X}", status as u32) } else { format!("设置进程 I/O 优先级失败：NTSTATUS 0x{:08X}", status as u32) });
                }
                Ok(())
            }
            ("efficiency", FieldValue::Int(v)) => {
                if !(0..=2).contains(v) {
                    return Err(crate::i18n::tr("不支持此效率模式").to_string());
                }
                let mut state = PowerThrottlingState { version: 1, control: 0, state: 0 };
                if GetProcessInformation(h, PROCESS_POWER_THROTTLING, &mut state as *mut PowerThrottlingState as *mut c_void, 12) == 0 {
                    state = PowerThrottlingState { version: 1, control: 0, state: 0 };
                }
                state.version = 1;
                if *v == 0 {
                    state.control &= !1;
                    state.state &= !1;
                } else {
                    state.control |= 1;
                    if *v == 1 {
                        state.state |= 1;
                    } else {
                        state.state &= !1;
                    }
                }
                if SetProcessInformation(h, PROCESS_POWER_THROTTLING, &state as *const PowerThrottlingState as *const c_void, 12) == 0 {
                    return Err(if crate::i18n::en() { format!("Failed to set efficiency mode: {}", GetLastError()) } else { format!("设置效率模式失败：{}", GetLastError()) });
                }
                Ok(())
            }
            ("affinity", FieldValue::Int(v)) => {
                if *v <= 0 {
                    return Err(crate::i18n::tr("亲和性掩码必须至少包含一个 CPU").to_string());
                }
                if SetProcessAffinityMask(h, *v as usize) == 0 {
                    return Err(if crate::i18n::en() { format!("SetProcessAffinityMask failed: {}", GetLastError()) } else { format!("SetProcessAffinityMask 失败：{}", GetLastError()) });
                }
                Ok(())
            }
            ("cpu", FieldValue::Ids(ids)) => {
                let ok = if ids.is_empty() {
                    SetProcessDefaultCpuSets(h, std::ptr::null(), 0)
                } else {
                    SetProcessDefaultCpuSets(h, ids.as_ptr(), ids.len() as u32)
                };
                if ok == 0 {
                    return Err(if crate::i18n::en() { format!("Failed to set CPU Sets: {}", GetLastError()) } else { format!("设置 CPU Sets 失败：{}", GetLastError()) });
                }
                Ok(())
            }
            _ => Err(crate::i18n::tr("字段与取值类型不匹配").to_string()),
        }
    }
}

/// Read a field from the exact process instance (PID + creation time).
pub fn read_current(pid: u32, birth: u64, field: &str) -> Result<FieldValue, String> {
    let h = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).map_err(|e| (if crate::i18n::en() { format!("OpenProcess({pid}) failed: {e}") } else { format!("OpenProcess({pid}) 失败：{e}") }))?;
    if birth_of(h.raw())? != birth {
        return Err(crate::i18n::tr("进程已退出或 PID 已被复用").to_string());
    }
    read_field(h.raw(), field)
}

/// Single-handle snapshot of everything the process table needs.
pub struct QuickInfo {
    pub path: String,
    pub birth: u64,
    pub cpu_time: u64,
    pub working_set: u64,
    pub private: u64,
    pub priority: i64,
    pub efficiency: i64,
}

pub fn quick_info(pid: u32) -> Option<QuickInfo> {
    let h = open_process(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    let mut size: u32 = 2048;
    let mut buf = vec![0u16; size as usize];
    let mut ok = unsafe { QueryFullProcessImageNameW(h.raw(), 0, buf.as_mut_ptr(), &mut size) };
    if ok == 0 {
        size = 32768;
        buf = vec![0u16; size as usize];
        ok = unsafe { QueryFullProcessImageNameW(h.raw(), 0, buf.as_mut_ptr(), &mut size) };
        if ok == 0 {
            return None;
        }
    }
    let path = from_wide(&buf[..size as usize]);
    let mut creation = FileTime::default();
    let mut exit = FileTime::default();
    let mut kernel = FileTime::default();
    let mut user = FileTime::default();
    if unsafe { GetProcessTimes(h.raw(), &mut creation, &mut exit, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let mut counters = ProcessMemoryCounters::default();
    counters.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
    let (ws, private) = if unsafe { K32GetProcessMemoryInfo(h.raw(), &mut counters, counters.cb) } != 0 {
        (counters.working_set as u64, counters.private_usage as u64)
    } else {
        (0, 0)
    };
    let priority = unsafe { GetPriorityClass(h.raw()) } as i64;
    let efficiency = match read_field(h.raw(), "efficiency") {
        Ok(FieldValue::Int(v)) => v,
        _ => 0,
    };
    Some(QuickInfo {
        path,
        birth: creation.value(),
        cpu_time: kernel.value().wrapping_add(user.value()),
        working_set: ws,
        private,
        priority,
        efficiency,
    })
}

/// Atomically replace a field only if it still holds `expected`; returns false when it drifted.
pub fn replace_field(pid: u32, birth: u64, field: &str, expected: &FieldValue, value: &FieldValue) -> Result<bool, String> {
    let access = PROCESS_QUERY_LIMITED_INFORMATION
        | match field {
            "priority" | "memory_priority" | "io_priority" | "efficiency" => PROCESS_SET_INFORMATION,
            _ => PROCESS_SET_LIMITED_INFORMATION,
        };
    let h = open_process(pid, access).map_err(|e| (if crate::i18n::en() { format!("OpenProcess({pid}) failed: {e}") } else { format!("OpenProcess({pid}) 失败：{e}") }))?;
    if birth_of(h.raw())? != birth {
        return Err(crate::i18n::tr("进程已退出或 PID 已被复用").to_string());
    }
    let current = read_field(h.raw(), field)?;
    if &current != expected {
        return Ok(false);
    }
    write_field(h.raw(), field, value)?;
    Ok(true)
}

pub fn enable_privilege(name: &str) -> bool {
    unsafe {
        let mut token: Handle = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), 0x0020 | 0x0008, &mut token) == 0 {
            return false;
        }
        let token = OwnedHandle(token);
        let mut luid = Luid { low: 0, high: 0 };
        let wname = wide(name);
        if LookupPrivilegeValueW(std::ptr::null(), wname.as_ptr(), &mut luid) == 0 {
            return false;
        }
        let tp = TokenPrivileges { count: 1, luid, attributes: 2 };
        if AdjustTokenPrivileges(token.raw(), 0, &tp as *const TokenPrivileges as *const c_void, 0, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
            return false;
        }
        GetLastError() == 0
    }
}

// ---------------- interrupt / DPC counters ----------------

pub fn query_processor_perf() -> Vec<ProcessorPerf> {
    let mut buf = vec![0u8; 48 * 512];
    let mut returned: u32 = 0;
    let status = unsafe { NtQuerySystemInformation(8, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut returned) };
    if status < 0 {
        return Vec::new();
    }
    let count = (returned as usize) / 48;
    let mut rows = Vec::with_capacity(count);
    for i in 0..count {
        let off = i * 48;
        let r = |o: usize| i64::from_le_bytes(buf[off + o..off + o + 8].try_into().unwrap());
        rows.push(ProcessorPerf {
            idle: r(0),
            kernel: r(8),
            user: r(16),
            dpc: r(24),
            interrupt: r(32),
            interrupt_count: u32::from_le_bytes(buf[off + 40..off + 44].try_into().unwrap()),
            _pad: 0,
        });
    }
    rows
}
