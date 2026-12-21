//! When is memory "low", when is it "critical", and when do we act.
//! Pure functions and a small state machine: no I/O, fully unit-tested.
use std::time::{Duration, Instant};

const MB: u64 = 1024; // kB per MB

/// Memory pressure level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Ok,
    Low,
    Critical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
    pub low_kb: u64,
    pub crit_kb: u64,
}

fn clamp(v: u64, lo: u64, hi: u64) -> u64 {
    v.max(lo).min(hi)
}

impl Thresholds {
    /// Scale with installed RAM: a 1 GB school laptop warns at ~150 MB free,
    /// a 4 GB one is capped at 300 MB so we do not nag on healthy machines.
    pub fn for_total(total_kb: u64) -> Thresholds {
        Thresholds {
            low_kb: clamp(total_kb * 15 / 100, 100 * MB, 300 * MB),
            crit_kb: clamp(total_kb * 7 / 100, 50 * MB, 120 * MB),
        }
    }

    pub fn with_overrides(
        self,
        low_mb: Option<u64>,
        crit_mb: Option<u64>,
    ) -> Result<Thresholds, String> {
        let t = Thresholds {
            low_kb: low_mb.map_or(self.low_kb, |v| v * MB),
            crit_kb: crit_mb.map_or(self.crit_kb, |v| v * MB),
        };
        if t.crit_kb >= t.low_kb {
            return Err(format!(
                "critical threshold ({} MB) must be below low threshold ({} MB)",
                t.crit_kb / MB,
                t.low_kb / MB
            ));
        }
        Ok(t)
    }

