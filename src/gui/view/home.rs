//! The first page: one model, and the button that starts or stops it.

use super::group::{button, dot, figures, muted, panel, quiet};
use super::memory::about;
use super::{choose_file, look, open_add, picker, transfer};
use crate::events::Step;
use crate::gui::core::ModelInfo;
use crate::gui::state::{AppState, Pace, Run, gb};
use crate::hf;
use rune::{Align, El, ScrollSpec, TextStyle, col, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, Callout, ControlSize, CopyButton, Kit, Progress};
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

pub fn page(s: &AppState, k: &Kit, layer: &mut Vec<El>) -> El {
    let area = col().w_full().grow(1.0).min_h(0.0).items_center();
    let stray = s.stray();
    let shown = s.picked().or(stray.as_ref().filter(|m| Some(m.name.as_str()) == s.selected()));
    let content = match shown {
        Some(m) => hero(s, m, k),
        // the list has not been read yet, or the model that was just added is not in it yet
        None if !s.loaded || !s.models.is_empty() => Vec::new(),
        None => vec![empty(k)],
    };
    let download = s.transfer.as_ref().and_then(|t| transfer::card(t, k));
    // in the middle while there is room, from the top when there is not
    let middle = col().w_full().max_w(640.0).gap(20.0).py(16.0).items_center().children(content).children(download);
    let scroller = col()
        .key("hero")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(24.0)
        .items_center()
        .scroll(ScrollSpec::default())
        .child(spacer())
        .child(middle)
        .child(spacer());
    area.children(picker::build(s, k, layer)).child(scroller)
}

/// Nothing registered yet.
fn empty(k: &Kit) -> El {
    let actions = row()
        .gap(8.0)
        .pt(8.0)
        .child(button("Find a model", ButtonVariant::Submit).on_press(open_add).build(k).key("find-model"))
        .child(
            button("Add a file from disk", ButtonVariant::Neutral).on_press(choose_file).build(k).key("add-file:page"),
        );
    col()
        .key("drop-zone")
        .w_full()
        .h(240.0)
        .center()
        .gap(12.0)
        .radius(12.0)
        .border(1.0, k.c.border_strong)
        .border_dash(6.0, 5.0)
        .child(icon(&icons::DOWNLOAD, 24.0).color(k.c.icon_muted))
        .child(text("Drop a model here").font(k.ty.body_medium).color(k.c.text_base))
        .child(muted("A .gguf file from your disk, or find one that fits your card.", k).wrap())
        .child(actions)
}

/// The state in large letters with a line under it.
fn state_line(title: El, below: String, k: &Kit) -> El {
    col().items_center().gap(4.0).child(title).child(muted(below, k).key("status").wrap().align(Align::Center))
}

fn title(words: impl Into<String>, k: &Kit) -> El {
    text(words.into()).font(figures(TextStyle::new(32.0, 600.0).lh(40.0))).color(k.c.text_base).nowrap()
}

fn hero(s: &AppState, m: &ModelInfo, k: &Kit) -> Vec<El> {
    match s.slot(&m.name) {
        None | Some(Run::Idle) => vec![ready(s, m, k), start_button(s, m, k)],
        Some(Run::Starting { step, progress, .. }) => under_way("Starting", *step, *progress, k),
        Some(Run::Measuring { step, progress, .. }) => under_way("Finding the best drafter", *step, *progress, k),
        Some(Run::Running { state, live, tps, overflow, .. }) => {
            let (used, ctx) = live.as_ref().map_or((0, state.ctx), |l| (l.used, l.ctx));
            let details = row().gap(40.0).child(context(used, ctx, k)).child(address(s, state.port, k));
            let warning = overflow.filter(|mib| *mib > 0).map(|mib| overflowed(mib, k));
            warning.into_iter().chain([running(s, *tps, k), stop_button(k), details]).collect()
        }
        Some(Run::Stopping { .. }) => {
            vec![state_line(title("Stopping", k), "The GPU memory is being freed.".into(), k)]
        }
        Some(Run::Failed { error, log, had_draft, .. }) => vec![failed(m, error, log, *had_draft, k)],
    }
}

