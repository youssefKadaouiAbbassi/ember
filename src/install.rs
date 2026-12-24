//! ember as an installed Windows program: Rune's installer copies it to the user's `Programs`
//! folder and lists it in the Start menu and in Installed apps. This adds what ember needs on
//! top when it is uninstalled: the model is stopped, and the user decides about the downloads.

use anyhow::{Context, Result};
use std::path::Path;

#[cfg(not(windows))]
pub use elsewhere::*;
#[cfg(windows)]
pub use windows::*;

/// What ember writes in its own folder. Model files added from elsewhere are not in it.
const OWN: [&str; 7] = ["engines", "models", "logs", "tune", "update", "config.json", "state.json"];

/// Why the setup failed, out of all it printed: graphics drivers print there too.
#[cfg_attr(not(any(windows, test)), expect(dead_code, reason = "only Windows has a setup"))]
fn reason(printed: &str) -> &str {
    let said = printed.lines().rev().find_map(|line| line.trim().strip_prefix("error: "));
    said.unwrap_or("the setup ended without saying why")
}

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

/// ember is only ever installed on Windows; elsewhere it is a program one runs.
#[cfg(not(windows))]
mod elsewhere {
    use anyhow::{Result, bail};
    use std::path::Path;

    pub fn run_if_asked() {}
    pub fn is_setup() -> bool {
        false
    }
    pub fn is_installed() -> bool {
        false
    }
    pub fn runs_installed() -> bool {
        false
    }
    pub fn install_from_this_setup(_: bool) -> Result<()> {
        bail!("this setup is for Windows")
    }
    pub fn replace_with(_: &Path) -> Result<()> {
        bail!("updates are for the ember that is installed on Windows")
    }
}

#[cfg(windows)]
mod windows {
    use super::{delete_downloads, reason};
    use crate::{gui, paths, proc, run};
    use anyhow::{Context, Result, anyhow, bail};
    use rune_update::win_install::{
        ProductSpec, installed_root, read_overlay_from_path, run_if_asked_with_product, same_path,
    };
    use std::path::Path;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDCANCEL, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_SETFOREGROUND, MB_YESNOCANCEL, MessageBoxW,
    };

    fn product() -> ProductSpec {
        let mut spec = ProductSpec::new("ember", gui::INSTANCE, "ember.exe", env!("CARGO_PKG_VERSION")).with_scheme("");
        spec.homepage = env!("CARGO_PKG_REPOSITORY").into();
        spec.protected_data_dirs = vec![paths::home()];
        spec
    }

    /// This exe is `ember-setup.exe`: it carries ember inside it.
    pub fn is_setup() -> bool {
        std::env::current_exe().is_ok_and(|exe| read_overlay_from_path(&exe).is_ok_and(|inside| inside.is_some()))
    }

    pub fn is_installed() -> bool {
        installed_root(&product()).is_some()
    }

    /// This is the installed ember, not an `ember.exe` that was put somewhere by hand.
    pub fn runs_installed() -> bool {
        let here = std::env::current_exe().ok();
        let here = here.as_deref().and_then(Path::parent);
        installed_root(&product()).zip(here).is_some_and(|(root, here)| same_path(&root, here))
    }

    /// Installs quietly in a process of its own, because Rune's installer ends the one it runs in,
    /// and opens the installed ember.
    pub fn install_from_this_setup(desktop_shortcut: bool) -> Result<()> {
        let mut setup = proc::command(std::env::current_exe()?);
        setup.args(["--install-windows", "--no-launch"]).args(desktop_shortcut.then_some("--desktop-shortcut"));
        let done = setup.stdin(Stdio::null()).output()?;
        if !done.status.success() {
            bail!("{}", reason(&String::from_utf8_lossy(&done.stderr)));
        }
        let root = installed_root(&product()).ok_or_else(|| anyhow!("Windows does not list it as installed"))?;
        quiet(&root.join("ember.exe")).spawn().context("it is installed, but did not open")?;
        Ok(())
    }

    /// Starts a downloaded setup that closes this ember, replaces it and opens the new one.
    pub fn replace_with(setup: &Path) -> Result<()> {
        quiet(setup).args(["setup-window", "--install"]).spawn()?;
        Ok(())
    }

    fn quiet(program: &Path) -> Command {
        let mut command = proc::command(program);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command
    }

    /// Installs or uninstalls ember and ends the process when it was started for that. A setup
    /// that was double-clicked opens its window instead.
    pub fn run_if_asked() {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if args.first().is_some_and(|a| a == "--uninstall") && installed_root(&product()).is_some() {
            before_uninstall(args.iter().any(|a| a == "--quiet"));
        }
        if !args.is_empty() {
            run_if_asked_with_product(|| Some(product()), || None);
        }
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
    use super::{delete_downloads, reason};
    use std::fs;

    #[test]
    fn the_reason_is_the_setups_own_line() {
        let printed = "driver: warning\r\nerror: Access denied. (os error 5)\r\ndriver: bye\r\n";
        assert_eq!(reason(printed), "Access denied. (os error 5)");
        assert_eq!(reason("driver: warning\n"), "the setup ended without saying why");
    }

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
