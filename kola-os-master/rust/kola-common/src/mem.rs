//! /proc/meminfo and /proc/pressure/memory parsing.
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemInfo {
    pub total_kb: u64,
    pub available_kb: u64,
    pub swap_total_kb: u64,
    pub swap_free_kb: u64,
}

fn field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let rest = l.strip_prefix(key)?.strip_prefix(':')?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })
}

impl MemInfo {
    /// Parse the text of /proc/meminfo. Falls back to free+buffers+cached on
    /// kernels that predate MemAvailable.
    pub fn parse(text: &str) -> Option<MemInfo> {
        let total = field(text, "MemTotal")?;
        let available = match field(text, "MemAvailable") {
            Some(a) => a,
            None => {
                field(text, "MemFree")?
                    + field(text, "Buffers").unwrap_or(0)
                    + field(text, "Cached").unwrap_or(0)
            }
        };
        Some(MemInfo {
            total_kb: total,
            available_kb: available.min(total),
            swap_total_kb: field(text, "SwapTotal").unwrap_or(0),
            swap_free_kb: field(text, "SwapFree").unwrap_or(0),
        })
    }

    pub fn read() -> io::Result<MemInfo> {
        let t = std::fs::read_to_string("/proc/meminfo")?;
        MemInfo::parse(&t)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unparseable /proc/meminfo"))
    }

    /// Percentage of RAM that is NOT available (0..=100).
    pub fn used_percent(&self) -> u64 {
        if self.total_kb == 0 {
            return 0;
        }
        100 - (self.available_kb * 100 / self.total_kb).min(100)
    }

    /// Percentage of swap still free, or None when there is no swap.
    pub fn swap_free_percent(&self) -> Option<u64> {
        if self.swap_total_kb == 0 {
            None
        } else {
            Some(self.swap_free_kb * 100 / self.swap_total_kb)
        }
    }
}

/// `some avg10=` value from /proc/pressure/memory (percentage of the last 10 s
/// in which at least one task stalled on memory). None if PSI is unavailable.
pub fn parse_psi_some_avg10(text: &str) -> Option<f64> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    let v = line
        .split_whitespace()
        .find_map(|t| t.strip_prefix("avg10="))?;
    v.parse::<f64>().ok()
}

pub fn read_psi_some_avg10() -> Option<f64> {
    parse_psi_some_avg10(&std::fs::read_to_string("/proc/pressure/memory").ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "MemTotal:        1000000 kB\nMemFree:          100000 kB\nMemAvailable:     400000 kB\nBuffers:           10000 kB\nCached:           200000 kB\nSwapTotal:        500000 kB\nSwapFree:         125000 kB\n";

    #[test]
    fn parses_meminfo() {
        let m = MemInfo::parse(SAMPLE).unwrap();
        assert_eq!(m.total_kb, 1_000_000);
        assert_eq!(m.available_kb, 400_000);
        assert_eq!(m.used_percent(), 60);
        assert_eq!(m.swap_free_percent(), Some(25));
    }

    #[test]
    fn falls_back_without_memavailable() {
        let t = "MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 10 kB\nCached: 40 kB\n";
        let m = MemInfo::parse(t).unwrap();
        assert_eq!(m.available_kb, 150);
        assert_eq!(m.swap_free_percent(), None);
    }

    #[test]
    fn rejects_garbage() {
        assert!(MemInfo::parse("nonsense").is_none());
    }

    #[test]
    fn parses_psi() {
        let t = "some avg10=12.50 avg60=3.00 avg300=1.00 total=99\nfull avg10=1.00 avg60=0.00 avg300=0.00 total=1\n";
        assert_eq!(parse_psi_some_avg10(t), Some(12.5));
        assert_eq!(parse_psi_some_avg10(""), None);
    }
}
