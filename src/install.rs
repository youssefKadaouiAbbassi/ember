//! ember as an installed program. On Windows Rune's installer copies it to the user's `Programs`
//! folder and lists it in the Start menu and in Installed apps. This adds what ember needs on
//! top when it is uninstalled: the model is stopped, and the user decides about the downloads.

use anyhow::{Context, Result};
use std::fs::File;
use std::path::Path;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

#[cfg(not(windows))]
pub use elsewhere::*;
#[cfg(windows)]
pub use windows::*;

/// What ember writes in its own folder. Model files added from elsewhere are not in it.
const OWN: [&str; 13] = [
    "engines",
    "flyx",
    "models",
    "logs",
    "tune",
    "update",
    "config.json",
    "state.json",
    "stopped.json",
    "download.json",
    "config.lock",
    "engines.lock",
    "start.lock",
];

/// Puts a program into an archive as `ember.exe`, the way Rune's installer takes it.
#[cfg_attr(not(any(windows, test)), expect(dead_code, reason = "only Windows has a setup"))]
fn pack(program: &Path, archive: &Path) -> Result<()> {
    // it is unpacked again at once
    let as_it_is = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut zip = ZipWriter::new(File::create(archive)?);
    zip.start_file("ember.exe", as_it_is)?;
    std::io::copy(&mut File::open(program)?, &mut zip)?;
    zip.finish()?.sync_all()?;
    Ok(())
}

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

/// On a Mac ember is `ember.app` and on Linux an `AppImage`: one thing the user put somewhere, which
/// an update replaces where it is.
#[cfg(not(windows))]
mod elsewhere {
    use crate::{paths, proc};
    use anyhow::{Context, Result, bail};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    pub fn run_if_asked() {}
    pub fn is_setup() -> bool {
        false
    }
    pub fn is_installed() -> bool {
        false
    }
    pub fn install_from_this_setup(_: bool) -> Result<()> {
        bail!("this setup is for Windows")
    }

    /// The app or the `AppImage` this ember runs from. None: a plain program, put there by hand.
    fn package() -> Option<PathBuf> {
        if cfg!(target_os = "macos") {
            let exe = std::env::current_exe().ok()?;
            exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
        } else {
            let var = |name| std::env::var_os(name).map(PathBuf::from);
            own_appimage(&std::env::current_exe().ok()?, var("APPIMAGE")?, &var("APPDIR")?)
        }
    }

    /// A program started from another `AppImage`, a terminal or an editor, inherits that one's
    /// variables: they are only ember's when it runs from the unpacked `folder` they name.
    fn own_appimage(exe: &Path, image: PathBuf, folder: &Path) -> Option<PathBuf> {
        let folder = folder.canonicalize().ok()?;
        exe.canonicalize().ok()?.starts_with(folder).then_some(image)
    }

    pub fn runs_installed() -> bool {
        package().is_some()
    }

    /// Puts the downloaded version in the place of this one and opens it once this ember has ended.
    pub fn replace_with(download: &Path) -> Result<()> {
        let old = package().context("this ember was not installed from a package")?;
        // complete beside the old one first, so that what is there always works
        let new = old.with_extension("new");
        if cfg!(target_os = "macos") {
            std::fs::remove_dir_all(&new).ok();
            unpack_dmg(download, &new)?;
            swap_folder(&old, &new)?;
            reopen(proc::command("open").arg(&old))
        } else {
            unpack_appimage(download, &new)?;
            std::fs::rename(&new, &old).with_context(|| format!("cannot replace {}", old.display()))?;
            reopen(&mut proc::command(&old))
        }
    }

    fn unpack_appimage(download: &Path, new: &Path) -> Result<()> {
        std::fs::copy(download, new).with_context(|| cannot_write(new))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    }

    fn unpack_dmg(download: &Path, new: &Path) -> Result<()> {
        let disk = paths::home().join("update").join("disk");
        std::fs::create_dir_all(&disk)?;
        let attach = ["attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"];
        done(proc::command("hdiutil").args(attach).arg(&disk).arg(download))?;
        let copied =
            done(proc::command("ditto").arg(disk.join("ember.app")).arg(new)).with_context(|| cannot_write(new));
        done(proc::command("hdiutil").args(["detach", "-quiet"]).arg(&disk)).ok();
        copied
    }

    fn cannot_write(new: &Path) -> String {
        let folder = new.parent().unwrap_or(new).display();
        format!("cannot write to {folder}; move ember to a folder of yours or to Applications")
    }

