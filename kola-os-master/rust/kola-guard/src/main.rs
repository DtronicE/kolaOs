//! kola-guard: keeps a low-RAM Kola OS session usable.
//!
//!   kola-guard status [--long]     one-line memory summary (used by the panel)
//!   kola-guard [run] [options]     watch memory; warn, then close one browser
//!                                  tab (or the cheapest safe process) before
//!                                  the machine starts swap-thrashing
mod policy;
mod procs;

use std::path::PathBuf;
use std::process::exit;
use std::time::{Duration, Instant};

use kola_common::args::Args;
use kola_common::mem::{read_psi_some_avg10, MemInfo};
use kola_common::notify::{notify, Urgency};
use kola_common::sys;
use policy::{Action, Level, Thresholds, Tracker};

const USAGE: &str = "\
kola-guard - memory guardian for Kola OS

usage:
  kola-guard status [--long]
  kola-guard [run] [--once] [--dry-run] [--interval MS]
             [--low-mb N] [--crit-mb N] [--min-victim-mb N]
             [--simulate-avail-mb N] [--proc-root DIR]

  status               print 'RAM 43%' ('!' = low, '!!' = critical)
  --once               evaluate once and exit (acts immediately, no debounce)
  --dry-run            report what would be closed, close nothing
  --simulate-avail-mb  pretend N MB are available (testing)
";

fn die(msg: &str) -> ! {
    eprintln!("kola-guard: {}", msg);
    exit(2);
}

fn status(long: bool) -> ! {
    let m = match MemInfo::read() {
        Ok(m) => m,
        Err(e) => {
            println!("RAM ?");
            eprintln!("kola-guard: {}", e);
            exit(1);
        }
    };
    let th = Thresholds::for_total(m.total_kb);
    let lvl = th.classify(m.available_kb, m.swap_free_percent(), false, Level::Ok);
    let mark = match lvl {
        Level::Ok => "",
        Level::Low => " !",
        Level::Critical => " !!",
    };
    if long {
        let pressure = read_psi_some_avg10().map_or("n/a".to_string(), |p| format!("{:.1}%", p));
        println!(
            "RAM used {} of {} MB, {} MB available; swap {}/{} MB used; stall {}{}",
            (m.total_kb - m.available_kb) / 1024,
            m.total_kb / 1024,
            m.available_kb / 1024,
            (m.swap_total_kb - m.swap_free_kb) / 1024,
            m.swap_total_kb / 1024,
            pressure,
            mark
        );
    } else {
        println!("RAM {}%{}", m.used_percent(), mark);
    }
    exit(0)
}

struct Config {
    once: bool,
    dry_run: bool,
    interval: Duration,
    low_mb: Option<u64>,
    crit_mb: Option<u64>,
    min_victim_kb: u64,
    simulate_avail_kb: Option<u64>,
    proc_root: PathBuf,
}

fn sample(cfg: &Config) -> Result<MemInfo, String> {
    let mut m = MemInfo::read().map_err(|e| e.to_string())?;
    if let Some(a) = cfg.simulate_avail_kb {
        m.available_kb = a.min(m.total_kb);
        m.swap_total_kb = 0; // simulation: no swap to hide behind
        m.swap_free_kb = 0;
    }
    Ok(m)
}

