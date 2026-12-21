//! Read-only hardware facts from /proc and /sys, relative to a root directory
//! so tests can run against a fake tree.
//!
//! Privacy: serial numbers and MAC addresses are never collected. The report
//! is meant to be gathered from many schools and shared.
use std::fs;
use std::path::{Path, PathBuf};

use kola_common::mem::MemInfo;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Cpu {
    pub model: Option<String>,
    pub logical_cpus: u64,
    pub is_64bit: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct PciDev {
    pub address: String,
    pub vendor_id: String,
    pub device_id: String,
    pub vendor: Option<String>,
    pub device: Option<String>,
    pub driver: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct NetIf {
    pub name: String,
    pub kind: &'static str, // "wifi" | "ethernet"
    pub bus: Option<String>,
    pub driver: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Inventory {
    pub vendor: Option<String>,
    pub product: Option<String>,
    pub bios_version: Option<String>,
    pub bios_date: Option<String>,
    pub cpu: Cpu,
    pub ram_mb: u64,
    pub firmware: &'static str, // "uefi" | "bios"
    pub uefi_bits: Option<String>,
    pub secure_boot: Option<bool>,
    pub kernel: Option<String>,
    pub toram_requested: bool,
    pub gpus: Vec<PciDev>,
    pub net_pci: Vec<PciDev>,
    pub net_ifs: Vec<NetIf>,
    pub displays: Vec<String>,
    pub profile: &'static str,
}

fn read_trim(p: &Path) -> Option<String> {
    let s = fs::read_to_string(p).ok()?;
    let s = s.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

fn link_name(p: &Path) -> Option<String> {
    fs::read_link(p)
        .ok()?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

pub fn parse_cpu(cpuinfo: &str) -> Cpu {
    let mut cpu = Cpu::default();
    for l in cpuinfo.lines() {
        if l.starts_with("processor") {
            cpu.logical_cpus += 1;
        } else if l.starts_with("model name") && cpu.model.is_none() {
            cpu.model = l.split_once(':').map(|(_, v)| v.trim().to_string());
        } else if l.starts_with("flags") && !cpu.is_64bit {
            // "lm" = long mode = 64-bit capable
            cpu.is_64bit = l.split_whitespace().any(|f| f == "lm");
        }
    }
    cpu
}

/// efivars SecureBoot file: 4 attribute bytes, then 1 data byte (1 = enabled).
pub fn parse_secure_boot(bytes: &[u8]) -> Option<bool> {
    if bytes.len() >= 5 {
        Some(bytes[4] == 1)
    } else {
        None
    }
}

/// Look up vendor/device names in pci.ids text.
pub fn lookup_pci(ids: &str, vendor: u16, device: u16) -> (Option<String>, Option<String>) {
    let vkey = format!("{:04x}", vendor);
    let dkey = format!("{:04x}", device);
    let mut vendor_name = None;
    let mut in_vendor = false;
    for l in ids.lines() {
        if l.starts_with('#') || l.is_empty() {
            continue;
        }
        if !l.starts_with('\t') {
            // vendor lines look like "8086  Intel Corporation"; class lines start "C 00"
            let b = l.as_bytes();
            let is_vendor = b.len() > 6
                && b[..4].iter().all(|c| c.is_ascii_hexdigit())
                && b[4] == b' '
                && b[5] == b' ';
            if !is_vendor {
                if in_vendor {
                    break;
                }
                continue;
            }
            if in_vendor {
                break;
            }
            if l[..4].eq_ignore_ascii_case(&vkey) {
                in_vendor = true;
                vendor_name = Some(l[6..].trim().to_string());
            }
        } else if in_vendor && !l.starts_with("\t\t") {
            let t = &l[1..];
            if t.len() > 6 && t[..4].eq_ignore_ascii_case(&dkey) {
                return (vendor_name, Some(t[6..].trim().to_string()));
            }
        }
    }
    (vendor_name, None)
}

fn hex(p: &Path) -> Option<u32> {
    let s = read_trim(p)?;
    u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

fn pci_devices(root: &Path, ids: &str) -> Vec<(u32, PciDev)> {
    let dir = root.join("sys/bus/pci/devices");
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let (class, vendor, device) = match (
                hex(&p.join("class")),
                hex(&p.join("vendor")),
                hex(&p.join("device")),
            ) {
                (Some(c), Some(v), Some(d)) => (c, v, d),
                _ => continue,
            };
            let (vn, dn) = lookup_pci(ids, vendor as u16, device as u16);
            out.push((
                class,
                PciDev {
                    address: e.file_name().to_string_lossy().into_owned(),
                    vendor_id: format!("{:04x}", vendor),
                    device_id: format!("{:04x}", device),
                    vendor: vn,
                    device: dn,
                    driver: link_name(&p.join("driver")),
                },
            ));
        }
    }
    out.sort_by(|a, b| a.1.address.cmp(&b.1.address));
    out
}

fn net_interfaces(root: &Path) -> Vec<NetIf> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(root.join("sys/class/net")) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            // virtual devices (lo, docker0, veth...) have no `device` link
            if !p.join("device").exists() {
                continue;
            }
            let wifi = p.join("wireless").exists() || p.join("phy80211").exists();
            out.push(NetIf {
                name,
                kind: if wifi { "wifi" } else { "ethernet" },
                bus: link_name(&p.join("device/subsystem")),
                driver: link_name(&p.join("device/driver")),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn displays(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(root.join("sys/class/drm")) {
        for e in rd.flatten() {
            let p = e.path();
            if read_trim(&p.join("status")).as_deref() == Some("connected") {
                let mode = fs::read_to_string(p.join("modes"))
                    .ok()
                    .and_then(|m| m.lines().next().map(|s| s.trim().to_string()));
                if let Some(m) = mode {
                    out.push(format!("{} {}", e.file_name().to_string_lossy(), m));
                }
            }
        }
    }
    out.sort();
    out
}

/// Which hardware profile (docs/HARDWARE.md) does this RAM size fall into?
/// 1600 MB is the auto-toram threshold from config/hooks/normal/0300-*.
pub fn profile(ram_mb: u64) -> &'static str {
    if ram_mb >= 1600 {
        "recommended (auto-toram: runs from RAM, stick can be removed)"
    } else if ram_mb >= 900 {
        "practical (runs from the stick, browser with 1-2 tabs)"
    } else {
        "minimum (desktop, files and editor only; browser unusable)"
    }
}

pub fn collect(root: &Path) -> Inventory {
    let ids = ["usr/share/misc/pci.ids", "usr/share/hwdata/pci.ids"]
        .iter()
        .find_map(|p| fs::read_to_string(root.join(p)).ok())
        .unwrap_or_default();

    let dmi = |n: &str| read_trim(&root.join("sys/class/dmi/id").join(n));
    let cpu = fs::read_to_string(root.join("proc/cpuinfo"))
        .map(|t| parse_cpu(&t))
        .unwrap_or_default();
    let ram_mb = fs::read_to_string(root.join("proc/meminfo"))
        .ok()
        .and_then(|t| MemInfo::parse(&t))
        .map_or(0, |m| m.total_kb / 1024);

    let efi = root.join("sys/firmware/efi");
    let is_uefi = efi.exists();
    let sb_path: PathBuf = efi.join("efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c");
    let secure_boot = if is_uefi {
        fs::read(sb_path).ok().and_then(|b| parse_secure_boot(&b))
    } else {
        None
    };

    let pci = pci_devices(root, &ids);
    let gpus = pci
        .iter()
        .filter(|(c, _)| c >> 16 == 0x03)
        .map(|(_, d)| d.clone())
        .collect();
    let net_pci = pci
        .iter()
        .filter(|(c, _)| c >> 16 == 0x02)
        .map(|(_, d)| d.clone())
        .collect();

    Inventory {
        vendor: dmi("sys_vendor"),
        product: dmi("product_name"),
        bios_version: dmi("bios_version"),
        bios_date: dmi("bios_date"),
        cpu,
        ram_mb,
        firmware: if is_uefi { "uefi" } else { "bios" },
        uefi_bits: if is_uefi {
            read_trim(&efi.join("fw_platform_size"))
        } else {
            None
        },
        secure_boot,
        kernel: read_trim(&root.join("proc/sys/kernel/osrelease")),
        toram_requested: read_trim(&root.join("proc/cmdline"))
            .map_or(false, |c| c.split_whitespace().any(|w| w == "toram")),
        gpus,
        net_pci,
        net_ifs: net_interfaces(root),
        displays: displays(root),
        profile: profile(ram_mb),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kola_common::testutil::TempDir;
    use std::os::unix::fs::symlink;

    const IDS: &str = "# comment\n8086  Intel Corporation\n\t1234  Fake Device\n\t24fd  Wireless 8265 / 8275\n\t\t8086 1010  Dual Band\n10ec  Realtek Semiconductor Co., Ltd.\n\t8168  RTL8111/8168 Ethernet\nC 02  Network controller\n\t00  Ethernet controller\n";

    #[test]
    fn pci_lookup() {
        assert_eq!(
            lookup_pci(IDS, 0x8086, 0x24fd),
            (
                Some("Intel Corporation".into()),
                Some("Wireless 8265 / 8275".into())
            )
        );
        assert_eq!(
            lookup_pci(IDS, 0x10ec, 0x8168).1.as_deref(),
            Some("RTL8111/8168 Ethernet")
        );
        // known vendor, unknown device
        assert_eq!(
            lookup_pci(IDS, 0x8086, 0xffff),
            (Some("Intel Corporation".into()), None)
        );
        // unknown vendor; must not match "C 02" class lines
        assert_eq!(lookup_pci(IDS, 0x9999, 0x0001), (None, None));
    }

    #[test]
    fn cpu_parse() {
        let c = parse_cpu("processor\t: 0\nmodel name\t: Intel(R) Celeron(R) N3050\nflags\t\t: fpu vme lm nx\nprocessor\t: 1\nmodel name\t: other\n");
        assert_eq!(c.logical_cpus, 2);
        assert_eq!(c.model.as_deref(), Some("Intel(R) Celeron(R) N3050"));
        assert!(c.is_64bit);
        assert!(!parse_cpu("processor: 0\nflags: fpu vme\n").is_64bit);
    }

    #[test]
    fn secure_boot_bytes() {
        assert_eq!(parse_secure_boot(&[6, 0, 0, 0, 1]), Some(true));
        assert_eq!(parse_secure_boot(&[6, 0, 0, 0, 0]), Some(false));
        assert_eq!(parse_secure_boot(&[1]), None);
    }

    #[test]
    fn profiles_follow_toram_threshold() {
        assert!(profile(2048).starts_with("recommended"));
        assert!(profile(1599).starts_with("practical"));
        assert!(profile(512).starts_with("minimum"));
    }

    #[test]
    fn collects_from_fake_tree() {
        let r = TempDir::new("inv");
        let p = r.path();
        let w = |rel: &str, c: &str| {
            let f = p.join(rel);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, c).unwrap();
        };
        w(
            "proc/cpuinfo",
            "processor : 0\nmodel name : Test CPU\nflags : lm\n",
        );
        w(
            "proc/meminfo",
            "MemTotal: 2000000 kB\nMemAvailable: 1500000 kB\n",
        );
        w("proc/cmdline", "boot=live toram quiet\n");
        w("proc/sys/kernel/osrelease", "6.1.0-test\n");
        w("sys/class/dmi/id/sys_vendor", "ACME\n");
        w("sys/class/dmi/id/product_name", "Schoolbook 11\n");
        w("sys/class/dmi/id/product_serial", "SECRET-SERIAL\n");
        w("sys/firmware/efi/fw_platform_size", "64\n");
        fs::write(
            p.join("sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c"),
            [6u8, 0, 0, 0, 0],
        )
        .unwrap_or_else(|_| {
            fs::create_dir_all(p.join("sys/firmware/efi/efivars")).unwrap();
            fs::write(
                p.join("sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c"),
                [6u8, 0, 0, 0, 0],
            )
            .unwrap();
        });
        w("usr/share/misc/pci.ids", IDS);
        for (addr, class, ven, dev) in [
            ("0000:00:02.0", "0x030000", "0x8086", "0x1234"),
            ("0000:01:00.0", "0x028000", "0x8086", "0x24fd"),
        ] {
            w(&format!("sys/bus/pci/devices/{}/class", addr), class);
            w(&format!("sys/bus/pci/devices/{}/vendor", addr), ven);
            w(&format!("sys/bus/pci/devices/{}/device", addr), dev);
        }
        fs::create_dir_all(p.join("sys/bus/pci/drivers/iwlwifi")).unwrap();
        symlink(
            p.join("sys/bus/pci/drivers/iwlwifi"),
            p.join("sys/bus/pci/devices/0000:01:00.0/driver"),
        )
        .unwrap();
        // wifi interface + a virtual one
        fs::create_dir_all(p.join("sys/class/net/wlan0/wireless")).unwrap();
        fs::create_dir_all(p.join("sys/class/net/wlan0/device")).unwrap();
        fs::create_dir_all(p.join("sys/class/net/lo")).unwrap();
        w("sys/class/drm/card0-eDP-1/status", "connected\n");
        w("sys/class/drm/card0-eDP-1/modes", "1366x768\n1280x720\n");
        w("sys/class/drm/card0-HDMI-A-1/status", "disconnected\n");

        let inv = collect(p);
        assert_eq!(inv.vendor.as_deref(), Some("ACME"));
        assert_eq!(inv.product.as_deref(), Some("Schoolbook 11"));
        assert_eq!(inv.ram_mb, 1953);
        assert_eq!(inv.firmware, "uefi");
        assert_eq!(inv.uefi_bits.as_deref(), Some("64"));
        assert_eq!(inv.secure_boot, Some(false));
        assert!(inv.toram_requested);
        assert_eq!(inv.gpus.len(), 1);
        assert_eq!(inv.net_pci.len(), 1);
        assert_eq!(inv.net_pci[0].driver.as_deref(), Some("iwlwifi"));
        assert_eq!(
            inv.net_pci[0].device.as_deref(),
            Some("Wireless 8265 / 8275")
        );
        assert_eq!(inv.net_ifs.len(), 1);
        assert_eq!(inv.net_ifs[0].kind, "wifi");
        assert_eq!(inv.displays, vec!["card0-eDP-1 1366x768"]);
        assert!(inv.profile.starts_with("recommended"));
    }

    #[test]
    fn empty_tree_does_not_panic() {
        let r = TempDir::new("empty");
        let inv = collect(r.path());
        assert_eq!(inv.firmware, "bios");
        assert_eq!(inv.ram_mb, 0);
        assert!(inv.gpus.is_empty());
    }
}
