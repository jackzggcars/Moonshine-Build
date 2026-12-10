//! Each thread's processor time over the frame line's window, logged with
//! it: which threads are busy all the time (a thread at 100% holds the
//! frame back however many processors idle), the title's named by where
//! they started in its image, ours by their names. One snapshot of the
//! process's threads every report; `MOONSHINE_THREAD_TIMES=0` turns it off.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// The title's main image's base ([`set_image_base`]; 0: not known).
static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);

/// Where the title's main image is mapped, so its threads read as their
/// start's offset in it.
pub fn set_image_base(base: usize) {
    IMAGE_BASE.store(base, Relaxed);
}

/// The last snapshot: when, and each thread's processor time (µs).
struct Seen {
    at: Instant,
    times: HashMap<u32, u64>,
}

static LAST: Mutex<Option<Seen>> = Mutex::new(None);

/// Each thread's label, made once.
static LABELS: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("MOONSHINE_THREAD_TIMES")
            .map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
            .unwrap_or(true)
    })
}

/// The report's line: the threads that used the most processor time since
/// the last one, each as a share of one processor.
pub(crate) fn line() {
    if !on() {
        return;
    }
    let now = Instant::now();
    let threads = snapshot();
    if threads.is_empty() {
        return;
    }
    let prev = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        last.replace(Seen { at: now, times: threads.iter().copied().collect() })
    };
    let Some(prev) = prev else { return };
    let wall = now.duration_since(prev.at).as_micros() as u64;
    if wall < 100_000 {
        return;
    }
    let mut busy: Vec<(u32, u64)> = threads
        .iter()
        .map(|&(t, us)| (t, us.saturating_sub(prev.times.get(&t).copied().unwrap_or(0))))
        .filter(|&(_, us)| us > 0)
        .collect();
    busy.sort_unstable_by_key(|&(_, us)| std::cmp::Reverse(us));
    let all: u64 = busy.iter().map(|&(_, us)| us).sum();
    let mut labels = LABELS.lock().unwrap_or_else(|e| e.into_inner());
    let labels = labels.get_or_insert_with(HashMap::new);
    let shown: Vec<String> = busy
        .iter()
        .take(14)
        .map(|&(t, us)| {
            let label = labels.entry(t).or_insert_with(|| label(t));
            format!("{label} [{t}] {:.0}%", us as f64 * 100.0 / wall as f64)
        })
        .collect();
    tracing::info!(
        "processor time by thread over {:.1} s (MOONSHINE_THREAD_TIMES=0: off): {:.2} processors' worth in all, {} threads; the busiest, as a share of one processor: {}",
        wall as f64 / 1e6,
        all as f64 / wall as f64,
        busy.len(),
        shown.join(", ")
    );
}

/// `MOONSHINE_LOWER_DRIVER_COMPILER`: the graphics driver's own shader
/// compiler threads (the runtime's "D3D Background Thread"s, NVIDIA's
/// compiler pool) run below normal priority once the title plays, so on a
/// processor of six cores they take less of it from the title's threads
/// and ours. Off by default: a thread of ours that makes a pipeline waits
/// for them inside the driver, and a busy title can keep them from running
/// (from VODKA by skuza, GPL-3.0, where it is opt-in for that reason).
/// 0: not read yet, 1 off, 2 on.
static LOWER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Whether the driver's compiler threads are to run below normal ([`LOWER`]).
pub fn lower_driver_compiler_on() -> bool {
    match LOWER.load(Relaxed) {
        0 => {
            let on = std::env::var("MOONSHINE_LOWER_DRIVER_COMPILER")
                .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"));
            let _ = LOWER.compare_exchange(0, if on { 2 } else { 1 }, Relaxed, Relaxed);
            LOWER.load(Relaxed) == 2
        }
        v => v == 2,
    }
}

/// Turns [`LOWER`] on or off (the menu); it takes effect at the next report.
pub fn set_lower_driver_compiler(on: bool) {
    LOWER.store(if on { 2 } else { 1 }, Relaxed);
}

