//! Process scanning and victim selection.
//!
//! Design goal: when memory runs out, close the *cheapest thing to lose*.
//! For Kola OS that is one browser tab (a WebKitWebProcess: Epiphany shows
//! "page crashed, reload" and carries on), never the session, never the
//! student's unsaved editor window unless there is truly nothing else.
use std::path::Path;
use std::time::{Duration, Instant};

use kola_common::sys;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub uid: u32,
    /// Anonymous (non-reclaimable) resident memory in kB. File-backed pages
    /// are excluded: killing a process does not make those scarce.
    pub anon_kb: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// Browser tab renderer: cheapest to lose.
    Tab,
    /// Anything else we are allowed to kill.
    Normal,
    /// Holds user work (editor, terminal): last resort.
    Avoid,
}

/// None = protected, never killed.
pub fn classify(name: &str) -> Option<Class> {
    // comm is truncated to 15 chars by the kernel.
    if name.starts_with("WebKitWebProc") {
        return Some(Class::Tab);
    }
    const PROTECTED_EXACT: &[&str] = &[
        "Xorg",
        "X",
        "Xwayland",
        "openbox",
        "tint2",
        "lightdm",
        "nm-applet",
        "volumeicon",
        "dunst",
        "dbus-daemon",
        "dbus-launch",
        "NetworkManager",
        "udisksd",
        "polkitd",
        "wpa_supplicant",
        "login",
        "bash",
        "sh",
        "dash",
        "WebKitNetworkPr",
    ];
    const PROTECTED_PREFIX: &[&str] = &[
        "systemd", "(sd-", "kola-", "gvfs", "at-spi", "lxpolkit", "pulse", "kworker",
    ];
    if PROTECTED_EXACT.contains(&name) || PROTECTED_PREFIX.iter().any(|p| name.starts_with(p)) {
        return None;
    }
    if name == "geany" || name == "lxterminal" {
        return Some(Class::Avoid);
    }
    Some(Class::Normal)
}

/// Parse the text of /proc/<pid>/status.
pub fn parse_status(pid: u32, text: &str) -> Option<Proc> {
    let mut name = None;
    let mut uid = None;
    let mut anon = None;
    let mut rss = None;
    for l in text.lines() {
        if let Some(v) = l.strip_prefix("Name:") {
            name = Some(v.trim().to_string());
        } else if let Some(v) = l.strip_prefix("Uid:") {
            uid = v
                .split_whitespace()
                .next()
                .and_then(|x| x.parse::<u32>().ok());
        } else if let Some(v) = l.strip_prefix("RssAnon:") {
            anon = v
                .split_whitespace()
                .next()
                .and_then(|x| x.parse::<u64>().ok());
        } else if let Some(v) = l.strip_prefix("VmRSS:") {
            rss = v
                .split_whitespace()
                .next()
                .and_then(|x| x.parse::<u64>().ok());
        }
    }
    Some(Proc {
        pid,
        name: name?,
        uid: uid?,
        anon_kb: anon.or(rss).unwrap_or(0),
    })
}

pub fn scan(proc_root: &Path) -> Vec<Proc> {
    let mut out = Vec::new();
    let rd = match std::fs::read_dir(proc_root) {
        Ok(r) => r,
        Err(_) => return out,
    };
    for e in rd.flatten() {
        let pid = match e.file_name().to_string_lossy().parse::<u32>() {
            Ok(p) => p,
            Err(_) => continue,
        };
        if let Ok(t) = std::fs::read_to_string(e.path().join("status")) {
            if let Some(p) = parse_status(pid, &t) {
                out.push(p);
            }
        }
    }
    out
}

/// Choose what to close. Only our own processes, never ourselves, never
/// protected names, and nothing smaller than `min_kb` (killing a 5 MB process
/// would not help). Within a class the biggest anonymous footprint loses.
pub fn pick_victim(
    procs: &[Proc],
    my_uid: u32,
    my_pid: u32,
    min_kb: u64,
) -> Option<(&Proc, Class)> {
    procs
        .iter()
        .filter(|p| p.uid == my_uid && p.pid != my_pid && p.pid != 1 && p.anon_kb >= min_kb)
        .filter_map(|p| classify(&p.name).map(|c| (p, c)))
        .min_by(|a, b| a.1.cmp(&b.1).then(b.0.anon_kb.cmp(&a.0.anon_kb)))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Terminated,
    Killed,
    /// pid vanished or now belongs to a different program (PID reuse).
    Gone,
    Failed,
}