    /// Classify the current state.
    ///
    /// * `swap_free_pct`: None when there is no swap at all.
    /// * `thrashing`: kernel PSI reports sustained memory stalls.
    /// * `prev`: previous level; leaving a level needs 25 % extra headroom so
    ///   the state does not flap around a threshold.
    ///
    /// Critical needs real exhaustion: either RAM is very short AND swap
    /// (zram) is nearly full, or RAM is merely short while the system is
    /// visibly stalling. Low RAM with free swap is normal on a 1 GB machine.
    pub fn classify(
        &self,
        avail_kb: u64,
        swap_free_pct: Option<u64>,
        thrashing: bool,
        prev: Level,
    ) -> Level {
        let widen = |v: u64, was: bool| if was { v * 5 / 4 } else { v };
        let low_limit = widen(self.low_kb, prev >= Level::Low);
        let crit_limit = widen(self.crit_kb, prev == Level::Critical);

        let short = avail_kb < low_limit;
        let very_short = avail_kb < crit_limit;
        let swap_nearly_full = swap_free_pct.map_or(true, |p| p <= 20);

        if (very_short && swap_nearly_full) || (short && thrashing) {
            Level::Critical
        } else if short {
            Level::Low
        } else {
            Level::Ok
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// Tell the student memory is getting short (once per episode).
    Warn,
    /// Free memory by closing something.
    Kill,
}

/// Debounce: act only after `needed` consecutive critical samples and not more
/// often than `cooldown`, so one transient spike never kills anything.
pub struct Tracker {
    needed: u32,
    cooldown: Duration,
    streak: u32,
    warned: bool,
    last_kill: Option<Instant>,
}

impl Tracker {
    pub fn new(needed: u32, cooldown: Duration) -> Tracker {
        Tracker {
            needed,
            cooldown,
            streak: 0,
            warned: false,
            last_kill: None,
        }
    }

    pub fn observe(&mut self, level: Level, now: Instant) -> Action {
        if level == Level::Critical {
            self.streak += 1;
        } else {
            self.streak = 0;
        }
        if level == Level::Ok {
            self.warned = false;
            return Action::None;
        }
        if level == Level::Critical && self.streak >= self.needed {
            let cooled = self.last_kill.map_or(true, |t| {
                now.checked_duration_since(t)
                    .map_or(false, |d| d >= self.cooldown)
            });
            if cooled {
                self.streak = 0;
                self.last_kill = Some(now);
                self.warned = true;
                return Action::Kill;
            }
        }
        if !self.warned {
            self.warned = true;
            return Action::Warn;
        }
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_scale_and_clamp() {
        let small = Thresholds::for_total(512 * MB);
        assert_eq!(small.low_kb, 100 * MB); // 15% = 76 MB -> clamped up
        assert_eq!(small.crit_kb, 50 * MB);
        let one_gb = Thresholds::for_total(1000 * MB);
        assert_eq!(one_gb.low_kb, 150 * MB);
        assert_eq!(one_gb.crit_kb, 70 * MB);
        let big = Thresholds::for_total(16 * 1024 * MB);
        assert_eq!(big.low_kb, 300 * MB);
        assert_eq!(big.crit_kb, 120 * MB);
    }

    #[test]
    fn overrides_validated() {
        let t = Thresholds::for_total(1000 * MB);
        assert!(t.with_overrides(Some(100), Some(100)).is_err());
        assert!(t.with_overrides(Some(200), Some(50)).is_ok());
    }

    #[test]
    fn low_ram_with_free_swap_is_not_critical() {
        let t = Thresholds::for_total(1000 * MB);
        // 40 MB free, but swap 80% free: Low only.
        assert_eq!(t.classify(40 * MB, Some(80), false, Level::Ok), Level::Low);
        // swap nearly full: Critical.
        assert_eq!(
            t.classify(40 * MB, Some(5), false, Level::Ok),
            Level::Critical
        );
        // no swap at all counts as "nearly full".
        assert_eq!(t.classify(40 * MB, None, false, Level::Ok), Level::Critical);
    }

    #[test]
    fn thrashing_escalates_low_to_critical() {
        let t = Thresholds::for_total(1000 * MB);
        assert_eq!(
            t.classify(120 * MB, Some(80), true, Level::Ok),
            Level::Critical
        );
        assert_eq!(t.classify(400 * MB, Some(80), true, Level::Ok), Level::Ok);
    }

    #[test]
    fn hysteresis_prevents_flapping() {
        let t = Thresholds::for_total(1000 * MB); // low = 150 MB
        assert_eq!(t.classify(160 * MB, None, false, Level::Ok), Level::Ok);
        assert_eq!(t.classify(160 * MB, None, false, Level::Low), Level::Low); // < 187 MB
        assert_eq!(t.classify(200 * MB, None, false, Level::Low), Level::Ok);
    }

    #[test]
    fn tracker_debounces_and_cools_down() {
        let mut tr = Tracker::new(3, Duration::from_secs(10));
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        assert_eq!(tr.observe(Level::Low, s(0)), Action::Warn);
        assert_eq!(tr.observe(Level::Low, s(1)), Action::None); // already warned
        assert_eq!(tr.observe(Level::Critical, s(2)), Action::None);
        assert_eq!(tr.observe(Level::Critical, s(3)), Action::None);
        assert_eq!(tr.observe(Level::Critical, s(4)), Action::Kill);
        // still critical: need 3 more samples AND cooldown (10 s) to pass
        assert_eq!(tr.observe(Level::Critical, s(5)), Action::None);
        assert_eq!(tr.observe(Level::Critical, s(6)), Action::None);
        assert_eq!(tr.observe(Level::Critical, s(7)), Action::None);
        assert_eq!(tr.observe(Level::Critical, s(15)), Action::Kill);
    }

    #[test]
    fn single_spike_never_kills() {
        let mut tr = Tracker::new(3, Duration::from_secs(10));
        let t0 = Instant::now();
        tr.observe(Level::Critical, t0);
        tr.observe(Level::Ok, t0 + Duration::from_secs(1));
        tr.observe(Level::Critical, t0 + Duration::from_secs(2));
        assert_eq!(
            tr.observe(Level::Critical, t0 + Duration::from_secs(3)),
            Action::None
        );
    }

    #[test]
    fn warning_rearms_after_recovery() {
        let mut tr = Tracker::new(3, Duration::from_secs(10));
        let t0 = Instant::now();
        assert_eq!(tr.observe(Level::Low, t0), Action::Warn);
        assert_eq!(
            tr.observe(Level::Ok, t0 + Duration::from_secs(1)),
            Action::None
        );
        assert_eq!(
            tr.observe(Level::Low, t0 + Duration::from_secs(2)),
            Action::Warn
        );
    }
}
