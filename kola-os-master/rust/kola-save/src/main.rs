//! kola-save: keep student work safe on a Kola OS session that lives in RAM.
//!
//!   kola-save sync --create    first time: start saving to the plugged-in stick
//!   kola-save sync             save now
//!   kola-save restore          bring files from the stick back (never overwrites)
//!   kola-save watch            run in the background; auto-save every 30 s to
//!                              sticks that already have a Kola-Work folder
//!   kola-save status           show what is detected
mod engine;
mod stick;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::exit;
use std::time::Duration;

use engine::{mirror, Options, Report};
use kola_common::args::Args;
use kola_common::mem::MemInfo;
use kola_common::mounts::{read_mounts, removable_candidates};
use kola_common::notify::{notify, Urgency};
use kola_common::sys;
use stick::{ensure_id, ownership, read_id, read_owner, write_owner, Ownership, Stick};

const USAGE: &str = "\
kola-save - save student work to a USB stick

usage:
  kola-save sync [--create] [--notify]
  kola-save restore [--notify]
  kola-save watch [--interval SECS]
  kola-save status
options (all commands):
  --source DIR    folder to protect            (default ~/Documents)
  --mounts FILE   mount table to read          (default /proc/mounts)
  --state DIR     per-session state            (default ~/.local/state/kola-save)
  --dry-run       show what would happen, change nothing
";

struct Config {
    source: PathBuf,
    mounts: PathBuf,
    state: PathBuf,
    dry_run: bool,
    notify: bool,
}

enum Outcome {
    NotEnabled,
    Conflict,
    Synced(Report),
}

fn die(msg: &str) -> ! {
    eprintln!("kola-save: {}", msg);
    exit(2);
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/home/kola".into()))
}

fn sticks(cfg: &Config) -> Vec<Stick> {
    match read_mounts(&cfg.mounts) {
        Ok(all) => removable_candidates(&all)
            .into_iter()
            .map(Stick::from_mount)
            .collect(),
        Err(e) => {
            eprintln!("kola-save: cannot read {}: {}", cfg.mounts.display(), e);
            Vec::new()
        }
    }
}

fn say(cfg: &Config, en: &str, sw: &str, u: Urgency) {
    if cfg.notify && !cfg.dry_run {
        notify(en, sw, u);
    } else {
        println!("{}", en);
    }
}

fn sync_stick(cfg: &Config, s: &Stick, create: bool) -> Result<Outcome, String> {
    let work = s.work_dir();
    if !work.is_dir() && !create {
        return Ok(Outcome::NotEnabled);
    }
    let id = if cfg.dry_run {
        read_id(&work).unwrap_or_else(|| "dry-run".to_string())
    } else {
        ensure_id(&work).map_err(|e| format!("{}: {}", work.display(), e))?
    };
    match ownership(read_owner(&cfg.state).as_deref(), &id) {
        Ownership::Conflict => return Ok(Outcome::Conflict),
        Ownership::Claim if !cfg.dry_run => {
            write_owner(&cfg.state, &id).map_err(|e| format!("session state: {}", e))?;
        }
        _ => {}
    }
    if !cfg.dry_run {
        let _ = std::fs::create_dir_all(&cfg.source);
    }
    let rep = mirror(
        &cfg.source,
        &work,
        &Options {
            overwrite: true,
            dry_run: cfg.dry_run,
            max_bytes: None,
        },
    );
    if !cfg.dry_run {
        sys::sync_all();
    }
    Ok(Outcome::Synced(rep))
}

fn restore_stick(cfg: &Config, s: &Stick) -> Result<Report, String> {
    let work = s.work_dir();
    let id = read_id(&work).ok_or_else(|| "this stick has no Kola-Work id".to_string())?;
    if ownership(read_owner(&cfg.state).as_deref(), &id) == Ownership::Conflict {
        return Err("another student's work is already in this session".into());
    }
    // The home folder lives in RAM: never restore more than a quarter of what is free.
    let budget = MemInfo::read()
        .map(|m| m.available_kb * 1024 / 4)
        .unwrap_or(64 * 1024 * 1024);
    if !cfg.dry_run {
        let _ = std::fs::create_dir_all(&cfg.source);
        write_owner(&cfg.state, &id).map_err(|e| format!("session state: {}", e))?;
    }
    Ok(mirror(
        &work,
        &cfg.source,
        &Options {
            overwrite: false,
            dry_run: cfg.dry_run,
            max_bytes: Some(budget),
        },
    ))
}

