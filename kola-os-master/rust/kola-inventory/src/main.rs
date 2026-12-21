//! kola-inventory: hardware report for a school machine, no root needed.
//! Automates the manual checklist in docs/HARDWARE.md (the data that decides
//! whether 32-bit or BIOS support is needed in v0.2).
//!
//!   kola-inventory                text report
//!   kola-inventory --json         machine-readable
//!   kola-inventory --save         write JSON to the plugged-in USB stick
mod collect;

use std::fs;
use std::path::PathBuf;
use std::process::exit;
use std::time::{SystemTime, UNIX_EPOCH};

use collect::{collect, Inventory, PciDev};
use kola_common::args::Args;
use kola_common::json::Value;
use kola_common::mounts::{read_mounts, removable_candidates};

const USAGE: &str = "\
kola-inventory - hardware report (no serial numbers, no MAC addresses)

usage: kola-inventory [--json] [--save] [--out FILE] [--root DIR]
  --json       JSON instead of text
  --save       write JSON to Kola-Inventory/ on the single plugged-in USB stick
  --out FILE   write the report to FILE instead of stdout
  --root DIR   read /proc and /sys below DIR (testing)
";

fn or_unknown(o: &Option<String>) -> &str {
    o.as_deref().unwrap_or("unknown")
}

fn pci_line(d: &PciDev) -> String {
    let name = match (&d.vendor, &d.device) {
        (Some(v), Some(n)) => format!("{} {}", v, n),
        (Some(v), None) => v.clone(),
        _ => "unidentified (install pci.ids)".to_string(),
    };
    format!(
        "{} [{}:{}] driver={}",
        name,
        d.vendor_id,
        d.device_id,
        d.driver.as_deref().unwrap_or("none")
    )
}

fn text(i: &Inventory) -> String {
    let mut o = String::new();
    let mut line = |k: &str, v: String| o.push_str(&format!("{:<14}{}\n", k, v));
    line(
        "Machine:",
        format!("{} {}", or_unknown(&i.vendor), or_unknown(&i.product)),
    );
    line(
        "Firmware:",
        format!(
            "{}{} (BIOS {} {})",
            i.firmware.to_uppercase(),
            i.uefi_bits
                .as_ref()
                .map_or(String::new(), |b| format!(" {}-bit", b)),
            or_unknown(&i.bios_version),
            or_unknown(&i.bios_date)
        ),
    );
    line(
        "Secure Boot:",
        match i.secure_boot {
            Some(true) => "ENABLED (must be turned off for Kola OS)".into(),
            Some(false) => "disabled".into(),
            None => "unknown".into(),
        },
    );
    line(
        "CPU:",
        format!(
            "{} ({} threads, {})",
            or_unknown(&i.cpu.model),
            i.cpu.logical_cpus,
            if i.cpu.is_64bit {
                "64-bit capable"
            } else {
                "32-bit only: Kola OS amd64 will NOT run"
            }
        ),
    );
    line("RAM:", format!("{} MB", i.ram_mb));
    line("Profile:", i.profile.to_string());
    for g in &i.gpus {
        line("GPU:", pci_line(g));
    }
    for d in &i.displays {
        line("Display:", d.clone());
    }
    for n in &i.net_pci {
        line("Network PCI:", pci_line(n));
    }
    for n in &i.net_ifs {
        line(
            "Interface:",
            format!(
                "{} ({}, bus={}, driver={})",
                n.name,
                n.kind,
                n.bus.as_deref().unwrap_or("?"),
                n.driver.as_deref().unwrap_or("none")
            ),
        );
    }
    line("Kernel:", or_unknown(&i.kernel).to_string());
    o
}

fn pci_json(d: &PciDev) -> Value {
    Value::Obj(vec![
        ("address".into(), Value::str(d.address.clone())),
        ("vendor_id".into(), Value::str(d.vendor_id.clone())),
        ("device_id".into(), Value::str(d.device_id.clone())),
        ("vendor".into(), Value::opt_str(&d.vendor)),
        ("device".into(), Value::opt_str(&d.device)),
        ("driver".into(), Value::opt_str(&d.driver)),
    ])
}

