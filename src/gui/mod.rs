//! The window. Everything ember knows lives in the other modules; this tree only shows it.

pub mod console;
mod core;
mod jobs;
mod state;
#[cfg(test)]
mod tests;

use anyhow::{Result, anyhow};
use rune::tok::{self, type_};
use rune::{App, AppSpec, Cx, El, col, text};

/// The name under which a second launch finds the first one.
const INSTANCE: &str = "dev.ember.app";
const SIZE: (f32, f32) = (900.0, 620.0);
const MIN_SIZE: (f32, f32) = (720.0, 520.0);

#[derive(Default)]
struct State;

fn view(_: &State, cx: &mut Cx<State>) -> El {
    let t = tok::theme(cx.system_dark());
    col().w_full().h_full().center().fill(t.bg).child(text("ember").font(type_::TITLE).color(t.text))
}

/// Rune's flags that render or inspect without opening a window.
fn headless(args: &[String]) -> bool {
    args.iter().any(|a| matches!(a.as_str(), "--snap" | "--script" | "--tree" | "--list-scenes"))
}

/// Opens the window and returns when it is closed. `args` are the toolkit's own flags (`--snap` ...).
pub fn run(args: Vec<String>) -> Result<()> {
    // a second launch hands over to the window that is already open
    if !headless(&args) && !rune::single_instance(INSTANCE) {
        return Ok(());
    }
    let spec = AppSpec::<State> { min_size: Some(MIN_SIZE), ..AppSpec::new("ember", SIZE, State::default, view) };
    App::new(spec).args(args).try_run().map_err(|e| anyhow!("the window could not open: {e}"))
}
