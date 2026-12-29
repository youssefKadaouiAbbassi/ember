//! The model in the launcher: the list it is picked from, and the options beside it.

use super::group::{button, dot, ember, quiet, rows, segments, setting, size};
use super::makers::logo;
use crate::gui::core::ModelInfo;
use crate::gui::state::{AppState, Over, Pace, Run, gb};
use crate::hf::{self, Fit};
use crate::server::SHARED_CTX;
use rune::{El, col, icon, row, text};
use rune_kit::headless::{Select, SelectOption};
use rune_kit::{
    ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Placement, Popover, SegmentedControl, Switch,
    glyphs,
};

pub const WIDTH: f32 = 400.0;

/// The second line of a model in the list.
fn about(s: &AppState, m: &ModelInfo) -> String {
    let doing = match s.slot(&m.name) {
        Some(Run::Running { .. }) => "running".to_string(),
        Some(Run::Starting { .. }) => "starting".into(),
        Some(Run::Measuring { .. }) => "finding a drafter".into(),
        Some(Run::Stopping { .. }) => "stopping".into(),
        None | Some(Run::Idle | Run::Failed { .. }) if m.missing => "file missing".into(),
        None | Some(Run::Idle | Run::Failed { .. }) => size(m.size_bytes),
    };
    let speed = m.last_tps.or(m.measured_tps);
    let speed = speed.map_or_else(String::new, |tps| format!(" · {tps:.0} tok/s, {}", Pace::of(tps).word()));
    let version = hf::split_quant(&m.name).1.map_or_else(String::new, |v| format!("{v} · "));
    format!("{version}{doing}{speed}")
}

/// The field that shows the selected model.
fn field(name: &str, family: Option<&str>, open: bool, k: &Kit) -> El {
    let (base, version) = hf::split_quant(name);
    let version = version.map(|v| text(v).key("version").font(k.ty.ui).color(k.c.text_muted).nowrap());
    row()
        .h(36.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .pl(12.0)
        .pr(7.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .hover(k.c.hover)
        .child(logo(family, 18.0, k))
        .child(text(base).key("name").font(k.ty.ui_medium).color(k.c.text_base).truncate().grow(1.0).shrink())
        .children(version)
        .child(icon(if open { &glyphs::CHEVRON_UP } else { &glyphs::CHEVRON_DOWN }, 22.0).color(k.c.icon_base))
}

fn family_of<'a>(families: &'a [(String, Option<String>)], name: &str) -> Option<&'a str> {
    families.iter().find(|(n, _)| n == name)?.1.as_deref()
}

/// The kit's select draws one line per option, so this is its headless part with rows of our own.
fn list(s: &AppState, name: &str, k: &Kit, layer: &mut Vec<El>) -> El {
    let stray = s.stray();
    let models: Vec<&ModelInfo> = stray.iter().chain(&s.models).collect();
    let options = models.iter().map(|m| SelectOption::new(m.name.as_str(), hf::split_quant(&m.name).0));
    let details: Vec<Option<String>> = models.iter().map(|m| Some(about(s, m))).collect();
    let families: Vec<(String, Option<String>)> = models.iter().map(|m| (m.name.clone(), m.family.clone())).collect();
    let trigger = field(name, family_of(&families, name), s.picker.is_open(), k);
    let running = s.active_model().map(String::from);
    let look = k.clone();
    let surface =
        col().w(WIDTH - 34.0).max_h(320.0).scroll(rune::ScrollSpec::default()).radius(10.0).fill(k.c.layer_01);
    Select::new("picker")
        .options(options)
        .details(&details)
        .current(Some(name))
        .label("Model")
        .open_state(&s.picker, |s: &mut AppState| &mut s.picker)
        .on_choose(|s: &mut AppState, name, _| s.select(name))
        .placement(Placement::BottomStart)
        .gap(4.0)
        .trigger(trigger)
        .surface(k.elevate(surface, &k.elevation.floating))
        .rows_container(col().key("rows").w_full().padding(4.0))
        .render_option(move |option| {
            let k = &look;
            let names = col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(text(option.label).font(k.ty.ui).color(k.c.text_base).truncate().w_full())
                .child(quiet(option.detail.unwrap_or_default(), k));
            let line = row().w_full().min_h(44.0).px(12.0).py(6.0).gap(10.0).center_y().radius(8.0);
            let line = line.child(logo(family_of(&families, option.id), 20.0, k)).child(names);
            let line = line.children((running.as_deref() == Some(option.id)).then(|| dot(ember(k))));
            let line = if option.selected { line.fill(k.c.hover) } else { line };
            line.focus_highlight(k.c.hover).hover(k.c.hover)
        })
        .build(layer)
}