    /// A folder cannot replace another in one step: the old one waits aside until the new one is there.
    fn swap_folder(old: &Path, new: &Path) -> Result<()> {
        let aside = old.with_extension("old");
        std::fs::remove_dir_all(&aside).ok();
        std::fs::rename(old, &aside).with_context(|| format!("cannot replace {}", old.display()))?;
        if let Err(why) = std::fs::rename(new, old) {
            std::fs::rename(&aside, old).ok();
            return Err(why).with_context(|| format!("cannot replace {}", old.display()));
        }
        std::fs::remove_dir_all(&aside).ok();
        Ok(())
    }

    fn done(command: &mut Command) -> Result<()> {
        let out = command.stdin(Stdio::null()).output()?;
        if !out.status.success() {
            bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    /// Only one ember runs at a time: the new one is started when this process is gone.
    fn reopen(command: &mut Command) -> Result<()> {
        let mut wait = proc::command("sh");
        wait.args(["-c", "while kill -0 \"$0\" 2>/dev/null; do sleep 0.2; done; exec \"$@\""]);
        wait.arg(std::process::id().to_string()).arg(command.get_program()).args(command.get_args());
        wait.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::{own_appimage, swap_folder};
        use std::fs;

        #[test]
        fn another_programs_appimage_is_not_embers() {
            let exe = std::env::current_exe().unwrap();
            let image = std::path::PathBuf::from("/apps/Some.AppImage");
            assert_eq!(own_appimage(&exe, image.clone(), exe.parent().unwrap()), Some(image.clone()));
            assert_eq!(own_appimage(&exe, image.clone(), &exe.with_extension("gone")), None);
            assert_eq!(own_appimage(&exe, image, &std::env::temp_dir().join("..").join("usr")), None);
        }

        #[test]
        fn the_new_app_takes_the_place_of_the_old_one() {
            let dir = std::env::temp_dir().join(format!("ember-swap-{}", std::process::id()));
            let (old, new) = (dir.join("ember.app"), dir.join("ember.new"));
            for (folder, text) in [(&old, "1"), (&new, "2")] {
                fs::create_dir_all(folder).unwrap();
                fs::write(folder.join("version"), text).unwrap();
            }
            swap_folder(&old, &new).unwrap();
            assert_eq!(fs::read_to_string(old.join("version")).unwrap(), "2");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing is left beside it");
            assert!(swap_folder(&old, &new).is_err(), "there is no new one now");
            assert!(old.is_dir(), "and the old one is still there");
            fs::remove_dir_all(&dir).unwrap();
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{delete_downloads, pack, reason};
    use crate::{gui, paths, proc, run};
    use anyhow::{Context, Result, anyhow, bail};
    use rune_update::win_install::{ProductSpec, installed_root, run_if_asked_with_product, same_path};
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

    /// This exe is `ember-setup.exe`, or `ember-setup (1).exe`: ember itself, under the name by which it
    /// installs a copy of itself.
    pub fn is_setup() -> bool {
        let exe = std::env::current_exe().unwrap_or_default();
        exe.file_name().is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with("ember-setup"))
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
        let this = std::env::current_exe()?;
        let archive = std::env::temp_dir().join(format!("ember-setup-{}.zip", std::process::id()));
        pack(&this, &archive).with_context(|| format!("cannot write {}", archive.display()))?;
        let mut setup = proc::command(&this);
        setup.args(["--install-windows", "--no-launch", "--payload"]).arg(&archive);
        let done = setup.args(desktop_shortcut.then_some("--desktop-shortcut")).stdin(Stdio::null()).output();
        std::fs::remove_file(&archive).ok();
        let done = done?;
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
    use super::{delete_downloads, pack, reason};
    use std::fs;
    use std::io::Read;

    #[test]
    fn the_setup_packs_a_program_as_ember_exe() {
        let dir = std::env::temp_dir().join(format!("ember-pack-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (program, archive) = (dir.join("ember-setup (1).exe"), dir.join("a.zip"));
        fs::write(&program, "MZ the program").unwrap();
        pack(&program, &archive).unwrap();
        let mut zip = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
        assert_eq!(zip.len(), 1);
        let mut inside = String::new();
        zip.by_name("ember.exe").unwrap().read_to_string(&mut inside).unwrap();
        assert_eq!(inside, "MZ the program");
        fs::remove_dir_all(&dir).unwrap();
    }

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
        for own in ["config.json", "config.lock", "engines.lock", "start.lock", "stopped.json"] {
            fs::write(home.join(own), "{}").unwrap();
        }
        fs::write(home.join("notes.txt"), "mine").unwrap();
        delete_downloads(&home).unwrap();
        let left: Vec<_> = fs::read_dir(&home).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["notes.txt"]);
        fs::remove_file(home.join("notes.txt")).unwrap();
        delete_downloads(&home).unwrap();
        assert!(!home.exists());
    }
}
