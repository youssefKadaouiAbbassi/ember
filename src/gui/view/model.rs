//! The page of the selected model: what it is doing, its files, and the card's memory.

use super::group::{card, group, quiet, setting, setting_with, size, value};
use super::{choose_file, memory, open_download, scroller};
use crate::events::Step;
use crate::gui::core::ModelInfo;
use crate::gui::state::{AppState, Run};
use rune::{El, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, Callout, ControlSize, CopyButton, Kit, Progress, Switch};
use rune_theme_opencode::icons;

/// Lines of the engine's log a failed start shows.
const LOG_LINES: usize = 6;

/// 65536 as "65,536".
fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn megabytes(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

fn button(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label).variant(variant).control_size(ControlSize::Large)
}

/// The page and its title.
pub fn page(s: &AppState, k: &Kit) -> (String, El) {
    let stray = s.stray();
    let shown = s.selected().and_then(|name| stray.iter().chain(&s.models).find(|m| m.name == name));
    match shown {
        Some(m) => (m.name.clone(), scroller(format!("model:{}", m.name), groups(s, m, k))),
        // the list has not been read yet, or the model that was just added is not in it yet
        None if !s.loaded || !s.models.is_empty() => (String::new(), col()),
        None => ("Models".into(), empty(k)),
    }
}

/// Nothing registered yet: the whole page is the place to drop a file.
fn empty(k: &Kit) -> El {
    let actions = row()
        .gap(8.0)
        .pt(8.0)
        .child(button("Download a model", ButtonVariant::Submit).on_press(open_download).build(k).key("find-model"))
        .child(
            button("Add a file from disk", ButtonVariant::Neutral).on_press(choose_file).build(k).key("add-file:page"),
        );
    col().w_full().px(24.0).pt(8.0).pb(24.0).child(
        col()
            .key("drop-zone")
            .w_full()
            .grow(1.0)
            .center()
            .gap(12.0)
            .radius(k.radius.lg)
            .border(1.0, k.c.border_strong)
            .border_dash(6.0, 5.0)
            .child(icon(&icons::DOWNLOAD, 24.0).color(k.c.icon_muted))
            .child(text("Drop a model here").font(k.ty.body_medium).color(k.c.text_base))
            .child(
                text("A .gguf file from your disk, or find one that fits your card.")
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .wrap(),
            )
            .child(actions),
    )
}

fn groups(s: &AppState, m: &ModelInfo, k: &Kit) -> Vec<El> {
    let mut groups = Vec::new();
    match s.slot(&m.name) {
        Some(Run::Running { overflow: true, .. }) => groups.push(overflowed(k)),
        Some(Run::Failed { error, log, had_draft, .. }) => groups.push(failed(m, error, log, *had_draft, k)),
        Some(Run::Idle | Run::Starting { .. } | Run::Running { .. } | Run::Stopping { .. }) | None => {}
    }
    groups.push(group("Model", status(s, m, k), k));
    // a model that is not registered has no files ember knows of
    if !m.file.is_empty() {
        groups.push(group("Files", files(s, m, k), k));
    }
    groups.extend(memory::details(s, k));
    groups
}

fn stop_button(k: &Kit) -> El {
    button("Stop", ButtonVariant::Neutral).on_press(AppState::press_stop).build(k).key("stop")
}

fn start_button(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    let busy = matches!(s.run, Run::Starting { .. } | Run::Stopping { .. });
    let name = m.name.clone();
    button("Start", ButtonVariant::Submit)
        .disabled(m.missing || busy)
        .on_press(move |s: &mut AppState| s.press_start(&name, false))
        .build(k)
        .key(format!("start:{}", m.name))
}

fn status_row(words: &str, action: Option<El>, k: &Kit) -> El {
    setting("Status", row().gap(16.0).center_y().child(value(words, k).key("status")).children(action), k)
}

/// The rows of the first group, for whatever the model is doing.
fn status(s: &AppState, m: &ModelInfo, k: &Kit) -> Vec<El> {
    match s.slot(&m.name) {
        None | Some(Run::Idle) => {
            let speed = m.measured_tps.map_or_else(|| "not measured".into(), |tps| format!("{tps:.1} tok/s"));
            vec![
                status_row("Not running", Some(start_button(s, m, k)), k),
                setting("Measured speed", value(speed, k), k),
            ]
        }
        Some(Run::Starting { step, progress, .. }) => vec![starting(*step, *progress, k)],
        Some(Run::Stopping { .. }) => vec![status_row("Stopping…", None, k)],
        // the notice above the group has the buttons
        Some(Run::Failed { .. }) => vec![status_row("Not running", None, k)],
        Some(Run::Running { state, live, tps, .. }) => {
            let up = s.up_minutes().map_or_else(String::new, |minutes| format!(" · up {minutes} min"));
            let speed = tps.map_or_else(|| "no answer yet".into(), |tps| format!("{tps:.1} tok/s"));
            let (used, ctx) = live.as_ref().map_or((0, state.ctx), |l| (l.used, l.ctx));
            vec![
                status_row(&format!("Running{up}"), Some(stop_button(k)), k),
                setting("Speed", value(speed, k).key("speed"), k),
                setting("Context", context(used, ctx, k), k),
                setting("Address", address(s, state.port, k), k),
            ]
        }
    }
}