/// "Auto" and the sizes this model can have. The user's own size, set elsewhere, marks none.
fn context(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    let sizes = AppState::contexts(m);
    let labels: Vec<String> =
        std::iter::once("Auto".to_string()).chain(sizes.iter().map(|n| format!("{}K", n / 1024))).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let chosen = m.ctx.map_or(Some(0), |ctx| sizes.iter().position(|n| *n == ctx).map(|i| i + 1));
    let name = m.name.clone();
    let mut pick = SegmentedControl::new(&labels, chosen).label("Context").width(Some(WIDTH - 30.0));
    for i in 0..labels.len() {
        pick = pick.segment_key(i, format!("ctx:{i}"));
    }
    let values = sizes.clone();
    let pick = pick
        .on_pick(move |s: &mut AppState, i, _| s.set_context(&name, i.checked_sub(1).map(|i| values[i])))
        .build(&segments(k));
    let shared = s.fit_alone_of(m) == Some(Fit::Shared);
    let auto = match m.auto_ctx {
        Some(ctx) => format!("is the measured {}K", ctx / 1024),
        None if shared => format!("is {}K here, which keeps the model fast", SHARED_CTX / 1024),
        None => "takes as much as fits when it starts, up to 128K".into(),
    };
    let about = format!("How much of a chat the model keeps in mind. More uses more GPU memory. Auto {auto}.");
    let words = col().w_full().child(text("Context").font(k.ty.ui).color(k.c.text_base)).child(quiet(about, k).wrap());
    col().w_full().px(12.0).py(8.0).gap(8.0).child(words).child(pick)
}

/// A companion that was not downloaded with its model.
fn fetch(s: &AppState, m: &ModelInfo, drafter: bool, k: &Kit) -> El {
    let name = m.name.clone();
    button("Download", ButtonVariant::Neutral)
        .disabled(s.is_downloading())
        .on_press(move |s: &mut AppState| s.fetch_companion(&name, drafter))
        .build(k)
        .key(if drafter { "fetch:drafter" } else { "fetch:images" })
}

/// Image projector, drafter, context and Remove. What an engine loads is settled when it starts, so
/// for a running model they count from its next start.
fn options(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    let busy = s.slot(&m.name).is_some() && s.is_busy();
    let (images, drafter) = (m.images.is_some(), m.drafter.is_some());
    let switch = |on: bool, key: &str, label: &str| Switch::new(on).key(key).label(label).hide_label().disabled(busy);
    let more = s.not_downloaded(m);
    let mut lines = Vec::new();
    if matches!(s.slot(&m.name), Some(Run::Running { .. })) {
        let restart =
            button("Restart now", ButtonVariant::Neutral).on_press(AppState::press_restart).build(k).key("restart");
        lines.push(setting("Changes count from the next start", None, restart, k));
    }
    if m.found_images.is_some() {
        let name = m.name.clone();
        let control = switch(images, "images", "Image projector")
            .on_toggle(move |s: &mut AppState| s.set_companions(&name, !images, drafter))
            .build(k);
        lines.push(setting("Image projector", Some("Lets the model read images, uses normal RAM"), control, k));
    } else if let Some(file) = more.as_ref().and_then(|v| v.images.as_ref()) {
        let about = format!("Lets the model read images, {} to download", size(file.size));
        lines.push(setting("Image projector", Some(&about), fetch(s, m, false, k), k));
    }
    if m.found_drafter.is_some() {
        let name = m.name.clone();
        let control = switch(drafter, "drafter", "Drafter")
            .on_toggle(move |s: &mut AppState| s.set_companions(&name, images, !drafter))
            .build(k);
        let more = gb((m.drafter_bytes >> 20) + hf::WORK_MIB);
        lines.push(setting("Drafter", Some(&format!("Makes answers faster, uses about {more} GB more")), control, k));
    } else if let Some(file) = more.as_ref().and_then(|v| v.drafter.as_ref()) {
        let about = format!("Makes answers faster, {} to download", size(file.size));
        lines.push(setting("Drafter", Some(&about), fetch(s, m, true, k), k));
    }
    if !m.missing {
        let name = m.name.clone();
        let find = button("Find", ButtonVariant::Neutral)
            .disabled(!s.can_find_drafter())
            .on_press(move |s: &mut AppState| s.find_drafter(&name))
            .build(k)
            .key("find-drafter");
        let about = if matches!(s.run, Run::Running { .. }) {
            "Stop the model first: it tests drafters on this GPU"
        } else {
            "Tests a few on this GPU, takes some minutes"
        };
        lines.push(setting("Best drafter", Some(about), find, k));
    }
    lines.push(context(s, m, k));
    let name = m.name.clone();
    let remove = button("Remove", ButtonVariant::Danger)
        .on_press(move |s: &mut AppState| s.remove(&name))
        .build(k)
        .key(format!("remove:{}", m.name));
    lines.push(setting("Remove from ember", None, remove, k));
    rows(lines, None, k)
}

/// The list and, for a model ember knows the files of, the button that opens its options.
pub fn build(s: &AppState, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    let name = s.selected()?;
    let mut round = k.clone();
    round.radius.md = 12.0;
    let more = s.picked().map(|m| {
        let trigger = IconButton::from_el_with(move |ink| {
            row().gap(2.0).children((0..3).map(move |_| rune::el().size(2.5, 2.5).radius(1.25).fill(ink)))
        })
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .side(28.0)
        .help("Options of this model")
        .on_press(AppState::toggle_options)
        .build(k)
        .key("options");
        Popover::new("options-card")
            .trigger(trigger)
            .label("Options of this model")
            .anchor_key("combo")
            .placement(Placement::BottomStart)
            .gutter(4.0)
            .width(WIDTH)
            .padding(3.0)
            .open(s.over == Over::Options)
            .on_close(|s: &mut AppState| s.point_at(Over::Options, false))
            .child(options(s, m, k))
            .build(&round, layer)
    });
    let combo = row().key("combo").w(WIDTH).mt(4.0).gap(6.0).center_y();
    Some(combo.child(list(s, name, k, layer)).children(more))
}
