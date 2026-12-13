//! Tìm khoá giải mã bằng cách quét bộ nhớ tiến trình ứng dụng đang chạy.
//!
//! Khoá SQLCipher được ứng dụng đưa vào câu lệnh `PRAGMA key="..."` khi mở DB, nên nó
//! nằm trong RAM dưới dạng chuỗi. Quét committed memory của tiến trình ứng dụng là cách gọn
//! nhất, không cần phân tích tĩnh binary.
//!
//! Dùng Toolhelp32 để liệt kê tiến trình (không gọi `tasklist` ra tiến trình ngoài,
//! vì môi trường hạn chế quyền có thể chặn CreateProcess).

use std::collections::HashMap;
use std::ffi::c_void;
use crate::brand;
use std::sync::atomic::{AtomicBool, Ordering};

static VISIBILITY_WARNED: AtomicBool = AtomicBool::new(false);

type Handle = *mut c_void;

const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
const PROCESS_VM_READ: u32 = 0x0010;
const MEM_COMMIT: u32 = 0x1000;
const PAGE_GUARD: u32 = 0x100;
const PAGE_NOACCESS: u32 = 0x01;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Mbi {
    base: usize,
    alloc_base: usize,
    alloc_protect: u32,
    _pad1: u32,
    region_size: usize,
    state: u32,
    protect: u32,
    typ: u32,
    _pad2: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

impl Default for ProcessEntry32W {
    fn default() -> Self {
        Self {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; 260],
        }
    }
}

extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn CloseHandle(h: Handle) -> i32;
    fn VirtualQueryEx(h: Handle, addr: usize, mbi: *mut Mbi, len: usize) -> usize;
    fn ReadProcessMemory(
        h: Handle,
        addr: usize,
        buf: *mut c_void,
        size: usize,
        read: *mut usize,
    ) -> i32;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(h: Handle, pe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(h: Handle, pe: *mut ProcessEntry32W) -> i32;
    fn K32EnumProcesses(pids: *mut u32, cb: u32, needed: *mut u32) -> i32;
    fn QueryFullProcessImageNameW(h: Handle, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
}

const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

/// Dưới mức này thì coi là bất thường: một máy Windows bình thường luôn có hơn
/// 100 tiến trình. Thấy ít hơn nghĩa là môi trường đang chạy tool này bị giới
/// hạn tầm nhìn tiến trình (sandbox/job riêng) — kết quả tìm khoá khi đó không
/// đáng tin, vì nhiều tiến trình thật có thể không được quét tới.
const LOW_VISIBILITY_THRESHOLD: usize = 60;

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

extern "system" {
    fn K32GetProcessMemoryInfo(h: Handle, counters: *mut ProcessMemoryCounters, cb: u32) -> i32;
}

/// Working-set hiện tại (RAM đang dùng) của một tiến trình, tính bằng MB.
pub fn process_mem_mb(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut counters = ProcessMemoryCounters::default();
        counters.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
        let ok = K32GetProcessMemoryInfo(h, &mut counters, counters.cb);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        Some((counters.working_set_size / (1024 * 1024)) as u64)
    }
}

fn process_image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Liệt kê PID của mọi tiến trình ứng dụng đang chạy.
///
/// Dùng EnumProcesses (liệt kê toàn hệ thống) rồi lọc theo đường dẫn exe; cách này
/// đáng tin hơn Toolhelp32 (trên máy này Toolhelp chỉ thấy 1/8 tiến trình).
pub fn app_running() -> bool {
    !app_pids().is_empty()
}

/// Mở ứng dụng nếu chưa chạy, để quá trình quét RAM có khoá. Trả về true nếu đã gọi được.
pub fn launch_app() -> bool {
    let a = brand::app();
    let e = brand::exe();
    let mut cands: Vec<String> = vec![
        format!(r"C:\Program Files\{a}\{e}"),
        format!(r"C:\Program Files (x86)\{a}\{e}"),
    ];
    for var in ["LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)"] {
        if let Ok(base) = std::env::var(var) {
            cands.push(format!("{base}\\{a}\\{e}"));
            cands.push(format!("{base}\\Programs\\{a}\\{e}"));
        }
    }
    for p in cands {
        if std::path::Path::new(&p).is_file() {
            if std::process::Command::new(&p).spawn().is_ok() {
                return true;
            }
        }
    }
    false
}

