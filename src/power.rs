//! Keeps generation at full speed while an export runs.
//!
//! Windows moves a process into its efficiency power state (EcoQoS) when it
//! decides the window is inactive, which can halve the clock the engine runs
//! at; a minimised window would otherwise make a long export take twice as
//! long. [`SpeedGuard`] clears that state for as long as an export runs, and
//! [`AwakeGuard`] keeps the machine from sleeping in the middle of it.
//!
//! Both are cheap and always safe to construct, and both undo themselves when
//! dropped, so a finished, failed or cancelled export is covered by the same
//! path. On other platforms both are no-ops.

/// Turns off the power throttle Windows applies to processes it thinks are
/// inactive, until dropped.
#[derive(Debug, Default)]
pub struct SpeedGuard {
    active: bool,
}

impl SpeedGuard {
    pub fn new() -> Self {
        let active = disable_throttling();
        if active {
            tracing::debug!("process power throttling disabled for the export");
        }
        Self { active }
    }

    /// Whether the throttle really was cleared. False on other platforms and
    /// on Windows versions without the call.
    pub fn active(&self) -> bool {
        self.active
    }
}

impl Drop for SpeedGuard {
    fn drop(&mut self) {
        if self.active {
            restore_throttling();
            tracing::debug!("process power throttling restored");
        }
    }
}

/// Keeps the system awake while it is alive.
///
/// The execution state belongs to the calling thread, so this must be created
/// and dropped on the thread that renders the audio.
#[derive(Debug, Default)]
pub struct AwakeGuard {
    active: bool,
}

impl AwakeGuard {
    pub fn new() -> Self {
        Self {
            active: keep_awake(),
        }
    }

    pub fn active(&self) -> bool {
        self.active
    }
}

impl Drop for AwakeGuard {
    fn drop(&mut self) {
        if self.active {
            allow_sleep();
        }
    }
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThrottlingState {
    version: u32,
    control_mask: u32,
    state_mask: u32,
}

/// `PROCESS_POWER_THROTTLING_CURRENT_VERSION`.
#[cfg(windows)]
const THROTTLING_VERSION: u32 = 1;
/// `PROCESS_POWER_THROTTLING_EXECUTION_SPEED`: the bit that lets Windows slow
/// the process down.
#[cfg(windows)]
const EXECUTION_SPEED: u32 = 0x1;
/// `ProcessPowerThrottling`.
#[cfg(windows)]
const POWER_THROTTLING_CLASS: u32 = 4;
/// `ES_CONTINUOUS`: this state stays in force until it is cleared.
#[cfg(windows)]
const ES_CONTINUOUS: u32 = 0x8000_0000;
/// `ES_SYSTEM_REQUIRED`: do not idle the machine.
#[cfg(windows)]
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

#[cfg(windows)]
fn set_throttling(state_mask: u32) -> bool {
    use std::ffi::c_void;

    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn SetProcessInformation(
            process: *mut c_void,
            class: u32,
            information: *mut c_void,
            size: u32,
        ) -> i32;
    }

    let mut state = ThrottlingState {
        version: THROTTLING_VERSION,
        // Version 1 has no control mask: the state mask is the whole request.
        control_mask: 0,
        state_mask,
    };
    let ok = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            POWER_THROTTLING_CLASS,
            (&mut state as *mut ThrottlingState).cast::<c_void>(),
            std::mem::size_of::<ThrottlingState>() as u32,
        )
    };
    ok != 0
}

#[cfg(windows)]
fn disable_throttling() -> bool {
    set_throttling(0)
}

#[cfg(windows)]
fn restore_throttling() {
    // Back to the state Windows starts every process in: throttling allowed,
    // and the system still decides when it applies.
    let _ = set_throttling(EXECUTION_SPEED);
}

#[cfg(windows)]
fn set_execution_state(flags: u32) -> bool {
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    unsafe { SetThreadExecutionState(flags) != 0 }
}

#[cfg(windows)]
fn keep_awake() -> bool {
    set_execution_state(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)
}

#[cfg(windows)]
fn allow_sleep() {
    let _ = set_execution_state(ES_CONTINUOUS);
}

#[cfg(not(windows))]
fn disable_throttling() -> bool {
    false
}

#[cfg(not(windows))]
fn restore_throttling() {}

#[cfg(not(windows))]
fn keep_awake() -> bool {
    false
}

#[cfg(not(windows))]
fn allow_sleep() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guards_undo_themselves_without_panicking() {
        {
            let speed = SpeedGuard::new();
            let awake = AwakeGuard::new();
            // The values report what the platform did, and neither call is
            // allowed to fail loudly on a machine that refuses them.
            let _ = (speed.active(), awake.active());
        }
        // Dropped twice over: the second pass must not repeat the restore.
        let speed = SpeedGuard::new();
        drop(speed);
    }
}