fn starting(step: Step, progress: Option<(u64, u64)>, k: &Kit) -> El {
    let (line, done) = match (step, progress) {
        (Step::FetchingEngine, Some((done, total))) if total > 0 => (
            format!("Fetching the engine… {} of {} MB", megabytes(done), megabytes(total)),
            Some(done as f32 / total as f32),
        ),
        (Step::FetchingEngine, Some((done, _))) => (format!("Fetching the engine… {} MB", megabytes(done)), None),
        (Step::FetchingEngine, None) => ("Fetching the engine…".to_string(), None),
        (Step::LoadingModel | Step::Ready, _) => ("Loading the model…".to_string(), None),
    };
    col()
        .w_full()
        .child(status_row(&line, Some(stop_button(k)), k))
        .child(col().w_full().px(16.0).pt(4.0).pb(16.0).child(Progress::new(done).build(k).label("Starting")))
}

fn context(used: u32, ctx: u32, k: &Kit) -> El {
    let share = if ctx == 0 { 0.0 } else { used as f32 / ctx as f32 };
    row()
        .gap(12.0)
        .center_y()
        .child(col().w(96.0).child(Progress::new(Some(share)).build(k).label("Context used")))
        .child(value(format!("{} of {}", thousands(used), thousands(ctx)), k).key("context"))
}

fn address(s: &AppState, port: u16, k: &Kit) -> El {
    let address = format!("http://127.0.0.1:{port}/v1");
    let copy = CopyButton::new(address.clone())
        .bind(&s.copy, |s: &mut AppState| &mut s.copy)
        .help("Copy the address")
        .build(k)
        .key("copy-url");
    row()
        .gap(8.0)
        .center_y()
        .child(text(address).key("address").font(k.ty.mono).color(k.c.text_muted).nowrap())
        .child(copy)
}

fn files(s: &AppState, m: &ModelInfo, k: &Kit) -> Vec<El> {
    // what an engine loads is settled when it starts
    let busy = matches!(s.slot(&m.name), Some(Run::Starting { .. } | Run::Running { .. } | Run::Stopping { .. }));
    let (images, drafter) = (m.images.is_some(), m.drafter.is_some());
    let mut rows = vec![if m.missing {
        setting("Size", value("file missing", k).color(k.c.danger.fg), k)
    } else {
        setting("Size", value(size(m.size_bytes), k), k)
    }];
    if let Some(file) = &m.found_images {
        let name = m.name.clone();
        let switch = Switch::new(images)
            .key("images")
            .label("Image projector")
            .hide_label()
            .disabled(busy)
            .on_toggle(move |s: &mut AppState| s.set_companions(&name, !images, drafter))
            .build(k);
        rows.push(setting_with("Image projector", file, switch, k));
    }
    if let Some(file) = &m.found_drafter {
        let name = m.name.clone();
        let switch = Switch::new(drafter)
            .key("drafter")
            .label("Drafter")
            .hide_label()
            .disabled(busy)
            .on_toggle(move |s: &mut AppState| s.set_companions(&name, images, !drafter))
            .build(k);
        rows.push(setting_with("Drafter", file, switch, k));
    }
    let name = m.name.clone();
    let remove = button("Remove", ButtonVariant::Danger)
        .on_press(move |s: &mut AppState| s.remove(&name))
        .build(k)
        .key(format!("remove:{}", m.name));
    rows.push(setting("Remove from ember", remove, k));
    rows
}

fn failed(m: &ModelInfo, error: &str, log: &str, had_draft: bool, k: &Kit) -> El {
    let name = m.name.clone();
    let mut callout = Callout::danger().title(format!("The engine stopped: {error}")).action(
        button("Start again", ButtonVariant::Submit)
            .on_press(move |s: &mut AppState| s.press_start(&name, false))
            .build(k)
            .key("retry"),
    );
    if had_draft {
        let name = m.name.clone();
        callout = callout.action(
            button("Start without the drafter", ButtonVariant::Neutral)
                .on_press(move |s: &mut AppState| s.press_start(&name, true))
                .build(k)
                .key("retry-no-draft"),
        );
    }
    let tail: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    if tail.is_empty() {
        return callout.build(k);
    }
    let mut lines = col().w_full().px(16.0).py(12.0).gap(2.0);
    for line in &tail[tail.len().saturating_sub(LOG_LINES)..] {
        lines = lines.child(text(*line).font(k.ty.mono).color(k.c.text_muted).truncate());
    }
    col()
        .w_full()
        .gap(12.0)
        .child(callout.build(k))
        .child(col().w_full().gap(8.0).child(quiet("End of the engine's log", k).ml(16.0)).child(card([lines], k)))
}

fn overflowed(k: &Kit) -> El {
    Callout::danger()
        .title("The model overflowed into system RAM. It will be slow and the PC may stutter.")
        .action(button("Stop", ButtonVariant::Danger).on_press(AppState::press_stop).build(k).key("overflow:stop"))
        .build(k)
        .key("overflow")
}