pub fn app_pids() -> Vec<u32> {
    let mut buf = vec![0u32; 8192];
    let mut needed: u32 = 0;
    unsafe {
        K32EnumProcesses(
            buf.as_mut_ptr(),
            (buf.len() * std::mem::size_of::<u32>()) as u32,
            &mut needed,
        );
    }
    let n = (needed as usize / std::mem::size_of::<u32>()).min(buf.len());
    let debug = std::env::var("ZREADER_DEBUG").is_ok();
    let mut named_ok = 0;
    let mut named_fail = 0;
    let mut out = Vec::new();
    for &pid in &buf[..n] {
        if pid == 0 {
            continue;
        }
        match process_image_path(pid) {
            Some(p) => {
                named_ok += 1;
                if p.to_ascii_lowercase().ends_with(&brand::exe().to_ascii_lowercase()) {
                    out.push(pid);
                }
            }
            None => named_fail += 1,
        }
    }
    if debug {
        eprintln!("  EnumProcesses: {n} pid, đọc được tên {named_ok}, không đọc được {named_fail}, khớp {}", out.len());
    }
    if out.is_empty() {
        out = app_pids_toolhelp();
    }
    // EnumProcesses có thể bị lọc trong môi trường hạn chế; tasklist dùng WTS nên
    // thấy đủ tiến trình hơn. Gộp cả hai nguồn.
    for pid in app_pids_tasklist() {
        if !out.contains(&pid) {
            out.push(pid);
        }
    }
    if n < LOW_VISIBILITY_THRESHOLD {
        eprintln!(
            "⚠ chỉ thấy {n} tiến trình trên máy (bình thường >100) — môi trường đang chạy \
             tool này có thể bị giới hạn tầm nhìn tiến trình. Nếu không tìm được khoá, \
             hãy thử chạy lại tool trực tiếp (nhấp đúp exe hoặc mở terminal riêng), \
             không qua trình bao/agent hiện tại."
        );
    }
    out
}

/// Liệt kê PID ứng dụng qua `tasklist` (WTS) — thấy được cả tiến trình mà EnumProcesses bỏ sót.
fn app_pids_tasklist() -> Vec<u32> {
    let mut out = Vec::new();
    let Ok(o) = std::process::Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {}", brand::exe()), "/FO", "CSV", "/NH"])
        .output()
    else {
        return out;
    };
    let text = String::from_utf8_lossy(&o.stdout);
    for line in text.lines() {
        let parts: Vec<&str> = line.split("\",\"").collect();
        if parts.len() >= 2 {
            let pid = parts[1].trim_matches('"').trim();
            if let Ok(n) = pid.parse::<u32>() {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    if std::env::var("ZREADER_DEBUG").is_ok() {
        eprintln!("  tasklist: {} pid ứng dụng", out.len());
    }
    out
}

fn app_pids_toolhelp() -> Vec<u32> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == -1 {
            return out;
        }
        let mut pe = ProcessEntry32W::default();
        let mut ok = Process32FirstW(snap, &mut pe);
        while ok != 0 {
            let name = String::from_utf16_lossy(
                &pe.sz_exe_file
                    .iter()
                    .take_while(|c| **c != 0)
                    .copied()
                    .collect::<Vec<u16>>(),
            );
            if name.eq_ignore_ascii_case(&brand::exe()) {
                out.push(pe.th32_process_id);
            }
            pe.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            ok = Process32NextW(snap, &mut pe);
        }
        CloseHandle(snap);
    }
    out
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    let mut i = from;
    while i + needle.len() <= hay.len() {
        if &hay[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn extract_key(data: &[u8]) -> Option<String> {
    const NEEDLE: &[u8] = b"PRAGMA key=\"";
    let mut i = 0;
    while let Some(pos) = find(data, NEEDLE, i) {
        let start = pos + NEEDLE.len();
        let mut end = start;
        while end < data.len() && end - start < 80 && data[end] != b'"' {
            end += 1;
        }
        if end > start && end < data.len() {
            let cand = &data[start..end];
            if (16..=64).contains(&cand.len()) && cand.iter().all(|b| b.is_ascii_hexdigit()) {
                return Some(String::from_utf8_lossy(cand).to_string());
            }
        }
        i = start;
    }
    None
}

fn scan_pid(pid: u32) -> Option<String> {
    let debug = std::env::var("ZREADER_DEBUG").is_ok();
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if h.is_null() {
            if debug {
                eprintln!("  pid {pid}: OpenProcess thất bại (err {})", std::io::Error::last_os_error());
            }
            return None;
        }
        let mut addr: usize = 0;
        let mut found = None;
        let mut regions = 0u64;
        let mut read_ok = 0u64;
        loop {
            let mut mbi = Mbi::default();
            let n = VirtualQueryEx(h, addr, &mut mbi, std::mem::size_of::<Mbi>());
            if n == 0 {
                break;
            }
            let size = mbi.region_size;
            if mbi.state == MEM_COMMIT
                && mbi.protect != PAGE_NOACCESS
                && (mbi.protect & PAGE_GUARD) == 0
                && size > 0
                && size <= 128 * 1024 * 1024
            {
                let mut buf: Vec<u8> = vec![0u8; size];
                let mut got: usize = 0;
                let ok = ReadProcessMemory(h, mbi.base, buf.as_mut_ptr() as *mut c_void, size, &mut got);
                if ok != 0 && got > 0 {
                    read_ok += 1;
                    if let Some(k) = extract_key(&buf[..got]) {
                        found = Some(k);
                        break;
                    }
                }
                regions += 1;
            }
            let next = mbi.base.wrapping_add(size);
            if next <= addr {
                break;
            }
            addr = next;
        }
        CloseHandle(h);
        if debug {
            eprintln!("  pid {pid}: {regions} vùng, đọc được {read_ok}, key={found:?}");
        }
        found
    }
}

/// Trả về khoá hex nếu tìm được trong bộ nhớ ứng dụng.
pub fn find_key() -> Option<String> {
    for pid in app_pids() {
        if let Some(k) = scan_pid(pid) {
            return Some(k);
        }
    }
    None
}
