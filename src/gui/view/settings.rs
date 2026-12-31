//! The settings page: ember itself, what counts for all models, and the graphics card.

use super::group::{button, contexts, engines, figures, heading, panel, quiet, rows, segments, setting};
use super::{update_button, update_engine_button};
use crate::gui::core::Prefs;
use crate::gui::state::{AppState, Update, engine_version, gb};
use crate::paths::Kind;
use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Kit, SegmentedControl, Slider, Switch};

/// The contexts offered as the default for all models. A model made for less gets what it can.
const CONTEXTS: [u32; 4] = [16_384, 32_768, 65_536, 131_072];
/// What can be kept free on the card, in MiB.
const KEPT: [(u64, &str); 3] = [(512, "0.5 GB"), (1024, "1 GB"), (2048, "2 GB")];
/// The least the memory limit goes down to, in GB.
const LEAST_GB: u64 = 2;

pub fn page(s: &AppState, k: &Kit) -> El {
    let about = "Every model follows these from its next start, unless you choose something else in its own menu.";
    let card = "For all models, from their next start. What ember recommends follows it.";
    let choice = s.has_flyx().then(|| engine_choice(s, k));
    let defaults = [context(s, k), drafter(s, k), images(s, k)].into_iter().chain(choice);
    let flyx = s.has_flyx().then(|| engine(s, Kind::Flyx, k));
    let updates = [ember(s, k), engine(s, Kind::Llama, k)].into_iter().chain(flyx);
    let unasked = "Automatic installs the newest version by itself, while no model is in use.";
    let groups = col()
        .w_full()
        .max_w(560.0)
        .gap(24.0)
        .pb(24.0)
        // first, because the dot on the gear leads to an update
        .child(group("Updates", Some(unasked), updates, k))
        .child(group("Defaults for all models", Some(about), defaults, k))
        .child(group("Graphics card", Some(card), [limit(s, k), kept(s, k)], k))
        .child(group("Downloads", None, [folder(s, k)], k));
    col()
        .key("settings")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .px(24.0)
        .items_center()
        .child(groups)
}

fn group(name: &str, about: Option<&str>, lines: impl IntoIterator<Item = El>, k: &Kit) -> El {
    let head = col().gap(2.0).child(heading(name, k)).children(about.map(|a| quiet(a, k).wrap().ml(12.0)));
    col().w_full().gap(8.0).child(head).child(panel(k).w_full().py(3.0).child(rows(lines, None, k)))
}

fn context(s: &AppState, k: &Kit) -> El {
    let set = |s: &mut AppState, ctx: Option<u32>| s.change_prefs(|p| p.defaults.ctx = ctx, true);
    let pick = contexts("default-ctx", CONTEXTS.to_vec(), s.prefs.defaults.ctx, 270.0, set, k);
    setting("Context", Some("How much is kept in mind. Auto: what fits"), pick, k)
}

fn drafter(s: &AppState, k: &Kit) -> El {
    let about = "Faster answers from models that come with one";
    switch("default-drafter", "Drafter", about, s.prefs.defaults.drafter, |p, on| p.defaults.drafter = on, k)
}

fn images(s: &AppState, k: &Kit) -> El {
    let about = "Models that can read images do. Uses normal RAM";
    switch("default-images", "Images", about, s.prefs.defaults.images, |p, on| p.defaults.images = on, k)
}

fn engine_choice(s: &AppState, k: &Kit) -> El {
    let set = |s: &mut AppState, engine| s.change_prefs(|p| p.defaults.engine = engine, true);
    let pick = engines("default-engine", s.prefs.defaults.engine, 230.0, set, k);
    setting("Engine", Some("Auto tries both once and keeps the faster"), pick, k)
}

fn switch(key: &str, name: &str, about: &str, on: bool, set: fn(&mut Prefs, bool), k: &Kit) -> El {
    let switch = Switch::new(on).key(key).label(name).hide_label();
    let switch = switch.on_toggle(move |s: &mut AppState| s.change_prefs(|p| set(p, !on), true));
    setting(name, Some(about), switch.build(k), k)
}

/// The slider ends at the whole card, which is no limit.
fn limit(s: &AppState, k: &Kit) -> El {
    let Some(gpu) = s.gpu.as_ref().filter(|g| g.total_mib > LEAST_GB << 10) else {
        return setting("GPU memory limit", Some("The graphics card cannot be read yet"), col(), k);
    };
    let whole = gpu.total_mib.div_ceil(1024);
    let now = s.prefs.vram_cap_mib.map_or(whole, |mib| mib >> 10).min(whole);
    let words = if now == whole { "Max".to_string() } else { format!("{now} GB") };
    let slider = Slider::new("vram-limit", now as f32)
        .range(LEAST_GB as f32..=whole as f32)
        .step(1.0)
        .label("GPU memory limit")
        .hide_label()
        .value_text(words.as_str())
        .width(180.0)
        .on_change(move |s: &mut AppState, to, done| {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a whole number of GB")]
            let to = to.round() as u64;
            s.change_prefs(|p| p.vram_cap_mib = (to < whole).then_some(to << 10), done);
        })
        .build(k);
    let words = text(words).font(figures(k.ty.ui)).color(k.c.text_muted).nowrap();
    let control = row().gap(12.0).center_y().child(slider).child(row().w(44.0).justify_end().child(words));
    let about = format!("The most a model may take of your {} GB", gb(gpu.total_mib));
    setting("GPU memory limit", Some(&about), control, k)
}