/// The driver threads set below normal ([`driver_compilers`]).
static LOWERED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Whether a thread of this name is the runtime's background compiler.
fn is_compiler_name(name: &str) -> bool {
    name.starts_with("D3D Background Thread")
}

/// Which of the threads (`(id, name, start module, start address)`) are
/// the driver's compilers: named so, started in NVIDIA's compiler, or three
/// or more started at one place in NVIDIA's driver (its worker pool).
fn compilers(threads: &[(u32, String, String, usize)]) -> Vec<u32> {
    let mut out = Vec::new();
    let mut pools: HashMap<usize, Vec<u32>> = HashMap::new();
    for (t, name, module, start) in threads {
        if is_compiler_name(name) || module.eq_ignore_ascii_case("nvgpucomp64.dll") {
            out.push(*t);
        } else if module.eq_ignore_ascii_case("nvwgf2umx.dll") {
            pools.entry(*start).or_default().push(*t);
        }
    }
    for (_, pool) in pools {
        if pool.len() >= 3 {
            out.extend(pool);
        }
    }
    out.sort_unstable();
    out
}

/// Sets the driver's compiler threads below normal while [`LOWER`] is on
/// and the title plays (not held at its menu while pipelines are made,
/// where they have the processor to themselves), and back otherwise. Run
/// with each report.
pub(crate) fn driver_compilers() {
    use windows_sys::Win32::System::Threading::{THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL};
    let want = lower_driver_compiler_on() && !crate::pipeline::holding_input();
    let mut lowered = LOWERED.lock().unwrap_or_else(|e| e.into_inner());
    if !want {
        if !lowered.is_empty() {
            let n = lowered.len();
            for t in lowered.drain(..) {
                set_priority(t, THREAD_PRIORITY_NORMAL);
            }
            tracing::info!(threads = n, "driver compiler threads: back to normal priority");
        }
        return;
    }
    let threads: Vec<(u32, String, String, usize)> = snapshot()
        .into_iter()
        .map(|(t, _)| {
            let name = crate::stall::name_of(t);
            let start = if is_compiler_name(&name) { None } else { start_address(t) };
            let module = start.and_then(module_of).unwrap_or_default();
            (t, name, module, start.unwrap_or(0))
        })
        .collect();
    let found = compilers(&threads);
    let before = lowered.len();
    lowered.retain(|t| threads.iter().any(|(u, ..)| u == t));
    let mut newly = 0;
    for t in found {
        if !lowered.contains(&t) && set_priority(t, THREAD_PRIORITY_BELOW_NORMAL) {
            lowered.push(t);
            newly += 1;
        }
    }
    if newly > 0 || lowered.len() != before {
        tracing::info!(
            threads = lowered.len(),
            "driver compiler threads: below normal priority while the title plays (MOONSHINE_LOWER_DRIVER_COMPILER)"
        );
    }
}

/// Sets another thread's priority; whether it was set.
fn set_priority(thread: u32, priority: i32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenThread, SetThreadPriority, THREAD_SET_LIMITED_INFORMATION};
    // SAFETY: a handle opened and closed here.
    unsafe {
        let handle = OpenThread(THREAD_SET_LIMITED_INFORMATION, 0, thread);
        if handle.is_null() {
            return false;
        }
        let ok = SetThreadPriority(handle, priority) != 0;
        CloseHandle(handle);
        ok
    }
}

/// Each thread of this process and its processor time (kernel and user),
/// in µs.
fn snapshot() -> Vec<(u32, u64)> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcessId, GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
    };
    let mut out = Vec::new();
    // SAFETY: a snapshot handle and thread handles opened and closed here;
    // out structures of ours.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return out;
        }
        let me = GetCurrentProcessId();
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(snap, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == me {
                let handle = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, entry.th32ThreadID);
                if !handle.is_null() {
                    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
                    let (mut made, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
                    if GetThreadTimes(handle, &mut made, &mut ended, &mut kernel, &mut user) != 0 {
                        out.push((entry.th32ThreadID, micros(kernel) + micros(user)));
                    }
                    CloseHandle(handle);
                }
            }
            more = Thread32Next(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    out
}

fn micros(t: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) / 10
}

