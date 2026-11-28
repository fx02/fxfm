//! Help → Statistics: memory and CPU time of fxfm and of the WebKit processes it uses, plus
//! the search index and the background operations.
//!
//! fxfm is more than one process: the window's pages run in WebKit's own processes (web
//! content, GPU, networking). On macOS they are XPC services whose parent is launchd; they are
//! the WebKit processes with fxfm's "responsible" process (as Activity Monitor groups them).
//! On Linux they are fxfm's child processes. Memory is the physical footprint on macOS (the
//! figure Activity Monitor shows) and the resident set on Linux. CPU is the total CPU time; the
//! window turns two samples into a percentage.

use crate::state::AppState;
use serde::Serialize;
use std::sync::OnceLock;
use std::time::Instant;

/// When fxfm started (set in `main`).
pub static STARTED: OnceLock<Instant> = OnceLock::new();

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcStat {
    /// "fxfm", "Web Content", "GPU", "Networking" or the process name.
    pub label: String,
    pub pid: i32,
    /// Bytes.
    pub memory: u64,
    /// Total CPU time so far, in nanoseconds.
    pub cpu_ns: u64,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub procs: Vec<ProcStat>,
    pub uptime_secs: u64,
    pub index_entries: u64,
    /// Size of `index/index.bin` (0 without an index).
    pub index_bytes: u64,
    pub jobs: usize,
    pub cores: usize,
}

#[tauri::command]
pub async fn app_stats(state: tauri::State<'_, AppState>) -> Result<Stats, String> {
    let entries = state.search.status().entries;
    let dir = state
        .data
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .dir
        .clone();
    let jobs = state.jobs.count();
    let procs = tauri::async_runtime::spawn_blocking(native::processes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Stats {
        procs,
        uptime_secs: STARTED.get().map_or(0, |t| t.elapsed().as_secs()),
        index_entries: entries,
        index_bytes: std::fs::metadata(dir.join("index/index.bin")).map_or(0, |m| m.len()),
        jobs,
        cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
    })
}

/// A readable label for a WebKit helper's process name (macOS bundle ids, Linux `comm` names
/// cut at 15 bytes), else the name itself.
fn label_of(name: &str) -> String {
    let n = name.to_lowercase();
    if n.contains("webcontent") || n.contains("webprocess") || n.contains("webproces") {
        "Web Content".into()
    } else if n.contains("gpu") {
        "GPU".into()
    } else if n.contains("network") {
        "Networking".into()
    } else {
        name.to_string()
    }
}

/// `(ppid, utime + stime in clock ticks, comm)` of a `/proc/<pid>/stat` line. The name is in
/// parentheses and may hold spaces or parentheses itself, so the fields are read after the
/// last ")".
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_stat(line: &str) -> Option<(i32, u64, String)> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    let comm = line.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = line.get(close + 1..)?.split_whitespace().collect();
    // rest[0] = state, [1] = ppid, … [11] = utime, [12] = stime.
    let ppid = rest.get(1)?.parse().ok()?;
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    Some((ppid, utime + stime, comm))
}

/// Resident set size in bytes from `/proc/<pid>/status` (`VmRSS:   123 kB`).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_vm_rss(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

#[cfg(target_os = "macos")]
mod native {
    use super::{label_of, ProcStat};
    use std::ffi::c_void;

    type Responsible = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;

