//! The Models page: one card per model, drawn for whatever its slot is doing.

use super::theme::{
    self, EYEBROW, FIGURE, NUMBER, TITLE, accent, accent_text, action, card, chip_with, quant, quiet, size, status,
};
use super::{open_page, scroller};
use crate::events::Step;
use crate::gui::core::ModelInfo;
use crate::gui::state::{AppState, Page, Run};
use crate::hf;
use crate::paths::State;
use crate::server::Live;
use rune::{El, FileDialogOptions, Tx, col, el, icon, row, text};
use rune_kit::{ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Menu, MenuItem, Progress};
use rune_theme_opencode::icons;

/// Lines of the engine's log a failed row shows.
const LOG_LINES: usize = 6;

fn choose_file(_: &mut AppState, tx: &mut Tx) {
    let mut options = FileDialogOptions::new().filter("GGUF model", &["gguf"]);
    options.title = "Add a model file".into();
    tx.open_file::<AppState>(options, |s, result, _| s.file_chosen(result.map_err(|e| e.0)));
}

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

/// The slot, when it is busy with this model.
fn slot<'a>(s: &'a AppState, name: &str) -> Option<&'a Run> {
    let owner = match &s.run {
        Run::Idle => None,
        Run::Starting { model, .. }
        | Run::Running { model, .. }
        | Run::Stopping { model, .. }
        | Run::Failed { model, .. } => Some(model.as_str()),
    };
    (owner == Some(name)).then_some(&s.run)
}

/// A model that runs but is not registered (started from the command line, then removed):
/// it still gets a row, so Stop is always there.
fn stray(s: &AppState) -> Option<ModelInfo> {
    let name = s.active_model()?;
    if s.models.iter().any(|m| m.name == name) {
        return None;
    }
    Some(ModelInfo {
        name: name.to_string(),
        file: String::new(),
        size_bytes: 0,
        images: None,
        drafter: None,
        found_images: None,
        found_drafter: None,
        measured_tps: None,
        missing: false,
        downloaded: false,
    })
}

/// A card's top line: a tile, the name with its quantisation, what is under it, and the actions.
fn header(name: &str, under: El, k: &Kit, live: bool) -> El {
    let (base, version) = hf::split_quant(name);
    let mut title =
        row().w_full().gap(8.0).items_center().child(text(base).font(TITLE).color(k.c.text_base).truncate().shrink());
    if let Some(version) = version {
        title = title.child(quant(version, k));
    }
    let (fill, ink) = if live { (accent(k).alpha(0.16), accent(k)) } else { (k.c.layer_02, k.c.icon_muted) };
    let badge = el().size(40.0, 40.0).radius(11.0).center().fill(fill).child(icon(&icons::CUBE, 20.0).color(ink));
    row()
        .w_full()
        .gap(14.0)
        .items_center()
        .child(badge)
        .child(col().grow(1.0).min_w(0.0).gap(8.0).child(title).child(under))
}

fn row_card(m: &ModelInfo, k: &Kit) -> El {
    card(col(), k).key(format!("row:{}", m.name)).padding(16.0).gap(14.0)
}

fn stop_button(k: &Kit) -> El {
    action("Stop", &theme::STOP, ButtonVariant::Neutral).on_press(AppState::press_stop).build(k).key("stop")
}

pub fn page(s: &AppState, k: &Kit, layer: &mut Vec<El>) -> El {
    let page = scroller("models", s);
    if !s.loaded {
        return page;
    }
    let stray = stray(s);
    if s.models.is_empty() && stray.is_none() {
        return page.child(empty(k));
    }
    let busy = matches!(s.run, Run::Starting { .. } | Run::Stopping { .. });
    let mut page = page;
    for model in stray.iter().chain(&s.models) {
        page = page.child(model_row(s, model, k, layer, busy));
    }
    page.child(
        row()
            .key("add-row")
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                action("Add a file from disk", &icons::PLUS, ButtonVariant::Outline)
                    .on_press(choose_file)
                    .build(k)
                    .key("add-file"),
            )
            .child(
                action("Find a model", &icons::DOWNLOAD, ButtonVariant::Outline)
                    .on_press(|s: &mut AppState, tx: &mut Tx| open_page(s, Page::Download, tx))
                    .build(k)
                    .key("find-model"),
            )
            .child(quiet("or drop a .gguf file here", k)),
    )
}

