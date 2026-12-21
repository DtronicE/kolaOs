//! One-way mirror of a directory tree, built for flaky USB sticks:
//!   * never deletes anything on the destination
//!   * writes to `<name>.kola-tmp`, fsyncs, then renames, so yanking the stick
//!     mid-copy can never leave a half-written file under the real name
//!   * copies bytes only (no chmod/chown): FAT/exFAT/NTFS reject those and
//!     `std::fs::copy` would fail on them
//!   * per-file errors are collected, never fatal
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

const TMP_SUFFIX: &str = ".kola-tmp";
/// FAT stores mtimes with 2 s resolution.
const MTIME_SLACK: Duration = Duration::from_secs(2);
const MAX_DEPTH: usize = 32;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub copied: u64,
    pub skipped: u64,
    pub failed: u64,
    pub bytes: u64,
    pub errors: Vec<String>,
}

impl Report {
    fn fail(&mut self, what: String) {
        self.failed += 1;
        if self.errors.len() < 20 {
            self.errors.push(what);
        }
    }
}

pub struct Options {
    /// Replace files that exist on the destination but are older/different.
    pub overwrite: bool,
    pub dry_run: bool,
    /// Stop copying once this many bytes were written (restore into RAM).
    pub max_bytes: Option<u64>,
}

/// Should `src` be copied over `dst`?
pub fn needs_copy(
    src_len: u64,
    src_mtime: SystemTime,
    dst: Option<(u64, SystemTime)>,
    overwrite: bool,
) -> bool {
    match dst {
        None => true,
        Some(_) if !overwrite => false,
        Some((len, mtime)) => len != src_len || src_mtime > mtime + MTIME_SLACK,
    }
}

fn skip_name(name: &str) -> bool {
    name == ".kola-id"
        || name.ends_with(TMP_SUFFIX)
        || name.starts_with(".~lock.")
        || name.starts_with("~$")
        || name.ends_with(".swp")
}

