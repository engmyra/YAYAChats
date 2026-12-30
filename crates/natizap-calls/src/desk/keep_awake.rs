//! Keeping the screen awake while a call rings or runs (fix442):
//! nothing told Windows, so the display slept mid-call on its
//! idle timer. `SetThreadExecutionState` with `ES_CONTINUOUS |
//! ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED` holds the system
//! and the display while it stands; `ES_CONTINUOUS` alone hands
//! the idle timers back. GPUI's `prevent_idle_sleep` was not
//! enough: its Windows power request is system-only, so the
//! screen still went dark.
//!
//! There is one desk per account and the state is per-thread,
//! so holders are counted across desks: the first holder sets
//! it, the last to let go clears it, and one account's call
//! ending never clears another account's. Every set and release
//! happens on the UI thread, where the desk lives and drops.

use std::sync::{Mutex, PoisonError};

/// How many desks hold the screen awake now.
static HOLDERS: Mutex<usize> = Mutex::new(0);

/// One desk's hold on the screen staying awake.
#[derive(Debug, Default)]
pub(super) struct KeepAwake {
    held: bool,
}

impl KeepAwake {
    /// Holds while `wanted`, lets go when it stops being
    /// wanted. Told on every ring/call change (from
    /// `update_ringer`), so Windows is only touched on the
    /// change itself, however often the state is re-told.
    pub(super) fn set(&mut self, wanted: bool) {
        if self.held == wanted {
            return;
        }
        self.held = wanted;
        let mut holders = HOLDERS.lock().unwrap_or_else(PoisonError::into_inner);
        if wanted {
            *holders += 1;
            if *holders == 1 {
                apply(true);
            }
        } else {
            *holders = holders.saturating_sub(1);
            if *holders == 0 {
                apply(false);
            }
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        // An account removed mid-call drops its desk with no
        // end or hang-up ever running: the hold goes with it,
        // never leaking for the rest of the process.
        self.set(false);
    }
}

/// Tells Windows to hold (`on`) or release the display and
/// system idle timers. The flags stand until the next call on
/// this thread, so releasing is `ES_CONTINUOUS` on its own.
#[cfg(windows)]
#[allow(unsafe_code)] // The workspace's one FFI call; see this crate's Cargo.toml.
fn apply(on: bool) {
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: the flags are plain values and the call keeps no
    // pointer; zero back means it failed, which is logged and
    // otherwise only leaves the idle timers as they were.
    if unsafe { SetThreadExecutionState(flags) } == 0 {
        tracing::warn!(on, "Windows would not change the call keep-awake state");
    }
}

/// Nowhere else does anything: other systems keep their own
/// call behaviour for now, and the counting above still runs
/// so the hold is never double-counted anywhere.
#[cfg(not(windows))]
fn apply(_on: bool) {}

#[cfg(test)]
mod tests {
    use std::sync::PoisonError;

    use super::{HOLDERS, KeepAwake};

    fn holders() -> usize {
        *HOLDERS.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[test]
    fn holders_are_counted_across_desks_and_never_leak() {
        let start = holders();
        let mut one = KeepAwake::default();
        let mut two = KeepAwake::default();
        // Letting go of a hold never taken changes nothing.
        one.set(false);
        assert_eq!(holders(), start);
        one.set(true);
        assert_eq!(holders(), start + 1);
        // Re-told on every ring/call change: counted once.
        one.set(true);
        assert_eq!(holders(), start + 1);
        // A second account's call holds beside the first, and
        // the first ending does not clear the second's hold.
        two.set(true);
        assert_eq!(holders(), start + 2);
        one.set(false);
        assert_eq!(holders(), start + 1);
        // Dropped mid-call, as an account removed under way
        // drops its desk: the last hold goes with it.
        drop(two);
        assert_eq!(holders(), start);
    }
}