/// Nothing registered yet: the whole page is the place to drop a file.
fn empty(k: &Kit) -> El {
    let actions = row()
        .gap(10.0)
        .items_center()
        .child(
            action("Find one to download", &icons::DOWNLOAD, ButtonVariant::Submit)
                .on_press(|s: &mut AppState, tx: &mut Tx| open_page(s, Page::Download, tx))
                .build(k)
                .key("find-model"),
        )
        .child(
            action("Add a file you already have", &icons::FOLDER, ButtonVariant::Neutral)
                .on_press(choose_file)
                .build(k)
                .key("add-file"),
        );
    col()
        .key("drop-zone")
        .w_full()
        .grow(1.0)
        .py(32.0)
        .center()
        .gap(18.0)
        .radius(16.0)
        .fill(k.c.layer_01.alpha(0.6))
        .border(1.5, k.c.border_strong)
        .border_dash(7.0, 6.0)
        .child(
            el().size(64.0, 64.0)
                .radius(20.0)
                .center()
                .fill(accent(k).alpha(0.14))
                .child(icon(&theme::FLAME, 34.0).color(accent(k))),
        )
        .child(
            col()
                .items_center()
                .gap(6.0)
                .child(text("Drop a model here").font(theme::BRAND).color(k.c.text_base))
                .child(
                    text("A .gguf file from your disk, or find one that fits your card.")
                        .font(k.ty.text_small)
                        .color(k.c.text_muted),
                ),
        )
        .child(actions)
}

fn model_row(s: &AppState, m: &ModelInfo, k: &Kit, layer: &mut Vec<El>, busy: bool) -> El {
    match slot(s, &m.name) {
        None | Some(Run::Idle) => idle(s, m, k, layer, busy),
        Some(Run::Starting { step, progress, .. }) => starting(m, *step, *progress, k),
        Some(Run::Running { state, live, tps, .. }) => running(s, m, state, live.as_ref(), *tps, k),
        Some(Run::Stopping { .. }) => row_card(m, k).child(header(&m.name, quiet("Stopping…", k), k, false)),
        Some(Run::Failed { error, log, had_draft, .. }) => failed(s, m, error, log, *had_draft, k, layer),
    }
}

fn facts(m: &ModelInfo, k: &Kit) -> El {
    let mut facts = row().gap(6.0).items_center();
    facts = if m.missing {
        facts.child(status(&icons::OUTLINE_HEXAGONAL_WARNING, "file missing", k.c.danger))
    } else {
        facts.child(chip_with(&icons::FILE_DOCUMENT, size(m.size_bytes), k))
    };
    if m.images.is_some() {
        facts = facts.child(chip_with(&icons::PHOTO, "images", k));
    }
    if m.drafter.is_some() {
        facts = facts.child(chip_with(&icons::CHEVRON_DOUBLE_RIGHT, "drafter", k));
    }
    match m.measured_tps {
        Some(tps) => facts.child(chip_with(&icons::WAVEFORM, format!("{tps:.1} tok/s"), k)),
        None => facts.child(quiet("not measured", k)),
    }
}

fn idle(s: &AppState, m: &ModelInfo, k: &Kit, layer: &mut Vec<El>, busy: bool) -> El {
    let name = m.name.clone();
    let start = action("Start", &theme::PLAY, ButtonVariant::Submit)
        .disabled(m.missing || busy)
        .on_press(move |s: &mut AppState| s.press_start(&name, false))
        .build(k)
        .key(format!("start:{}", m.name));
    row_card(m, k)
        .hover_border(k.c.border_strong)
        .child(header(&m.name, facts(m, k), k, false).child(start).child(row_menu(s, m, k, layer)))
}