fn summary(r: &Report) -> String {
    format!(
        "{} copied, {} unchanged, {} failed, {} KB",
        r.copied,
        r.skipped,
        r.failed,
        r.bytes / 1024
    )
}

fn report_result(cfg: &Config, label: &str, r: &Report) {
    for e in &r.errors {
        eprintln!("kola-save: {}", e);
    }
    if r.failed > 0 {
        say(
            cfg,
            &format!(
                "{} file(s) could not be saved to {}. Is the stick full?",
                r.failed, label
            ),
            &format!(
                "Faili {} hazikuhifadhiwa kwenye {}. Je, USB imejaa?",
                r.failed, label
            ),
            Urgency::Critical,
        );
    } else {
        say(
            cfg,
            &format!(
                "Your work is saved to {} ({} files updated).",
                label, r.copied
            ),
            &format!(
                "Kazi yako imehifadhiwa kwenye {} (faili {} zimesasishwa).",
                label, r.copied
            ),
            Urgency::Normal,
        );
    }
}

fn cmd_sync(cfg: &Config, create: bool) -> ! {
    let all = sticks(cfg);
    if all.is_empty() {
        say(
            cfg,
            "No USB stick found. Plug one in and open it once in the file manager.",
            "Hakuna USB iliyopatikana. Chomeka USB kisha ifungue kwenye kidhibiti faili.",
            Urgency::Critical,
        );
        exit(1);
    }
    let enabled: Vec<&Stick> = all.iter().filter(|s| s.has_work_dir()).collect();
    let targets: Vec<&Stick> = if !enabled.is_empty() {
        enabled
    } else if create && all.len() == 1 {
        vec![&all[0]]
    } else if create {
        say(
            cfg,
            "More than one USB stick is plugged in. Remove the ones you do not want to save to.",
            "USB zaidi ya moja zimechomekwa. Ondoa zile usizotaka kuhifadhi.",
            Urgency::Critical,
        );
        exit(1);
    } else {
        say(
            cfg,
            "Saving is not set up yet. Use 'Save my work to USB' from the desktop menu.",
            "Uhifadhi haujaanzishwa. Tumia 'Hifadhi kazi yangu kwenye USB' kwenye menyu ya eneo-kazi.",
            Urgency::Normal,
        );
        exit(1);
    };
    let mut code = 0;
    for s in targets {
        match sync_stick(cfg, s, create) {
            Ok(Outcome::Synced(r)) => {
                println!("{}: {}", s.label, summary(&r));
                report_result(cfg, &s.label, &r);
                if r.failed > 0 {
                    code = 1;
                }
            }
            Ok(Outcome::Conflict) => {
                conflict_notice(cfg);
                code = 1;
            }
            Ok(Outcome::NotEnabled) => {}
            Err(e) => {
                eprintln!("kola-save: {}", e);
                code = 1;
            }
        }
    }
    exit(code)
}

fn conflict_notice(cfg: &Config) {
    say(
        cfg,
        "Another student's work is in this session. Restart the computer before using a different USB stick.",
        "Kazi ya mwanafunzi mwingine ipo kwenye kikao hiki. Washa upya kompyuta kabla ya kutumia USB nyingine.",
        Urgency::Critical,
    );
}

fn cmd_restore(cfg: &Config) -> ! {
    let all = sticks(cfg);
    let found: Vec<&Stick> = all.iter().filter(|s| s.has_work_dir()).collect();
    if found.len() != 1 {
        eprintln!(
            "kola-save: restore needs exactly one stick with a Kola-Work folder ({} found)",
            found.len()
        );
        exit(1);
    }
    match restore_stick(cfg, found[0]) {
        Ok(r) => {
            println!("{}: {}", found[0].label, summary(&r));
            say(
                cfg,
                &format!("{} file(s) restored from {}.", r.copied, found[0].label),
                &format!("Faili {} zimerudishwa kutoka {}.", r.copied, found[0].label),
                Urgency::Normal,
            );
            exit(if r.failed > 0 { 1 } else { 0 })
        }
        Err(e) => {
            eprintln!("kola-save: {}", e);
            exit(1)
        }
    }
}

