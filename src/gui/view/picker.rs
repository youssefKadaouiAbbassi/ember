//! The model in the launcher: the list it is picked from, and the options beside it.

use super::group::{button, contexts, dot, engines, label, named_setting, quiet, rows, setting, size};
use super::look;
use super::makers::logo;
use crate::fit::{self, Fit};
use crate::gui::core::{ModelInfo, Own};
use crate::gui::state::{AppState, Over, Pace, Page, Run, gb};
use crate::hf;
use crate::paths::{AUTO_CTX, Choice};
use crate::server::SHARED_CTX;
use rune::{El, TextStyle, col, icon, row, text};
use rune_kit::headless::{Select, SelectOption};
use rune_kit::{
    Badge, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Placement, Popover, Switch, glyphs,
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
            let line = line.children((running.as_deref() == Some(option.id)).then(|| dot(look::ember(k))));
            let line = if option.selected { line.fill(k.c.hover) } else { line };
            line.focus_highlight(k.c.hover).hover(k.c.hover)
        })
        .build(layer)
}

/// The name of a setting, and whether it follows the default. A choice of its own can be taken back.
fn named(words: &str, own: bool, back: Own, m: &ModelInfo, k: &Kit) -> El {
    let tag = if own {
        let name = m.name.clone();
        row()
            .key(format!("reset:{words}"))
            .role("button")
            .label(format!("Use the default for {words}"))
            .focusable(true)
            .on_press(move |s: &mut AppState| s.choose(&name, back))
            .child(quiet("Use default", k).color(k.c.text_accent))
    } else {
        Badge::new("Default").build(k)
    };
    row().gap(8.0).center_y().child(label(words, k).nowrap()).child(tag)
}

/// One setting of the model: its name, what it does, and a control on the right.
fn line(name: El, about: &str, control: El, k: &Kit) -> El {
    named_setting(name, Some(about), control, k).py(6.0)
}

/// "Auto" and the sizes this model can have. The user's own size, set elsewhere, marks none.
fn context(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    let name = m.name.clone();
    let choose = move |s: &mut AppState, ctx: Option<u32>| {
        s.choose(&name, Own::Context(Some(ctx.unwrap_or(AUTO_CTX))));
    };
    let pick = contexts("ctx", AppState::contexts(m), m.ctx, WIDTH - 30.0, choose, k);
    let shared = s.fit_alone_of(m) == Some(Fit::Shared);
    let auto = match m.auto_ctx {
        Some(ctx) => format!("the measured {}K", ctx / 1024),
        None if shared => format!("{}K, to stay fast", SHARED_CTX / 1024),
        None => "what fits, up to 128K".into(),
    };
    let about = quiet(format!("How much it keeps in mind. Auto: {auto}."), k).wrap();
    let words = col().w_full().gap(2.0).child(named("Context", m.own.ctx, Own::Context(None), m, k)).child(about);
    col().w_full().px(12.0).py(6.0).gap(8.0).child(words).child(pick)
}

/// Which engine it runs on, and how they did with this model.
fn engine(m: &ModelInfo, k: &Kit) -> El {
    let name = m.name.clone();
    let choose = move |s: &mut AppState, engine| s.choose(&name, Own::Engine(Some(engine)));
    let pick = engines("engine", m.engine, WIDTH - 30.0, choose, k);
    let result = m.race.as_ref().map(|(_, words)| words.as_str());
    let about = match (m.engine, result) {
        (Choice::Auto, Some(words)) => format!("Auto uses {words}."),
        (Choice::Auto, None) => "Auto compares both once, at the next start.".into(),
        (_, Some(words)) => format!("Compared: {words}."),
        (_, None) => "Auto would compare both and take the faster.".into(),
    };
    let model = m.name.clone();
    let again = result.is_some().then(|| {
        row()
            .key("compare-again")
            .role("button")
            .focusable(true)
            .on_press(move |s: &mut AppState| s.compare_again(&model))
            .child(quiet("Compare again", k).color(k.c.text_accent).nowrap())
    });
    let about = row().w_full().gap(8.0).child(quiet(about, k).wrap().grow(1.0).shrink()).children(again);
    let words = col().w_full().gap(2.0).child(named("Engine", m.own.engine, Own::Engine(None), m, k)).child(about);
    col().w_full().px(12.0).py(6.0).gap(8.0).child(words).child(pick)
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

/// A switch for a companion there is, or the way to get it.
fn companion(s: &AppState, m: &ModelInfo, drafter: bool, k: &Kit) -> Option<El> {
    let busy = s.slot(&m.name).is_some() && s.is_busy();
    let (key, words) = if drafter { ("drafter", "Drafter") } else { ("images", "Images") };
    let does = if drafter { "Makes answers faster" } else { "Lets the model read images" };
    let (found, on, own) = if drafter {
        (&m.found_drafter, m.drafter.is_some(), m.own.drafter)
    } else {
        (&m.found_images, m.images.is_some(), m.own.images)
    };
    let built_in = m.built_in_drafter.filter(|_| drafter && found.is_none());
    let on = built_in.unwrap_or(on);
    let choice = move |on| if drafter { Own::Drafter(on) } else { Own::Images(on) };
    if found.is_some() || built_in.is_some() {
        let cost = if built_in.is_some() {
            "comes inside this model".into()
        } else if drafter {
            format!("uses about {} GB more", gb((m.drafter_bytes >> 20) + fit::WORK_MIB))
        } else {
            "uses normal RAM".into()
        };
        let name = m.name.clone();
        let switch = Switch::new(on).key(key).label(words).hide_label().disabled(busy);
        let switch = switch.on_toggle(move |s: &mut AppState| s.choose(&name, choice(Some(!on)))).build(k);
        return Some(line(named(words, own, choice(None), m, k), &format!("{does}, {cost}"), switch, k));
    }
    let more = s.not_downloaded(m)?;
    let file = if drafter { more.drafter } else { more.images }?;
    Some(line(label(words, k), &format!("{does}, {} to download", size(file.size)), fetch(s, m, drafter, k), k))
}

/// The model's own settings and Remove. What an engine loads is settled when it starts, so for a
/// running model they count from its next start.
fn options(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    let title = text("Only for this model").font(TextStyle { weight: 600.0, ..k.ty.ui }).color(k.c.text_base).nowrap();
    // one line for both, so the menu of a running model fits the smallest window too
    let head = if matches!(s.slot(&m.name), Some(Run::Running { .. })) {
        let restart = button("Restart now", ButtonVariant::Neutral).on_press(AppState::press_restart);
        line(title, "Changes count from the next start.", restart.build(k).key("restart"), k)
    } else {
        let defaults =
            button("Defaults", ButtonVariant::Neutral).on_press(|s: &mut AppState| s.show_page(Page::Settings));
        line(title, "What says Default follows the settings for all models.", defaults.build(k).key("defaults"), k)
    };
    let mut lines = vec![head];
    lines.push(context(s, m, k));
    lines.extend(companion(s, m, false, k));
    lines.extend(companion(s, m, true, k));
    lines.extend(s.has_flyx().then(|| engine(m, k)));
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
        lines.push(line(label("Best drafter", k), about, find, k));
    }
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