fn copy_atomic(src: &Path, dst: &Path) -> io::Result<u64> {
    let name = dst
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?
        .to_string_lossy()
        .into_owned();
    let tmp = dst.with_file_name(format!("{}{}", name, TMP_SUFFIX));
    let result = (|| {
        let mut r = File::open(src)?;
        let mut w = File::create(&tmp)?;
        let n = io::copy(&mut r, &mut w)?;
        w.sync_all()?;
        drop(w);
        fs::rename(&tmp, dst)?;
        Ok(n)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn mirror(src: &Path, dst: &Path, opts: &Options) -> Report {
    let mut rep = Report::default();
    walk(src, dst, opts, &mut rep, 0);
    rep
}

fn walk(src: &Path, dst: &Path, opts: &Options, rep: &mut Report, depth: usize) {
    if depth > MAX_DEPTH {
        rep.fail(format!("{}: too deeply nested", src.display()));
        return;
    }
    let rd = match fs::read_dir(src) {
        Ok(r) => r,
        Err(e) => {
            rep.fail(format!("{}: {}", src.display(), e));
            return;
        }
    };
    if !opts.dry_run {
        if let Err(e) = fs::create_dir_all(dst) {
            rep.fail(format!("{}: {}", dst.display(), e));
            return;
        }
    }
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if skip_name(&name) {
            continue;
        }
        let sp = e.path();
        let dp = dst.join(&name);
        let md = match fs::symlink_metadata(&sp) {
            Ok(m) => m,
            Err(err) => {
                rep.fail(format!("{}: {}", sp.display(), err));
                continue;
            }
        };
        let ft = md.file_type();
        if ft.is_symlink() {
            continue; // FAT cannot hold them; following could escape the tree
        }
        if ft.is_dir() {
            walk(&sp, &dp, opts, rep, depth + 1);
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        if let Some(limit) = opts.max_bytes {
            if rep.bytes + md.len() > limit {
                rep.skipped += 1;
                if rep.errors.is_empty() {
                    rep.errors
                        .push("size limit reached, some files were not restored".into());
                }
                continue;
            }
        }
        let src_mtime = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let dst_meta = fs::metadata(&dp)
            .ok()
            .map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        if !needs_copy(md.len(), src_mtime, dst_meta, opts.overwrite) {
            rep.skipped += 1;
            continue;
        }
        if opts.dry_run {
            rep.copied += 1;
            rep.bytes += md.len();
            continue;
        }
        match copy_atomic(&sp, &dp) {
            Ok(n) => {
                rep.copied += 1;
                rep.bytes += n;
            }
            Err(err) => rep.fail(format!("{}: {}", sp.display(), err)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kola_common::testutil::TempDir;
    use std::time::Duration;

    fn t(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn opts(overwrite: bool) -> Options {
        Options {
            overwrite,
            dry_run: false,
            max_bytes: None,
        }
    }

    #[test]
    fn needs_copy_rules() {
        assert!(needs_copy(5, t(100), None, true));
        assert!(!needs_copy(5, t(100), Some((5, t(100))), true));
        assert!(!needs_copy(5, t(101), Some((5, t(100))), true)); // within FAT slack
        assert!(needs_copy(5, t(110), Some((5, t(100))), true)); // newer
        assert!(needs_copy(6, t(100), Some((5, t(100))), true)); // size differs
        assert!(!needs_copy(6, t(900), Some((5, t(100))), false)); // never overwrite
    }

    #[test]
    fn mirrors_tree_and_is_idempotent() {
        let a = TempDir::new("src");
        let b = TempDir::new("dst");
        fs::create_dir_all(a.path().join("essays/form4")).unwrap();
        fs::write(a.path().join("notes.txt"), "hello").unwrap();
        fs::write(a.path().join("essays/form4/bio.txt"), "cells").unwrap();
        fs::write(a.path().join("~$lock"), "x").unwrap();
        fs::write(a.path().join("x.swp"), "x").unwrap();

        let r1 = mirror(a.path(), &b.path().join("Kola-Work"), &opts(true));
        assert_eq!((r1.copied, r1.failed), (2, 0));
        assert_eq!(
            fs::read_to_string(b.path().join("Kola-Work/essays/form4/bio.txt")).unwrap(),
            "cells"
        );
        assert!(!b.path().join("Kola-Work/~$lock").exists());

        let r2 = mirror(a.path(), &b.path().join("Kola-Work"), &opts(true));
        assert_eq!((r2.copied, r2.skipped), (0, 2));
    }

    #[test]
    fn picks_up_changes_and_never_deletes() {
        let a = TempDir::new("src");
        let b = TempDir::new("dst");
        fs::write(a.path().join("a.txt"), "one").unwrap();
        mirror(a.path(), b.path(), &opts(true));
        fs::write(b.path().join("only-on-stick.txt"), "keep me").unwrap();
        fs::write(a.path().join("a.txt"), "longer content").unwrap();
        let r = mirror(a.path(), b.path(), &opts(true));
        assert_eq!(r.copied, 1);
        assert_eq!(
            fs::read_to_string(b.path().join("a.txt")).unwrap(),
            "longer content"
        );
        assert!(b.path().join("only-on-stick.txt").exists());
    }

    #[test]
    fn restore_never_overwrites_local_work() {
        let stick = TempDir::new("stick");
        let home = TempDir::new("home");
        fs::write(stick.path().join("a.txt"), "from stick").unwrap();
        fs::write(stick.path().join("b.txt"), "from stick").unwrap();
        fs::write(home.path().join("a.txt"), "local edit").unwrap();
        let r = mirror(stick.path(), home.path(), &opts(false));
        assert_eq!(r.copied, 1);
        assert_eq!(
            fs::read_to_string(home.path().join("a.txt")).unwrap(),
            "local edit"
        );
        assert_eq!(
            fs::read_to_string(home.path().join("b.txt")).unwrap(),
            "from stick"
        );
    }

    #[test]
    fn size_budget_and_dry_run() {
        let a = TempDir::new("src");
        let b = TempDir::new("dst");
        fs::write(a.path().join("a.bin"), vec![0u8; 600]).unwrap();
        fs::write(a.path().join("b.bin"), vec![0u8; 600]).unwrap();
        let r = mirror(
            a.path(),
            b.path(),
            &Options {
                overwrite: false,
                dry_run: false,
                max_bytes: Some(1000),
            },
        );
        assert_eq!((r.copied, r.skipped), (1, 1));
        let c = TempDir::new("dry");
        let d = mirror(
            a.path(),
            c.path(),
            &Options {
                overwrite: true,
                dry_run: true,
                max_bytes: None,
            },
        );
        assert_eq!(d.copied, 2);
        assert!(fs::read_dir(c.path()).unwrap().next().is_none());
    }

    #[test]
    fn symlinks_are_ignored_and_no_tmp_left_behind() {
        let a = TempDir::new("src");
        let b = TempDir::new("dst");
        fs::write(a.path().join("real.txt"), "r").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", a.path().join("link")).unwrap();
        let r = mirror(a.path(), b.path(), &opts(true));
        assert_eq!(r.copied, 1);
        assert!(!b.path().join("link").exists());
        let leftovers = fs::read_dir(b.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".kola-tmp"))
            .count();
        assert_eq!(leftovers, 0);
    }
}