fn reclaim(cfg: &Config) {
    let procs = procs::scan(&cfg.proc_root);
    let me = sys::pid();
    match procs::pick_victim(&procs, sys::uid(), me, cfg.min_victim_kb) {
        None => {
            if !cfg.dry_run {
                notify(
                    "Memory is full. Please close some windows.",
                    "Kumbukumbu imejaa. Tafadhali funga baadhi ya madirisha.",
                    Urgency::Critical,
                );
            }
            println!("kola-guard: critical, but no safe process to close");
        }
        Some((v, class)) => {
            println!(
                "kola-guard: closing pid {} ({}, {} MB anon, {:?}){}",
                v.pid,
                v.name,
                v.anon_kb / 1024,
                class,
                if cfg.dry_run { " [dry-run]" } else { "" }
            );
            if cfg.dry_run {
                return;
            }
            let out = procs::terminate(&cfg.proc_root, v, Duration::from_secs(3));
            println!("kola-guard: result {:?}", out);
            if matches!(out, procs::Outcome::Terminated | procs::Outcome::Killed) {
                if class == procs::Class::Tab {
                    notify(
                        "Memory was almost full: one browser tab was closed. Reload it when ready.",
                        "Kumbukumbu ilikaribia kujaa: ukurasa mmoja wa kivinjari umefungwa. Uufungue tena ukiwa tayari.",
                        Urgency::Critical,
                    );
                } else {
                    notify(
                        &format!("Memory was almost full: '{}' was closed.", v.name),
                        &format!("Kumbukumbu ilikaribia kujaa: '{}' imefungwa.", v.name),
                        Urgency::Critical,
                    );
                }
            }
        }
    }
}

fn run(cfg: Config) -> ! {
    if sys::uid() == 0 && !cfg.dry_run {
        die("refusing to run as root (it would treat system services as candidates); run as the desktop user");
    }
    let mut tracker = Tracker::new(if cfg.once { 1 } else { 3 }, Duration::from_secs(10));
    let mut level = Level::Ok;
    loop {
        let m = match sample(&cfg) {
            Ok(m) => m,
            Err(e) => die(&format!("cannot read memory state: {}", e)),
        };
        let th = match Thresholds::for_total(m.total_kb).with_overrides(cfg.low_mb, cfg.crit_mb) {
            Ok(t) => t,
            Err(e) => die(&e),
        };
        let thrashing = read_psi_some_avg10().map_or(false, |p| p >= 40.0);
        level = th.classify(m.available_kb, m.swap_free_percent(), thrashing, level);

        if cfg.once {
            println!(
                "kola-guard: {} MB available of {} MB -> {:?}",
                m.available_kb / 1024,
                m.total_kb / 1024,
                level
            );
        }

        match tracker.observe(level, Instant::now()) {
            Action::None => {}
            Action::Warn => {
                if !cfg.dry_run {
                    notify(
                        "Memory is getting low. Close windows you do not need.",
                        "Kumbukumbu inaelekea kuisha. Funga madirisha usiyoyahitaji.",
                        Urgency::Normal,
                    );
                }
            }
            Action::Kill => reclaim(&cfg),
        }

        if cfg.once {
            exit(0);
        }
        std::thread::sleep(if level == Level::Ok {
            cfg.interval
        } else {
            cfg.interval / 2
        });
    }
}

fn main() {
    let args = match Args::parse(
        std::env::args().skip(1),
        &["once", "dry-run", "long", "help"],
        &[
            "interval",
            "low-mb",
            "crit-mb",
            "min-victim-mb",
            "simulate-avail-mb",
            "proc-root",
        ],
    ) {
        Ok(a) => a,
        Err(e) => {
            eprint!("kola-guard: {}\n\n{}", e, USAGE);
            exit(2);
        }
    };
    if args.flag("help") {
        print!("{}", USAGE);
        exit(0);
    }
    let cmd = args.positional.first().map(|s| s.as_str()).unwrap_or("run");
    match cmd {
        "status" => status(args.flag("long")),
        "run" => {
            let num = |name: &str| args.opt_u64(name).unwrap_or_else(|e| die(&e));
            run(Config {
                once: args.flag("once"),
                dry_run: args.flag("dry-run"),
                interval: Duration::from_millis(num("interval").unwrap_or(2000).max(200)),
                low_mb: num("low-mb"),
                crit_mb: num("crit-mb"),
                min_victim_kb: num("min-victim-mb").unwrap_or(30) * 1024,
                simulate_avail_kb: num("simulate-avail-mb").map(|v| v * 1024),
                proc_root: PathBuf::from(args.opt("proc-root").unwrap_or("/proc")),
            })
        }
        other => {
            eprint!("kola-guard: unknown command '{}'\n\n{}", other, USAGE);
            exit(2);
        }
    }
}
