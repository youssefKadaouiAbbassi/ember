//! The only place that starts another program. A window has no console, so a helper started the
//! plain way would flash a black console window on Windows; everything here is started hidden.

use std::ffi::OsStr;
use std::process::Command;

/// A helper program whose output ember reads or sends to a file: it never shows a window.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// A program that takes over the terminal ember was started from (opencode's own interface).
pub fn interactive(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

/// Whether ember has a terminal. The window has none on Windows, and a program started from it the
/// interactive way would open one.
#[cfg(windows)]
pub fn has_terminal() -> bool {
    use windows_sys::Win32::System::Console::GetConsoleProcessList;
    let mut pid = 0;
    // SAFETY: the buffer is valid for the one entry the call is told it may write.
    unsafe { GetConsoleProcessList(&raw mut pid, 1) != 0 }
}

#[cfg(not(windows))]
pub fn has_terminal() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn every_helper_program_goes_through_proc() {
        let mut files = Vec::new();
        sources(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut files);
        assert!(files.len() > 5, "the scan found the sources");
        let needle = concat!("Command::", "new(");
        let offenders: Vec<_> = files
            .iter()
            .filter(|f| !f.ends_with("proc.rs"))
            .filter(|f| std::fs::read_to_string(f).unwrap().contains(needle))
            .collect();
        assert!(offenders.is_empty(), "start programs through proc::command: {offenders:?}");
    }
}