fn cmd_status(cfg: &Config) -> ! {
    let all = sticks(cfg);
    println!("source:  {}", cfg.source.display());
    println!(
        "session: {}",
        read_owner(&cfg.state).map_or("no owner yet".to_string(), |o| format!(
            "owned by stick {}",
            &o[..8.min(o.len())]
        ))
    );
    if all.is_empty() {
        println!("no writable USB sticks mounted");
    }
    for s in &all {
        let state = if s.has_work_dir() {
            "saving enabled"
        } else {
            "not set up"
        };
        println!(
            "stick:   {} ({}) - {}",
            s.label,
            s.mountpoint.display(),
            state
        );
    }
    exit(0)
}

#[derive(Default)]
struct Seen {
    hinted: bool,
    started: bool,
    failing: bool,
    conflicted: bool,
}

fn cmd_watch(cfg: &Config, interval: Duration) -> ! {
    let mut seen: HashMap<PathBuf, Seen> = HashMap::new();
    loop {
        let now = sticks(cfg);
        seen.retain(|mp, _| now.iter().any(|s| &s.mountpoint == mp));
        for s in &now {
            let st = seen.entry(s.mountpoint.clone()).or_default();
            if !s.has_work_dir() {
                if !st.hinted {
                    st.hinted = true;
                    say(
                        cfg,
                        "USB stick found. To save your work to it: right-click the desktop, then 'Save my work to USB'.",
                        "USB imepatikana. Kuhifadhi kazi yako: bofya kulia eneo-kazi, kisha 'Hifadhi kazi yangu kwenye USB'.",
                        Urgency::Normal,
                    );
                }
                continue;
            }
            if !st.started {
                st.started = true;
                // Fresh session + returning stick: bring the student's files back first.
                if read_owner(&cfg.state).is_none() {
                    match restore_stick(cfg, s) {
                        Ok(r) if r.copied > 0 => say(
                            cfg,
                            &format!("{} file(s) restored from {}.", r.copied, s.label),
                            &format!("Faili {} zimerudishwa kutoka {}.", r.copied, s.label),
                            Urgency::Normal,
                        ),
                        Ok(_) => {}
                        Err(e) => eprintln!("kola-save: restore: {}", e),
                    }
                }
            }
            match sync_stick(cfg, s, false) {
                Ok(Outcome::Synced(r)) => {
                    if r.copied > 0 {
                        println!("{}: {}", s.label, summary(&r));
                    }
                    if r.failed > 0 && !st.failing {
                        st.failing = true;
                        report_result(cfg, &s.label, &r);
                    } else if r.failed == 0 {
                        st.failing = false;
                    }
                }
                Ok(Outcome::Conflict) => {
                    if !st.conflicted {
                        st.conflicted = true;
                        conflict_notice(cfg);
                    }
                }
                Ok(Outcome::NotEnabled) => {}
                Err(e) => eprintln!("kola-save: {}", e),
            }
        }
        std::thread::sleep(interval);
    }
}

fn main() {
    let args = match Args::parse(
        std::env::args().skip(1),
        &["create", "notify", "dry-run", "help"],
        &["source", "mounts", "state", "interval"],
    ) {
        Ok(a) => a,
        Err(e) => {
            eprint!("kola-save: {}\n\n{}", e, USAGE);
            exit(2);
        }
    };
    if args.flag("help") || args.positional.is_empty() {
        print!("{}", USAGE);
        exit(if args.flag("help") { 0 } else { 2 });
    }
    let cfg = Config {
        source: args
            .opt("source")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join("Documents")),
        mounts: PathBuf::from(args.opt("mounts").unwrap_or("/proc/mounts")),
        state: args
            .opt("state")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".local/state/kola-save")),
        dry_run: args.flag("dry-run"),
        notify: args.flag("notify") || args.positional[0] == "watch",
    };
    match args.positional[0].as_str() {
        "sync" => cmd_sync(&cfg, args.flag("create")),
        "restore" => cmd_restore(&cfg),
        "status" => cmd_status(&cfg),
        "watch" => {
            let secs = args
                .opt_u64("interval")
                .unwrap_or_else(|e| die(&e))
                .unwrap_or(30)
                .max(5);
            cmd_watch(&cfg, Duration::from_secs(secs))
        }
        other => {
            eprint!("kola-save: unknown command '{}'\n\n{}", other, USAGE);
            exit(2);
        }
    }
}
