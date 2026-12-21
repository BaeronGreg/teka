//! Debug builds: `TEKA_TRACE=<file>` — what start-up is made of: time since the process was created and the
//! private memory at every step.

/// Record a step. Release builds do nothing.
pub fn step(name: &str) {
    #[cfg(debug_assertions)]
    write(name);
    #[cfg(not(debug_assertions))]
    let _ = name;
}

#[cfg(debug_assertions)]
fn write(name: &str) {
    use std::io::Write;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetProcessTimes, GetThreadTimes};
    static FILE: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    let Some(f) = FILE.get_or_init(|| std::env::var_os("TEKA_TRACE").map(Into::into)) else { return };
    let n = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    unsafe {
        let mut t: [FILETIME; 8] = std::mem::zeroed();
        let [a, b, c, d, e, g, h, now] = &mut t;
        GetProcessTimes(GetCurrentProcess(), a, b, c, d);
        GetSystemTimePreciseAsFileTime(now);
        GetThreadTimes(GetCurrentThread(), e, g, h, b);
        let mut m: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut PROCESS_MEMORY_COUNTERS, std::mem::size_of_val(&m) as u32);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(
                f,
                "{:7.1} ms  thread {:6.0} ms  process {:6.0} ms  {:6.1} MB  {name}",
                (n(*now) - n(*a)) as f64 / 1e4,
                (n(*h) + n(*b)) as f64 / 1e4,
                (n(*c) + n(*d)) as f64 / 1e4,
                m.PrivateUsage as f64 / 1048576.0
            );
        }
    }
}