/// What Start will do to the card.
fn ready(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    if m.missing {
        return state_line(title("File missing", k), "It was moved or deleted.".into(), k);
    }
    if let Some(why) = s.cannot_start(m) {
        return state_line(title("Cannot start", k), why, k);
    }
    if let Some(other) = s.active_model() {
        let ram = s.forecast(m).filter(|f| f.ram_mib > 0 && !s.is_busy());
        let ram = ram
            .map_or_default(|f| format!(" This one uses {} {} GB of normal RAM.", about(f.ram_grows), gb(f.ram_mib)));
        let words = format!("{} is on the card. Only one model runs at a time.{ram}", hf::split_quant(other).0);
        return state_line(title("Ready to start", k), words, k);
    }
    let free = s.card_free_mib();
    let slow = m.last_tps.filter(|tps| Pace::of(*tps) == Pace::Slow);
    if let Some(tps) = slow {
        let words = format!("Last time: {tps:.0} tok/s, slow. A smaller version will be faster.");
        return state_line(title("Ready to start", k), words, k);
    }
    let last = m.last_tps.map_or_default(|tps| format!("Last time: {tps:.0} tok/s, {}. ", Pace::of(tps).word()));
    let words = s.forecast(m).map_or_else(String::new, |f| {
        if f.ram_mib > 0 {
            let hope = if m.last_tps.is_none() { ". It should still be fast" } else { "" };
            let about = about(f.ram_grows);
            return format!("Uses your GPU and {about} {} GB of normal RAM{hope}", gb(f.ram_mib));
        }
        if f.grows && free.is_none_or(|free| free >= f.mib) {
            return format!("Uses at least {} GB of GPU memory, and more for a longer context", gb(f.mib));
        }
        let guess = if f.estimate { " (estimate)" } else { "" };
        let after = free.map_or_else(String::new, |free| {
            if let Some(left) = free.checked_sub(f.mib) {
                return format!(", leaves {} GB free", gb(left));
            }
            format!(", {} GB more than is free", gb(f.mib - free))
        });
        format!("Uses about {} GB of GPU memory{guess}{after}", gb(f.mib))
    });
    state_line(title("Ready to start", k), format!("{last}{words}"), k)
}

fn running(s: &AppState, tps: Option<f64>, k: &Kit) -> El {
    let up = match s.up_minutes() {
        None | Some(0) => "Running for less than a minute".to_string(),
        Some(minutes) => format!("Running for {minutes} min"),
    };
    let mark = dot(look::ember(k));
    let Some(tps) = tps else {
        let line = row().gap(8.0).center_y().child(mark).child(title("Running", k));
        return state_line(line.key("speed"), format!("{up}, no answer yet"), k);
    };
    let unit = text("tok/s").font(TextStyle::new(17.0, 600.0).lh(24.0)).color(k.c.text_muted).nowrap();
    let speed = row().gap(8.0).items_baseline().child(title(format!("{tps:.1}"), k)).child(unit);
    let pace = match Pace::of(tps) {
        Pace::Fast => "Fast",
        Pace::Usable => "Usable",
        Pace::Slow => "Slow, a smaller version will be faster",
    };
    let below = format!("{pace}. {up}");
    state_line(row().gap(8.0).center_y().child(mark).child(speed).key("speed"), below, k)
}

/// The page's one large button.
fn large(label: &str, variant: ButtonVariant) -> Button {
    let words = label.to_string();
    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::ExtraLarge)
        .label_with(move |_, ink| text(words).font(TextStyle::new(15.0, 500.0).lh(20.0)).color(ink))
}

fn sized(button: El) -> El {
    button.w(200.0).h(look::HERO_BUTTON).radius(10.0)
}

fn stop_button(k: &Kit) -> El {
    sized(large("Stop", ButtonVariant::Neutral).on_press(AppState::press_stop).build(k)).key("stop")
}

fn start_button(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    let name = m.name.clone();
    let start = large("Start", ButtonVariant::Submit)
        .disabled(m.missing || s.is_busy() || s.cannot_start(m).is_some())
        .on_press(move |s: &mut AppState| s.press_start(&name, false))
        .build(k);
    sized(start).key(format!("start:{}", m.name))
}