/// A thread's name where it has one, else where it started: an offset in
/// the title's image (`title+0x…`), a module's name, or the address.
fn label(thread: u32) -> String {
    let name = crate::stall::name_of(thread);
    if !name.is_empty() {
        return name;
    }
    let Some(start) = start_address(thread) else {
        return "?".to_owned();
    };
    let base = IMAGE_BASE.load(Relaxed);
    if base != 0 && start >= base && start - base < 0x1_0000_0000 && module_of(start).is_none_or(|m| m.is_empty()) {
        return format!("title+{:#x}", start - base);
    }
    match module_of(start) {
        Some(m) if !m.is_empty() => format!("{m}!{start:#x}"),
        _ => format!("{start:#x}"),
    }
}

/// The thread's start address (`ThreadQuerySetWin32StartAddress`).
fn start_address(thread: u32) -> Option<usize> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{OpenThread, THREAD_QUERY_INFORMATION};
    type Query = unsafe extern "system" fn(*mut core::ffi::c_void, u32, *mut core::ffi::c_void, u32, *mut u32) -> i32;
    static QUERY: std::sync::OnceLock<Option<Query>> = std::sync::OnceLock::new();
    let query = *QUERY.get_or_init(|| {
        let ntdll: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        // SAFETY: NUL-terminated names; ntdll stays loaded.
        unsafe {
            let module = GetModuleHandleW(ntdll.as_ptr());
            if module.is_null() {
                return None;
            }
            GetProcAddress(module, c"NtQueryInformationThread".as_ptr().cast())
                .map(|p| std::mem::transmute::<unsafe extern "system" fn() -> isize, Query>(p))
        }
    });
    let query = query?;
    // SAFETY: a handle opened and closed here; the out value is ours.
    unsafe {
        let handle = OpenThread(THREAD_QUERY_INFORMATION, 0, thread);
        if handle.is_null() {
            return None;
        }
        let mut start: usize = 0;
        // 9: ThreadQuerySetWin32StartAddress.
        let status = query(handle, 9, (&raw mut start).cast(), std::mem::size_of::<usize>() as u32, std::ptr::null_mut());
        CloseHandle(handle);
        (status >= 0 && start != 0).then_some(start)
    }
}

/// The file name of the module holding `at` (without its folder), if any.
fn module_of(at: usize) -> Option<String> {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    // SAFETY: an address looked up, a module handle not counted, a buffer
    // of ours.
    unsafe {
        let mut module = std::ptr::null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            at as *const u16,
            &mut module,
        ) == 0
        {
            return None;
        }
        let mut path = [0u16; 260];
        let n = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
        let path = String::from_utf16_lossy(&path[..n]);
        Some(path.rsplit(['\\', '/']).next().unwrap_or("").to_owned())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_thread_is_in_the_snapshot_with_its_time_and_a_label() {
        let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
        let began = std::time::Instant::now();
        let mut x = 0u64;
        while began.elapsed() < std::time::Duration::from_millis(60) {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        let threads = super::snapshot();
        let mine = threads.iter().find(|&&(t, _)| t == me).expect("this thread listed");
        assert!(mine.1 > 0, "some processor time counted");
        assert!(!super::label(me).is_empty());
        // A line before any snapshot only keeps it; the second may log.
        super::line();
        super::line();
    }
    #[test]
    fn driver_compilers_are_found_by_name_module_or_pool() {
        let t = |id: u32, name: &str, module: &str, start: usize| (id, name.to_owned(), module.to_owned(), start);
        let threads = vec![
            t(1, "D3D Background Thread 0", "", 0),
            t(2, "", "nvgpucomp64.dll", 0x10),
            t(3, "", "nvwgf2umx.dll", 0x20),
            t(4, "", "nvwgf2umx.dll", 0x20),
            t(5, "", "NVWGF2UMX.DLL", 0x20),
            t(6, "", "nvwgf2umx.dll", 0x30),
            t(7, "moonshine-pipelines-0", "", 0),
            t(8, "", "ntdll.dll", 0x20),
        ];
        assert_eq!(super::compilers(&threads), vec![1, 2, 3, 4, 5]);
    }
}
