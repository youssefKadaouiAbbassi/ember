//! `ember.exe` is a console program so that its commands print in a terminal. Its manifest tells
//! Windows 11 24H2 and later not to open a console on a double-click; an older Windows 11 opens one
//! anyway, and ember lets go of it here before the window appears.

/// Detach from the console when ember is its only user, which means Explorer created it for us.
/// Started from a terminal, ember shares the console with the shell and leaves it alone.
#[cfg(windows)]
pub fn hide_if_own() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut pids = [0u32; 2];
    // SAFETY: the buffer is valid for the two entries the call is told it may write.
    let users = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), 2) };
    if users == 1 {
        // SAFETY: no arguments; ember writes nothing to a console it is leaving.
        unsafe { FreeConsole() };
    }
}

#[cfg(not(windows))]
pub fn hide_if_own() {}
