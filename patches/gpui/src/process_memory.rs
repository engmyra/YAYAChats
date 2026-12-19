//! natizap: process memory helpers for the app's picture cache.
//!
//! The app workspace forbids unsafe code, so the two Windows calls
//! it needs live here, behind safe functions, in the patched GPUI
//! copy that already builds with its own lints. No new dependency:
//! the calls are plain kernel32 functions declared directly.

/// Hands freed heap pages back to Windows and trims the working
/// set, so the process number falls after heavy work instead of
/// holding its high-water mark. No-op off Windows (jemalloc there
/// already decays freed memory back within a second).
#[cfg(target_os = "windows")]
pub fn trim_process_memory() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessHeap() -> isize;
        fn HeapCompact(heap: isize, flags: u32) -> usize;
        fn SetProcessWorkingSetSize(process: isize, min: usize, max: usize) -> i32;
    }
    // SAFETY: plain kernel32 calls on this process; -1/-1 asks
    // Windows to trim the working set to what is in use.
    unsafe {
        HeapCompact(GetProcessHeap(), 0);
        SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Hands freed heap pages back to the system. No-op off Windows.
#[cfg(not(target_os = "windows"))]
pub fn trim_process_memory() {}

/// This process's private and working-set megabytes. (0, 0) off
/// Windows, or when Windows refuses the reading.
#[cfg(target_os = "windows")]
pub fn process_memory_mb() -> (usize, usize) {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working: usize,
        working: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut counters = Counters {
        cb: u32::try_from(std::mem::size_of::<Counters>()).unwrap_or(0),
        ..Counters::default()
    };
    // SAFETY: counters is a live, correctly sized struct.
    let ok =
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, counters.cb) };
    if ok == 0 {
        return (0, 0);
    }
    (counters.private >> 20, counters.working >> 20)
}

/// This process's private and working-set megabytes. (0, 0) off
/// Windows.
#[cfg(not(target_os = "windows"))]
pub fn process_memory_mb() -> (usize, usize) {
    (0, 0)
}
