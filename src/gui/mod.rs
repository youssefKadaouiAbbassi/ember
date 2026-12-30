//! The window. With no arguments `ember.exe` opens it; everything it does goes through the core.

pub mod console;
mod core;
#[cfg(windows)]
mod icon;
mod jobs;
mod scenes;
pub mod setup;
mod state;
#[cfg(test)]
mod tests;
mod tray;
mod view;

use self::core::RealCore;
use anyhow::{Result, anyhow};
use rune::{App, AppHandle, AppSpec, CloseResponse, Titlebar, Tx};
use state::{AppState, JobSink, Msg, Next};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tray::TraySlot;

pub const INSTANCE: &str = "dev.ember.app";
const SIZE: (f32, f32) = (900.0, 620.0);
const MIN_SIZE: (f32, f32) = (720.0, 520.0);
/// How often the card and the engine are read while the window shows them.
const TICK: Duration = Duration::from_secs(2);
/// How often ember looks for a newer ember and a newer engine while it is open.
const LOOK: Duration = Duration::from_hours(6);

/// The running app, for what happens outside a view: job results and the tray icon.
static APP: OnceLock<AppHandle<AppState>> = OnceLock::new();
static TRAY: TraySlot = TraySlot::new();

/// Rune's own flags that render or inspect without opening a window.
fn headless(args: &[String]) -> bool {
    args.iter().any(|a| matches!(a.as_str(), "--snap" | "--script" | "--tree" | "--list-scenes"))
}

/// A fresh reading is due `TICK` after the last one was asked for.
pub fn tick_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|at| now.duration_since(at) >= TICK)
}

/// The same for updates.
pub fn look_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|at| now.duration_since(at) >= LOOK)
}

/// Carries out what the state decided.
pub fn act(s: &mut AppState, next: Next, tx: &mut Tx) {
    match next {
        Next::Nothing => {}
        Next::Quit => {
            TRAY.clear();
            tx.quit();
        }
        Next::HideToTray => {
            let Some(app) = APP.get() else {
                // drawn headless: there is no tray to go to
                tx.close_window();
                return;
            };
            let model = s.active_model().unwrap_or_default().to_string();
            match TRAY.put(app.clone(), &model) {
                Ok(()) => tx.close_window(),
                Err(why) => {
                    s.shown();
                    s.say(format!("The window stays open: no tray icon could be made ({why})."));
                }
            }
        }
    }
}

/// Brings the window back from the tray.
pub fn show(app: &AppHandle<AppState>) {
    app.open();
    app.update(|s, _| leave_tray(s));
}

fn leave_tray(s: &mut AppState) {
    s.shown();
    s.refresh();
    TRAY.clear();
}

fn deliver(app: &AppHandle<AppState>, msg: Msg) {
    let back = app.clone();
    app.update(move |s, tx| {
        s.now_unix = crate::run::now_unix();
        let next = s.apply(msg, Instant::now());
        act(s, next, tx);
        // the model went away while only the tray icon stood for it: say so in the window
        if s.in_tray && s.active_model().is_none() && next == Next::Nothing {
            s.shown();
            TRAY.clear();
            back.open();
        }
    });
}

/// Every job runs on a worker thread and reports back through `deliver`.
fn sink(app: AppHandle<AppState>) -> JobSink {
    Arc::new(move |job| {
        let worker = app.clone();
        let spawned = rune::task::spawn("ember-job", move || {
            jobs::run_job(&RealCore, job, &|msg| deliver(&worker, msg));
        });
        if let Err(why) = spawned {
            app.update(move |s, _| s.say(format!("ember could not start a background job: {why}")));
        }
    })
}

fn poll(s: &mut AppState, _: f64, tx: &mut Tx) -> bool {
    let now = Instant::now();
    if s.ticks.asked.is_none() {
        s.ticks.asked = Some(now);
        s.now_unix = crate::run::now_unix();
        s.refresh();
    } else if (tx.window_visible() || s.in_tray) && tick_due(s.ticks.asked, now) {
        s.ticks.asked = Some(now);
        // while only the tray icon shows, all that matters is whether the engine is still there
        if s.in_tray { s.watch() } else { s.tick() }
    }
    if look_due(s.ticks.looked, now) {
        s.ticks.looked = Some(now);
        s.look_for_updates();
    }
    tx.wake_after(TICK);
    // what a job finds arrives through `deliver`, which redraws by itself
    false
}

fn close_request(s: &mut AppState, _: &mut Tx) -> CloseResponse {
    if s.close_requested() { CloseResponse::Close } else { CloseResponse::Defer }
}

/// The window is gone. Unless a tray icon stands for it, so is ember.
fn closed(s: &mut AppState, tx: &mut Tx) {
    if !s.in_tray {
        TRAY.clear();
        tx.quit();
    }
}

/// ember was launched again while it runs: the window comes forward (Rune's default).
fn reopened(s: &mut AppState, _: bool, _: &mut Tx) -> bool {
    if s.in_tray {
        leave_tray(s);
    }
    false
}

/// The state behind screenshots and scripts: it draws, and its jobs go nowhere.
fn idle_state() -> AppState {
    AppState::new(Arc::new(|_| {}))
}

pub fn run(args: Vec<String>) -> Result<()> {
    let headless = headless(&args);
    if !headless && !rune::single_instance(INSTANCE) {
        return Ok(());
    }
    let spec = AppSpec::<AppState> {
        min_size: Some(MIN_SIZE),
        scenes: scenes::ALL,
        poll: if headless { None } else { Some(poll) },
        ..AppSpec::new("ember", SIZE, idle_state, view::root)
    };
    let mut app = App::new(spec).args(args).titlebar(Titlebar::new(view::look::TITLE_BAR)).app_id(INSTANCE);
    if !headless {
        #[cfg(windows)]
        {
            icon::name_process(INSTANCE);
            app = app.on_window(icon::dress);
        }
        let handle = app.handle();
        app = app
            .with_state(AppState::new(sink(handle.clone())))
            // not `release_gpu_when_closed`: at the pinned Rune it also frees the layout, and the
            // first update that reaches the hidden window then panics, taking the tray icon along
            .keep_running()
            .on_close_request(close_request)
            .on_close(closed)
            .on_reopen(reopened);
        // only one window is ever made, so the slot is empty here
        let _ = APP.set(handle);
    }
    let result = app.try_run().map_err(|e| anyhow!("the window could not open: {e}"));
    TRAY.clear();
    result
}