fn json(i: &Inventory) -> Value {
    Value::Obj(vec![
        ("schema".into(), Value::str("kola-inventory/1")),
        ("vendor".into(), Value::opt_str(&i.vendor)),
        ("product".into(), Value::opt_str(&i.product)),
        ("bios_version".into(), Value::opt_str(&i.bios_version)),
        ("bios_date".into(), Value::opt_str(&i.bios_date)),
        ("firmware".into(), Value::str(i.firmware)),
        ("uefi_bits".into(), Value::opt_str(&i.uefi_bits)),
        (
            "secure_boot".into(),
            i.secure_boot.map_or(Value::Null, Value::Bool),
        ),
        ("cpu_model".into(), Value::opt_str(&i.cpu.model)),
        ("cpu_threads".into(), Value::Num(i.cpu.logical_cpus)),
        ("cpu_64bit".into(), Value::Bool(i.cpu.is_64bit)),
        ("ram_mb".into(), Value::Num(i.ram_mb)),
        ("profile".into(), Value::str(i.profile)),
        ("kernel".into(), Value::opt_str(&i.kernel)),
        (
            "gpus".into(),
            Value::Arr(i.gpus.iter().map(pci_json).collect()),
        ),
        (
            "network_pci".into(),
            Value::Arr(i.net_pci.iter().map(pci_json).collect()),
        ),
        (
            "interfaces".into(),
            Value::Arr(
                i.net_ifs
                    .iter()
                    .map(|n| {
                        Value::Obj(vec![
                            ("name".into(), Value::str(n.name.clone())),
                            ("kind".into(), Value::str(n.kind)),
                            ("bus".into(), Value::opt_str(&n.bus)),
                            ("driver".into(), Value::opt_str(&n.driver)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "displays".into(),
            Value::Arr(i.displays.iter().map(|d| Value::str(d.clone())).collect()),
        ),
    ])
}

fn slug(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    t.split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn die(msg: &str) -> ! {
    eprintln!("kola-inventory: {}", msg);
    exit(1);
}

fn main() {
    let args = match Args::parse(
        std::env::args().skip(1),
        &["json", "save", "help"],
        &["out", "root"],
    ) {
        Ok(a) => a,
        Err(e) => {
            eprint!("kola-inventory: {}\n\n{}", e, USAGE);
            exit(2);
        }
    };
    if args.flag("help") {
        print!("{}", USAGE);
        exit(0);
    }
    let root = PathBuf::from(args.opt("root").unwrap_or("/"));
    let inv = collect(&root);
    let as_json = args.flag("json") || args.flag("save");
    let body = if as_json {
        json(&inv).render()
    } else {
        text(&inv)
    };

    if args.flag("save") {
        let all = read_mounts(&root.join("proc/mounts"))
            .or_else(|_| read_mounts(std::path::Path::new("/proc/mounts")))
            .unwrap_or_default();
        let sticks = removable_candidates(&all);
        if sticks.len() != 1 {
            die(&format!(
                "--save needs exactly one writable USB stick mounted ({} found)",
                sticks.len()
            ));
        }
        let dir = sticks[0].mountpoint.join("Kola-Inventory");
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let name = format!(
            "{}-{}-{}.json",
            slug(or_unknown(&inv.vendor)),
            slug(or_unknown(&inv.product)),
            epoch
        );
        if let Err(e) = fs::create_dir_all(&dir).and_then(|_| fs::write(dir.join(&name), &body)) {
            die(&format!("cannot write to {}: {}", dir.display(), e));
        }
        kola_common::sys::sync_all();
        println!("saved {}", dir.join(&name).display());
        return;
    }
    match args.opt("out") {
        Some(p) => {
            if let Err(e) = fs::write(p, &body) {
                die(&format!("cannot write {}: {}", p, e));
            }
        }
        None => print!("{}", body),
    }
}