    /// `responsibility_get_pid_responsible_for_pid` (libSystem, what Activity Monitor uses to
    /// group helper processes), looked up at run time: without it only fxfm itself is listed.
    fn responsible() -> Option<Responsible> {
        let name = c"responsibility_get_pid_responsible_for_pid";
        // SAFETY: a lookup in the already loaded images.
        let f = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        // SAFETY: the symbol has this C signature.
        (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, Responsible>(f) })
    }

    /// Physical footprint, CPU time (ns) and start time (Mach units) of `pid`. (libc marks the
    /// Mach timebase API deprecated in favour of the `mach2` crate; one call does not warrant
    /// a dependency.)
    #[allow(deprecated)]
    fn usage(pid: i32) -> Option<(u64, u64, u64)> {
        // SAFETY: a zeroed out-struct of the flavor asked for.
        let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
        let r = unsafe {
            libc::proc_pid_rusage(
                pid,
                libc::RUSAGE_INFO_V2,
                &mut info as *mut _ as *mut libc::rusage_info_t,
            )
        };
        if r != 0 {
            return None;
        }
        // The times are in Mach absolute time units (not ns on Apple silicon).
        let mut tb = libc::mach_timebase_info { numer: 1, denom: 1 };
        // SAFETY: an out-struct for the timebase.
        unsafe { libc::mach_timebase_info(&mut tb) };
        let ticks = info.ri_user_time + info.ri_system_time;
        let ns = (ticks as u128 * tb.numer as u128 / tb.denom.max(1) as u128) as u64;
        Some((info.ri_phys_footprint, ns, info.ri_proc_start_abstime))
    }

    fn name_of(pid: i32) -> String {
        let mut buf = [0u8; 256];
        // SAFETY: the buffer and its length.
        let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
        String::from_utf8_lossy(&buf[..n.max(0) as usize]).into_owned()
    }

    pub fn processes() -> Vec<ProcStat> {
        // SAFETY: getpid cannot fail.
        let me = unsafe { libc::getpid() };
        let mut out = Vec::new();
        let Some((memory, cpu_ns, my_start)) = usage(me) else {
            return out;
        };
        out.push(ProcStat {
            label: "fxfm".into(),
            pid: me,
            memory,
            cpu_ns,
        });
        let Some(resp) = responsible() else {
            return out;
        };
        // Started from Finder fxfm is responsible for itself; started from a terminal the
        // terminal is, for fxfm and its helpers alike. Then only WebKit helpers started after
        // fxfm count (other apps started from that terminal have their own).
        // SAFETY: plain call with our pid.
        let owner = unsafe { resp(me) };
        // SAFETY: a null buffer asks for the count.
        let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if n <= 0 {
            return out;
        }
        let mut pids = vec![0 as libc::pid_t; n as usize + 64];
        // SAFETY: the buffer and its size in bytes.
        let got = unsafe {
            libc::proc_listallpids(
                pids.as_mut_ptr() as *mut c_void,
                (pids.len() * std::mem::size_of::<libc::pid_t>()) as i32,
            )
        };
        for &pid in pids.iter().take(got.max(0) as usize) {
            // SAFETY: plain call with a pid.
            if pid <= 0 || pid == me || unsafe { resp(pid) } != owner {
                continue;
            }
            let name = name_of(pid);
            if !name.starts_with("com.apple.WebKit") {
                continue;
            }
            let Some((memory, cpu_ns, start)) = usage(pid) else {
                continue;
            };
            if owner != me && start < my_start {
                continue;
            }
            out.push(ProcStat {
                label: label_of(&name),
                pid,
                memory,
                cpu_ns,
            });
        }
        out
    }
}

#[cfg(target_os = "linux")]
mod native {
    use super::{label_of, parse_proc_stat, parse_vm_rss, ProcStat};

    fn stat_of(pid: i32, tick_ns: u64) -> Option<(i32, ProcStat)> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (ppid, ticks, comm) = parse_proc_stat(&stat)?;
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        Some((
            ppid,
            ProcStat {
                label: label_of(&comm),
                pid,
                memory: parse_vm_rss(&status).unwrap_or(0),
                cpu_ns: ticks * tick_ns,
            },
        ))
    }

    pub fn processes() -> Vec<ProcStat> {
        // SAFETY: getpid and sysconf cannot fail in a harmful way.
        let (me, hz) = unsafe { (libc::getpid(), libc::sysconf(libc::_SC_CLK_TCK)) };
        let tick_ns = 1_000_000_000 / hz.max(1) as u64;
        let mut out = Vec::new();
        if let Some((_, mut p)) = stat_of(me, tick_ns) {
            p.label = "fxfm".into();
            out.push(p);
        }
        let Ok(rd) = std::fs::read_dir("/proc") else {
            return out;
        };
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else {
                continue;
            };
            if pid == me {
                continue;
            }
            if let Some((ppid, p)) = stat_of(pid, tick_ns) {
                if ppid == me {
                    out.push(p);
                }
            }
        }
        out
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod native {
    pub fn processes() -> Vec<super::ProcStat> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_stat_lines_with_odd_names() {
        let line = "4321 (WebKitWebProces) S 1234 4321 4321 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 9 0 1 2 3";
        assert_eq!(
            parse_proc_stat(line),
            Some((1234, 300, "WebKitWebProces".into()))
        );
        let odd = "77 (a (b) c) R 1 77 77 0 -1 0 0 0 0 0 7 3 0 0 20 0 1 0 1 2 3";
        assert_eq!(parse_proc_stat(odd), Some((1, 10, "a (b) c".into())));
        assert_eq!(parse_proc_stat("garbage"), None);
        assert_eq!(
            parse_vm_rss("Name:\tx\nVmRSS:\t  2048 kB\n"),
            Some(2048 * 1024)
        );
        assert_eq!(parse_vm_rss("Name:\tx\n"), None);
    }

    #[test]
    fn webkit_helpers_get_readable_labels() {
        assert_eq!(label_of("com.apple.WebKit.WebContent"), "Web Content");
        assert_eq!(label_of("com.apple.WebKit.GPU"), "GPU");
        assert_eq!(label_of("com.apple.WebKit.Networking"), "Networking");
        assert_eq!(label_of("WebKitWebProces"), "Web Content");
        assert_eq!(label_of("WebKitNetworkPr"), "Networking");
        assert_eq!(label_of("other"), "other");
    }

    /// This test process itself is always measured.
    #[test]
    fn this_process_has_memory() {
        let procs = native::processes();
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let me = procs.first().expect("own process");
            assert_eq!(me.label, "fxfm");
            assert!(me.memory > 0);
        }
    }
}
