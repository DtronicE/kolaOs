//! USB stick detection, the `Kola-Work` marker, and the one-student-per-session
//! ownership rule.
//!
//! Why ownership matters: Kola OS runs from a shared boot stick and keeps the
//! student's files in RAM. If student A leaves and student B plugs in their own
//! stick without rebooting, a naive auto-saver would copy A's files onto B's
//! stick. Each work stick therefore carries a random id; the first stick used
//! in a session owns the session, and any other stick is refused.
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use kola_common::mounts::Mount;

pub const WORK_DIR: &str = "Kola-Work";
pub const ID_FILE: &str = ".kola-id";

pub struct Stick {
    pub label: String,
    pub mountpoint: PathBuf,
}

impl Stick {
    pub fn from_mount(m: &Mount) -> Stick {
        Stick {
            label: m.label(),
            mountpoint: m.mountpoint.clone(),
        }
    }

    pub fn work_dir(&self) -> PathBuf {
        self.mountpoint.join(WORK_DIR)
    }

    pub fn has_work_dir(&self) -> bool {
        self.work_dir().is_dir()
    }
}

pub fn read_id(work: &Path) -> Option<String> {
    let s = fs::read_to_string(work.join(ID_FILE)).ok()?;
    let s = s.trim().to_string();
    if s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(s)
    } else {
        None
    }
}

fn random_id() -> io::Result<String> {
    let mut buf = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{:02x}", b);
        s
    }))
}

/// Create `Kola-Work/` (and its id) if needed and return the id.
pub fn ensure_id(work: &Path) -> io::Result<String> {
    fs::create_dir_all(work)?;
    if let Some(id) = read_id(work) {
        return Ok(id);
    }
    let id = random_id()?;
    fs::write(work.join(ID_FILE), format!("{}\n", id))?;
    Ok(id)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Ownership {
    /// Session has no owner yet: this stick takes it.
    Claim,
    Match,
    /// A different student's stick already owns this session.
    Conflict,
}

pub fn ownership(owner: Option<&str>, stick_id: &str) -> Ownership {
    match owner {
        None => Ownership::Claim,
        Some(o) if o == stick_id => Ownership::Match,
        Some(_) => Ownership::Conflict,
    }
}

pub fn owner_file(state_dir: &Path) -> PathBuf {
    state_dir.join("owner")
}

pub fn read_owner(state_dir: &Path) -> Option<String> {
    let s = fs::read_to_string(owner_file(state_dir)).ok()?;
    let s = s.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

pub fn write_owner(state_dir: &Path, id: &str) -> io::Result<()> {
    fs::create_dir_all(state_dir)?;
    fs::write(owner_file(state_dir), format!("{}\n", id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kola_common::testutil::TempDir;

    #[test]
    fn id_is_created_once_and_stable() {
        let d = TempDir::new("id");
        let w = d.path().join(WORK_DIR);
        assert!(read_id(&w).is_none());
        let a = ensure_id(&w).unwrap();
        assert_eq!(a.len(), 32);
        assert_eq!(ensure_id(&w).unwrap(), a);
        assert_eq!(read_id(&w), Some(a));
    }

    #[test]
    fn corrupt_id_is_ignored() {
        let d = TempDir::new("id");
        fs::write(d.path().join(ID_FILE), "not-an-id").unwrap();
        assert!(read_id(d.path()).is_none());
    }

    #[test]
    fn ownership_rules() {
        assert_eq!(ownership(None, "aa"), Ownership::Claim);
        assert_eq!(ownership(Some("aa"), "aa"), Ownership::Match);
        assert_eq!(ownership(Some("aa"), "bb"), Ownership::Conflict);
    }

    #[test]
    fn owner_roundtrip() {
        let d = TempDir::new("own");
        let s = d.path().join("state");
        assert!(read_owner(&s).is_none());
        write_owner(&s, "abc").unwrap();
        assert_eq!(read_owner(&s), Some("abc".into()));
    }
}
