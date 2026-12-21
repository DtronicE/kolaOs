//! /proc/mounts parsing and removable-media detection.
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub device: String,
    pub mountpoint: PathBuf,
    pub fstype: String,
    pub options: Vec<String>,
}

impl Mount {
    pub fn is_rw(&self) -> bool {
        self.options.iter().any(|o| o == "rw")
    }

    pub fn label(&self) -> String {
        self.mountpoint
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "USB".to_string())
    }
}

/// /proc/mounts escapes space, tab, newline and backslash as 3-digit octal.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 3 < b.len()
            && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            let v = (b[i + 1] - b'0') as u32 * 64
                + (b[i + 2] - b'0') as u32 * 8
                + (b[i + 3] - b'0') as u32;
            if v < 256 {
                out.push(v as u8);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let device = f.next()?;
            let mp = f.next()?;
            let fstype = f.next()?;
            let opts = f.next().unwrap_or("");
            Some(Mount {
                device: unescape(device),
                mountpoint: PathBuf::from(unescape(mp)),
                fstype: fstype.to_string(),
                options: opts.split(',').map(|s| s.to_string()).collect(),
            })
        })
        .collect()
}

pub fn read_mounts(path: &Path) -> io::Result<Vec<Mount>> {
    Ok(parse_mounts(&std::fs::read_to_string(path)?))
}

/// Filesystems a student's USB stick plausibly uses. Excludes iso9660 and
/// squashfs, so the boot medium itself can never be a save target.
const STICK_FS: &[&str] = &[
    "vfat", "msdos", "exfat", "ntfs", "ntfs3", "fuseblk", "ext2", "ext3", "ext4", "f2fs",
];

/// Writable user-visible removable mounts (udisks2 mounts under /media or
/// /run/media).
pub fn removable_candidates(all: &[Mount]) -> Vec<&Mount> {
    all.iter()
        .filter(|m| {
            (m.mountpoint.starts_with("/media") || m.mountpoint.starts_with("/run/media"))
                && m.is_rw()
                && STICK_FS.contains(&m.fstype.as_str())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
/dev/loop0 /run/live/rootfs/filesystem.squashfs squashfs ro,relatime 0 0
/dev/sda1 /run/live/medium iso9660 ro,relatime 0 0
/dev/sdb1 /media/kola/MY\\040STICK vfat rw,nosuid,nodev,relatime 0 0
/dev/sdc1 /media/kola/READONLY vfat ro,nosuid 0 0
/dev/sdd1 /media/kola/DVD iso9660 rw 0 0
tmpfs /run tmpfs rw 0 0
";

    #[test]
    fn unescapes_spaces() {
        let m = parse_mounts(SAMPLE);
        assert_eq!(m[2].mountpoint, PathBuf::from("/media/kola/MY STICK"));
        assert_eq!(m[2].label(), "MY STICK");
    }

    #[test]
    fn only_rw_removable_sticks() {
        let m = parse_mounts(SAMPLE);
        let c = removable_candidates(&m);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].device, "/dev/sdb1");
    }

    #[test]
    fn unescape_keeps_plain_backslash() {
        assert_eq!(unescape("a\\b"), "a\\b");
        assert_eq!(unescape("a\\134b"), "a\\b");
    }
}
