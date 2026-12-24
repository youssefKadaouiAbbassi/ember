//! The window of `ember-setup.exe`: what will happen, one switch and an Install button.

use super::view::{look, setup as view};
use crate::install;
use anyhow::{Result, anyhow};
use rune::{App, AppHandle, AppSpec, CloseResponse, Titlebar, Tx};
use std::sync::OnceLock;

const SIZE: (f32, f32) = (440.0, 400.0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Installing,
    Failed(String),
}

pub struct Setup {
    pub phase: Phase,
    /// Put a shortcut on the desktop too.
    pub desktop: bool,
    /// ember is installed already and will be replaced.
    pub replaces: bool,
}

static APP: OnceLock<AppHandle<Setup>> = OnceLock::new();

/// A named state for screenshots and tests.
type Scene = (&'static str, fn(&mut Setup));

pub const SCENES: &[Scene] = &[
    ("ready", |_| {}),
    ("replaces", |s| s.replaces = true),
    ("installing", |s| s.phase = Phase::Installing),
    ("failed", |s| s.phase = Phase::Failed("running ember processes did not exit".into())),
];

impl Setup {
    pub fn new() -> Setup {
        Setup { phase: Phase::Ready, desktop: false, replaces: install::is_installed() }
    }

    pub fn toggle_desktop(&mut self) {
        self.desktop = !self.desktop;
    }

    /// Install was pressed. True when the work has to be started: a second press does nothing.
    pub fn begin(&mut self) -> bool {
        let begins = self.phase != Phase::Installing;
        self.phase = Phase::Installing;
        begins
    }
}

pub fn press_install(s: &mut Setup, _: &mut Tx) {
    let (true, Some(app)) = (s.begin(), APP.get()) else { return };
    let (app, back, desktop) = (app.clone(), app.clone(), s.desktop);
    let spawned = rune::task::spawn("ember-setup", move || {
        let done = install::install_from_this_setup(desktop);
        app.update(move |s, tx| match done {
            Ok(()) => tx.quit(),
            Err(why) => s.phase = Phase::Failed(format!("{why:#}")),
        });
    });
    if let Err(why) = spawned {
        back.update(move |s, _| s.phase = Phase::Failed(why.to_string()));
    }
}

/// `install`: begin without waiting for the button, which was pressed in ember already.
pub fn run(install: bool, args: Vec<String>) -> Result<()> {
    let headless = super::headless(&args);
    let spec = AppSpec::<Setup> {
        scenes: SCENES,
        min_size: Some(SIZE),
        ..AppSpec::new("Install ember", SIZE, Setup::new, |s, cx| view::root(s, &look::kit(cx.system_dark())))
    };
    let mut app = App::new(spec).args(args).titlebar(Titlebar::new(look::TITLE_BAR));
    if !headless {
        #[cfg(windows)]
        {
            app = app.on_window(super::icon::dress);
        }
        // ending it halfway would leave half an ember
        app =
            app.on_close_request(|s: &mut Setup, _| {
                if s.phase == Phase::Installing { CloseResponse::Defer } else { CloseResponse::Close }
            })
            .on_close(|_, tx| tx.quit());
        let handle = app.handle();
        let _ = APP.set(handle.clone());
        if install {
            handle.update(press_install);
        }
    }
    app.try_run().map_err(|e| anyhow!("the setup window could not open: {e}"))
}