fn row_menu(s: &AppState, m: &ModelInfo, k: &Kit, layer: &mut Vec<El>) -> El {
    let open = s.menu.as_deref() == Some(m.name.as_str());
    let name = m.name.clone();
    let trigger = IconButton::new(&icons::OUTLINE_DOTS)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Large)
        .expanded(open)
        .help("More")
        .on_press(move |s: &mut AppState| s.toggle_menu(&name))
        .build(k)
        .key(format!("menu:{}", m.name));
    let (images, drafter) = (m.images.is_some(), m.drafter.is_some());
    let mut menu = Menu::new(format!("rowmenu:{}", m.name)).trigger(trigger).open(open).on_close(AppState::close_menu);
    if let Some(file) = &m.found_images {
        let name = m.name.clone();
        menu = menu.item(
            MenuItem::new(format!("Use image projector: {file}"))
                .checked(images)
                .on_select(move |s: &mut AppState| s.set_companions(&name, !images, drafter)),
        );
    }
    if let Some(file) = &m.found_drafter {
        let name = m.name.clone();
        menu = menu.item(
            MenuItem::new(format!("Use drafter: {file}"))
                .checked(drafter)
                .on_select(move |s: &mut AppState| s.set_companions(&name, images, !drafter)),
        );
    }
    if m.found_images.is_some() || m.found_drafter.is_some() {
        menu = menu.separator();
    }
    let name = m.name.clone();
    menu.item(
        MenuItem::new("Remove from ember")
            .icon(&icons::TRASH)
            .danger(true)
            .on_select(move |s: &mut AppState| s.remove(&name)),
    )
    .build(k, layer)
}

fn starting(m: &ModelInfo, step: Step, progress: Option<(u64, u64)>, k: &Kit) -> El {
    let (line, done) = match (step, progress) {
        (Step::FetchingEngine, Some((done, total))) if total > 0 => (
            format!("Fetching the engine… {} of {} MB", megabytes(done), megabytes(total)),
            Some(done as f32 / total as f32),
        ),
        (Step::FetchingEngine, Some((done, _))) => (format!("Fetching the engine… {} MB", megabytes(done)), None),
        (Step::FetchingEngine, None) => ("Fetching the engine…".to_string(), None),
        (Step::LoadingModel | Step::Ready, _) => ("Loading the model…".to_string(), None),
    };
    row_card(m, k)
        .border(1.0, accent(k).alpha(0.35))
        .child(header(&m.name, quiet(line, k), k, true).child(stop_button(k)))
        .child(Progress::new(done).height(5.0).color(accent(k)).build(k).label("Starting"))
}

/// A light with a halo. It does not pulse: a window at rest draws nothing.
fn live_dot(k: &Kit) -> El {
    el().size(16.0, 16.0)
        .radius(8.0)
        .center()
        .fill(accent(k).alpha(0.22))
        .child(el().size(8.0, 8.0).radius(4.0).fill(accent(k)))
}

fn speed(tps: Option<f64>, k: &Kit) -> El {
    let figure = tps.map_or_else(|| "–".to_string(), |tps| format!("{tps:.1}"));
    let under = if tps.is_some() { "tok/s, last answer" } else { "tok/s, no answer yet" };
    col()
        .w(150.0)
        .gap(2.0)
        .child(text(figure).key("speed").font(FIGURE).color(k.c.text_base).nowrap())
        .child(quiet(under, k))
}

fn context(used: u32, ctx: u32, k: &Kit) -> El {
    let share = if ctx == 0 { 0.0 } else { used as f32 / ctx as f32 };
    col()
        .grow(1.0)
        .min_w(0.0)
        .gap(8.0)
        .child(
            row().w_full().justify_between().items_center().child(quiet("Context", k)).child(
                text(format!("{} of {} used", thousands(used), thousands(ctx)))
                    .key("context")
                    .font(NUMBER)
                    .color(k.c.text_base)
                    .nowrap(),
            ),
        )
        .child(Progress::new(Some(share)).height(6.0).color(accent(k)).build(k).label("Context used"))
}

