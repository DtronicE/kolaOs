//! The few libc calls std does not expose. std already links libc, so declaring
//! them here costs no dependency.

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
    fn getuid() -> u32;
    fn getpid() -> i32;
    fn sync();
}

pub const SIGTERM: i32 = 15;
pub const SIGKILL: i32 = 9;

pub fn uid() -> u32 {
    // SAFETY: getuid never fails and has no preconditions.
    unsafe { getuid() }
}

pub fn pid() -> u32 {
    // SAFETY: getpid never fails and has no preconditions.
    unsafe { getpid() as u32 }
}

/// Send `sig` to `pid`. Returns true when the kernel accepted the signal.
pub fn send_signal(pid: u32, sig: i32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false; // never signal a process group or "everything"
    }
    // SAFETY: plain syscall wrapper; pid was range-checked above.
    unsafe { kill(pid as i32, sig) == 0 }
}

/// Flush all filesystem buffers (so a USB stick can be pulled safely).
pub fn sync_all() {
    // SAFETY: sync has no preconditions.
    unsafe { sync() }
}
