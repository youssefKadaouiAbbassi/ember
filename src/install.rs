//! ember as an installed Windows program: Rune's installer copies it to the user's `Programs`
//! folder and lists it in the Start menu and in Installed apps. This adds what ember needs on
//! top when it is uninstalled: the model is stopped, and the user decides about the downloads.

use anyhow::{Context, Result};
use std::path::Path;

/// What ember writes in its own folder. Model files added from elsewhere are not in it.
const OWN: [&str; 6] = ["engines", "models", "logs", "tune", "config.json", "state.json"];

/// Deletes what ember downloaded and noted in `home`, and `home` itself when nothing else is in it.
#[cfg_attr(not(any(windows, test)), expect(dead_code, reason = "only Windows has an uninstaller"))]
fn delete_downloads(home: &Path) -> Result<()> {
    for name in OWN {
        let path = home.join(name);
        let Ok(kind) = std::fs::symlink_metadata(&path) else { continue };
        let done = if kind.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        done.with_context(|| format!("cannot delete {}", path.display()))?;
    }
    // refused when the user keeps something of their own there, which is right
    std::fs::remove_dir(home).ok();
    Ok(())
}

/// Installs or uninstalls ember and ends the process when it was started for that.
#[cfg(not(windows))]
pub fn run_if_asked() {}

#[cfg(windows)]
pub use windows::run_if_asked;

#[cfg(windows)]
mod windows {
    use super::delete_downloads;
    use crate::{gui, paths, run};
    use rune_update::win_install::{ProductSpec, installed_root, run_if_asked_with_product};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDCANCEL, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNOCANCEL, MessageBoxW,
    };

    fn product() -> ProductSpec {
        let mut spec = ProductSpec::new("ember", gui::INSTANCE, "ember.exe", env!("CARGO_PKG_VERSION")).with_scheme("");
        spec.homepage = env!("CARGO_PKG_REPOSITORY").into();
        spec.protected_data_dirs = vec![paths::home()];
        spec
    }

    pub fn run_if_asked() {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if args.first().is_some_and(|a| a == "--uninstall") && installed_root(&product()).is_some() {
            before_uninstall(args.iter().any(|a| a == "--quiet"));
        }
        run_if_asked_with_product(|| Some(product()), || None);
    }

    /// Stops the model and asks about the downloads. Ends the process when the user cancels.
    fn before_uninstall(quiet: bool) {
        let answer = if quiet {
            None
        } else {
            Some(message(
                "Also delete the models and the engine that ember downloaded?\n\n\
                 Yes: delete them.\nNo: keep them for the next install.\n\n\
                 Model files you added from other folders are never deleted.",
                MB_YESNOCANCEL | MB_ICONQUESTION,
            ))
        };
        if answer == Some(IDCANCEL) {
            std::process::exit(0);
        }
        let stopped = run::stop().map(|_| ());
        let cleared = if answer == Some(IDYES) { delete_downloads(&paths::home()) } else { Ok(()) };
        if let Err(why) = stopped.and(cleared)
            && !quiet
        {
            message(&format!("ember is uninstalled, but not everything could be cleared: {why:#}"), MB_ICONERROR);
        }
    }

    fn message(words: &str, style: u32) -> i32 {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (words, title) = (wide(words), wide("Uninstall ember"));
        // SAFETY: both strings end with a zero and live until the call returns; no owner window.
        unsafe { MessageBoxW(std::ptr::null_mut(), words.as_ptr(), title.as_ptr(), style | MB_SETFOREGROUND) }
    }
}

#[cfg(test)]
mod tests {
    use super::delete_downloads;
    use std::fs;

    #[test]
    fn uninstalling_deletes_the_downloads_and_nothing_of_the_users() {
        let home = std::env::temp_dir().join(format!("ember-uninstall-{}", std::process::id()));
        fs::create_dir_all(home.join("models/owner--Muse")).unwrap();
        fs::create_dir_all(home.join("engines/b1")).unwrap();
        fs::write(home.join("models/owner--Muse/a.gguf"), "x").unwrap();
        fs::write(home.join("config.json"), "{}").unwrap();
        fs::write(home.join("notes.txt"), "mine").unwrap();
        delete_downloads(&home).unwrap();
        let left: Vec<_> = fs::read_dir(&home).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["notes.txt"]);
        fs::remove_file(home.join("notes.txt")).unwrap();
        delete_downloads(&home).unwrap();
        assert!(!home.exists());
    }
}