fn address_field(port: u16, k: &Kit) -> El {
    let address = format!("http://127.0.0.1:{port}/v1");
    let copied = address.clone();
    let copy = IconButton::new(&icons::COPY)
        .variant(IconButtonVariant::Ghost)
        .help("Copy the address")
        .on_press(move |_: &mut AppState, tx: &mut Tx| tx.copy(copied.clone()))
        .build(k)
        .key("copy-url");
    row()
        .w_full()
        .h(36.0)
        .pl(12.0)
        .pr(6.0)
        .gap(9.0)
        .items_center()
        .radius(9.0)
        .fill(k.c.bg_deep)
        .border(1.0, k.c.border_muted)
        .child(icon(&icons::GLOBE, 16.0).color(k.c.icon_muted))
        .child(text(address).key("address").font(k.ty.mono).color(k.c.text_base).nowrap())
        .child(el().grow(1.0))
        .child(copy)
}

fn running(s: &AppState, m: &ModelInfo, state: &State, live: Option<&Live>, tps: Option<f64>, k: &Kit) -> El {
    let up = s.up_minutes().map_or_else(String::new, |minutes| format!(" · up {minutes} min"));
    let status = row()
        .gap(7.0)
        .items_center()
        .child(live_dot(k))
        .child(text(format!("RUNNING{up}")).key("status").font(EYEBROW).color(accent_text(k)).nowrap());
    let (used, ctx) = live.map_or((0, state.ctx), |l| (l.used, l.ctx));
    let glow = accent(k).alpha(if k.dark { 0.16 } else { 0.12 });
    row_card(m, k)
        .gradient(accent(k).alpha(0.07), accent(k).alpha(0.0))
        .border_gradient(1.0, accent(k).alpha(0.75), accent(k).alpha(0.25))
        .shadow(6.0, 28.0, glow)
        .child(header(&m.name, status, k, true).child(stop_button(k)))
        .child(row().w_full().gap(20.0).items_center().child(speed(tps, k)).child(context(used, ctx, k)))
        .child(address_field(state.port, k))
}

fn failed(s: &AppState, m: &ModelInfo, error: &str, log: &str, had_draft: bool, k: &Kit, layer: &mut Vec<El>) -> El {
    let why = text(format!("The engine stopped: {error}")).font(k.ty.text_small).color(k.c.danger.fg).wrap();
    let mut body = row_card(m, k)
        .border(1.0, k.c.danger.icon.alpha(0.45))
        .child(header(&m.name, why, k, false).child(row_menu(s, m, k, layer)));
    let tail: Vec<&str> = log.lines().filter(|l| !l.trim().is_empty()).collect();
    if !tail.is_empty() {
        let mut lines = col().w_full().px(12.0).py(10.0).gap(3.0).radius(9.0).fill(k.c.bg_deep);
        for line in &tail[tail.len().saturating_sub(LOG_LINES)..] {
            lines = lines.child(text(*line).font(k.ty.mono).color(k.c.text_muted).truncate());
        }
        body = body.child(lines);
    }
    let name = m.name.clone();
    let mut again = row().gap(8.0).child(
        action("Start again", &theme::PLAY, ButtonVariant::Submit)
            .on_press(move |s: &mut AppState| s.press_start(&name, false))
            .build(k)
            .key("retry"),
    );
    if had_draft {
        let name = m.name.clone();
        again = again.child(
            action("Start without the drafter", &theme::PLAY, ButtonVariant::Neutral)
                .on_press(move |s: &mut AppState| s.press_start(&name, true))
                .build(k)
                .key("retry-no-draft"),
        );
    }
    body.child(again)
}