fn current_name(proc_root: &Path, pid: u32) -> Option<String> {
    let t = std::fs::read_to_string(proc_root.join(pid.to_string()).join("status")).ok()?;
    parse_status(pid, &t).map(|p| p.name)
}

/// SIGTERM, wait up to `grace`, then SIGKILL. Re-checks the process name first
/// so a recycled PID is never signalled.
pub fn terminate(proc_root: &Path, victim: &Proc, grace: Duration) -> Outcome {
    if current_name(proc_root, victim.pid).as_deref() != Some(victim.name.as_str()) {
        return Outcome::Gone;
    }
    if !sys::send_signal(victim.pid, sys::SIGTERM) {
        return Outcome::Failed;
    }
    let start = Instant::now();
    while start.elapsed() < grace {
        std::thread::sleep(Duration::from_millis(200));
        if current_name(proc_root, victim.pid).as_deref() != Some(victim.name.as_str()) {
            return Outcome::Terminated;
        }
    }
    if sys::send_signal(victim.pid, sys::SIGKILL) {
        Outcome::Killed
    } else {
        Outcome::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, name: &str, uid: u32, mb: u64) -> Proc {
        Proc {
            pid,
            name: name.into(),
            uid,
            anon_kb: mb * 1024,
        }
    }

    #[test]
    fn parses_status_prefers_anon() {
        let t = "Name:\tWebKitWebProces\nUid:\t1000\t1000\t1000\t1000\nVmRSS:\t  300000 kB\nRssAnon:\t  200000 kB\n";
        let x = parse_status(42, t).unwrap();
        assert_eq!(x.name, "WebKitWebProces");
        assert_eq!(x.uid, 1000);
        assert_eq!(x.anon_kb, 200_000);
        let t2 = "Name:\tfoo\nUid:\t1000\t1000\t1000\t1000\nVmRSS:\t 5000 kB\n";
        assert_eq!(parse_status(1, t2).unwrap().anon_kb, 5000);
        assert!(parse_status(1, "Name:\tx\n").is_none());
    }

    #[test]
    fn tab_beats_bigger_normal_process() {
        let procs = vec![
            p(10, "WebKitWebProces", 1000, 150),
            p(11, "pcmanfm", 1000, 400),
            p(12, "geany", 1000, 900),
        ];
        let (v, c) = pick_victim(&procs, 1000, 1, 30 * 1024).unwrap();
        assert_eq!(v.pid, 10);
        assert_eq!(c, Class::Tab);
    }

    #[test]
    fn biggest_tab_goes_first() {
        let procs = vec![
            p(10, "WebKitWebProces", 1000, 100),
            p(11, "WebKitWebProces", 1000, 300),
        ];
        assert_eq!(pick_victim(&procs, 1000, 1, 0).unwrap().0.pid, 11);
    }

    #[test]
    fn editor_is_last_resort() {
        let procs = vec![p(12, "geany", 1000, 900), p(13, "pcmanfm", 1000, 80)];
        assert_eq!(pick_victim(&procs, 1000, 1, 0).unwrap().0.pid, 13);
        let only_editor = vec![p(12, "geany", 1000, 900)];
        assert_eq!(
            pick_victim(&only_editor, 1000, 1, 0).unwrap().1,
            Class::Avoid
        );
    }

    #[test]
    fn never_touches_protected_foreign_self_or_tiny() {
        let procs = vec![
            p(2, "Xorg", 1000, 500),
            p(3, "openbox", 1000, 500),
            p(4, "kola-guard", 1000, 500),
            p(5, "WebKitNetworkPr", 1000, 500),
            p(6, "chrome", 0, 900),      // root's
            p(7, "tiny", 1000, 5),       // below min
            p(1, "init-ish", 1000, 900), // pid 1
            p(99, "mine", 1000, 900),    // ourselves
        ];
        assert!(pick_victim(&procs, 1000, 99, 30 * 1024).is_none());
    }
}