fn kept(s: &AppState, k: &Kit) -> El {
    let chosen = KEPT.iter().position(|(mib, _)| *mib == s.prefs.safety_mib);
    let pick = SegmentedControl::new(&KEPT.map(|(_, name)| name), chosen).label("Keep free").width(Some(200.0));
    let pick = pick.on_pick(|s: &mut AppState, i, _| s.change_prefs(|p| p.safety_mib = KEPT[i].0, true));
    setting("Keep free", Some("For your desktop, a browser or a game"), pick.build(&segments(k)), k)
}

/// The button for an update now, and the switch for updates without a press.
fn updating(key: &str, name: &str, on: bool, set: impl Fn(&mut Prefs, bool) + 'static, now: El, k: &Kit) -> El {
    let switch = Switch::new(on).key(key).label(format!("Update {name} automatically")).hide_label();
    let switch = switch.on_toggle(move |s: &mut AppState| s.change_prefs(|p| set(p, !on), true));
    let switch = row().gap(8.0).center_y().child(quiet("Automatic", k).nowrap()).child(switch.build(k));
    row().gap(16.0).center_y().child(now).child(switch)
}

fn ember(s: &AppState, k: &Kit) -> El {
    let control =
        update_control(&s.update, |newer| update_button(s, newer), |s: &mut AppState| s.press_look_for_update());
    let now = known(env!("CARGO_PKG_VERSION"), &s.update);
    let control = control.build(k).key("check-update");
    let control = updating("auto:ember", "ember", s.prefs.auto_update, |p, on| p.auto_update = on, control, k);
    setting("ember", Some(&now), control, k)
}

/// The button for a newer version: to look for one, and to take it once there is one.
fn update_control<T>(
    update: &Update<T>,
    take: impl Fn(&T) -> Button,
    look: impl Fn(&mut AppState) + 'static,
) -> Button {
    match update {
        Update::Unknown | Update::Newest => button("Check for updates", ButtonVariant::Neutral).on_press(look),
        Update::Looking => button("Checking", ButtonVariant::Neutral).disabled(true),
        Update::Ready(newer) => take(newer),
        Update::Fetching { percent, .. } => {
            button(&format!("Updating, {percent}%"), ButtonVariant::Neutral).disabled(true)
        }
    }
}

/// The version in use, and that it is the newest when that is known.
fn known<T>(version: &str, update: &Update<T>) -> String {
    let newest = if matches!(update, Update::Newest) { ", the newest" } else { "" };
    format!("{version}{newest}")
}

fn engine(s: &AppState, kind: Kind, k: &Kit) -> El {
    let engine = s.engine(kind);
    let Some(name) = engine.name.as_deref() else {
        let when = match kind {
            Kind::Llama => "The engine. Fetched with the first start",
            Kind::Flyx => "A second engine, faster with some models. Fetched when it is first tried",
        };
        return setting(kind.name(), Some(when), el(), k);
    };
    let control = update_control(
        &engine.update,
        |newer| update_engine_button(&format!("Update to {}", newer.tag), kind),
        move |s: &mut AppState| s.press_look_for_engine(kind),
    );
    let version = engine_version(kind, name);
    let key = format!("update-engine:{}", kind.program());
    let set = move |p: &mut Prefs, on| {
        if on {
            p.auto_engines.insert(kind)
        } else {
            p.auto_engines.remove(&kind)
        };
    };
    let on = s.prefs.auto_engines.contains(&kind);
    let auto = format!("auto:{}", kind.program());
    let control = updating(&auto, kind.name(), on, set, control.build(k).key(key), k);
    setting(kind.name(), Some(&known(version, &engine.update)), control, k)
}

fn folder(s: &AppState, k: &Kit) -> El {
    let open = button("Open", ButtonVariant::Neutral).on_press(|s: &mut AppState, tx: &mut Tx| {
        let dir = s.prefs.models_dir.clone();
        // it is made with the first download
        std::fs::create_dir_all(&dir).ok();
        if let Err(why) = tx.open_path(&dir) {
            s.say(format!("The folder could not be opened: {why}"));
        }
    });
    let open = open.build(k).key("open-models");
    setting("Models folder", Some(&s.prefs.models_dir.display().to_string()), open, k)
}