/// Something that takes a while and that Stop ends.
fn under_way(what: &str, step: Step, progress: Option<(u64, u64)>, k: &Kit) -> Vec<El> {
    let (words, done) = doing(step, progress);
    let bar = col().w(200.0).child(Progress::new(done).build(k).label(what));
    let skip = matches!(step, Step::ComparingEngines { .. }).then(|| {
        button("Skip and start now", ButtonVariant::Neutral)
            .on_press(AppState::skip_comparison)
            .build(k)
            .key("skip-comparison")
    });
    let mut parts = vec![state_line(title(what, k), words, k), bar, stop_button(k)];
    parts.extend(skip);
    parts
}

fn doing(step: Step, progress: Option<(u64, u64)>) -> (String, Option<f32>) {
    match (step, progress) {
        (Step::FetchingEngine, Some((done, total))) if total > 0 => (
            format!("Fetching the engine, {} of {} MB", megabytes(done), megabytes(total)),
            Some(done as f32 / total as f32),
        ),
        (Step::FetchingEngine, Some((done, _))) => (format!("Fetching the engine, {} MB", megabytes(done)), None),
        (Step::FetchingEngine, None) => ("Fetching the engine".to_string(), None),
        (Step::ComparingEngines { at, of }, _) => {
            (format!("Comparing the engines, {at} of {of}. This is done once"), Some((at - 1) as f32 / of as f32))
        }
        (Step::LoadingModel | Step::Ready, _) => ("Loading the model".to_string(), None),
        (Step::FetchingDrafters, Some((done, total))) if total > 0 => {
            (format!("Downloading, {} of {} MB", megabytes(done), megabytes(total)), Some(done as f32 / total as f32))
        }
        (Step::FetchingDrafters, _) => ("Downloading".to_string(), None),
        (Step::FindingDrafters, _) => ("Looking on Hugging Face".to_string(), None),
        (Step::TestingDrafter { at, of }, _) => {
            (format!("Testing {at} of {of} on your GPU"), Some((at - 1) as f32 / of as f32))
        }
    }
}

fn context(used: u32, ctx: u32, k: &Kit) -> El {
    let share = if ctx == 0 { 0.0 } else { used as f32 / ctx as f32 };
    col()
        .w(220.0)
        .gap(6.0)
        .child(quiet(format!("Context, {} of {}", thousands(used), thousands(ctx)), k).key("context"))
        .child(Progress::new(Some(share)).build(k).label("Context used"))
}

fn address(s: &AppState, port: u16, k: &Kit) -> El {
    let address = format!("http://127.0.0.1:{port}/v1");
    let copy = CopyButton::new(address.clone())
        .bind(&s.copy, |s: &mut AppState| &mut s.copy)
        .control_size(ControlSize::Large)
        .help("Copy the address")
        .build(k)
        .key("copy-url");
    let mono = TextStyle { size: 12.0, line_height: 18.0, ..k.ty.mono };
    let line = row()
        .gap(4.0)
        .center_y()
        .child(text(address).key("address").font(mono).color(k.c.text_base).nowrap())
        .child(copy);
    col().child(quiet("Address", k)).child(line)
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
    let mut lines = panel(k).w_full().px(16.0).py(12.0).gap(2.0);
    for line in &tail[tail.len().saturating_sub(LOG_LINES)..] {
        lines = lines.child(text(*line).font(k.ty.mono).color(k.c.text_muted).truncate());
    }
    col()
        .w_full()
        .gap(12.0)
        .child(callout.build(k))
        .child(col().w_full().gap(8.0).child(super::group::heading("End of the engine's log", k)).child(lines))
}

fn overflowed(mib: u64, k: &Kit) -> El {
    Callout::danger()
        .title(format!(
            "{} GB of the model overflowed into system RAM. It will be slow and the PC may stutter.",
            gb(mib)
        ))
        .action(button("Stop", ButtonVariant::Danger).on_press(AppState::press_stop).build(k).key("overflow:stop"))
        .build(k)
        .key("overflow")
}
