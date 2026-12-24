//! The download under way, above the memory strip on both pages.

use super::PAD;
use super::theme::{accent, action, quant, quiet, size};
use crate::gui::state::{AppState, Phase, Transfer};
use rune::{El, Transition, col, icon, row, text};
use rune_kit::{ButtonVariant, IconButton, IconButtonVariant, Kit, Progress};
use rune_theme_opencode::icons;

fn time_left(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s left"),
        60..3600 => format!("{} min left", seconds.div_ceil(60)),
        _ => format!("{} h {} min left", seconds / 3600, seconds % 3600 / 60),
    }
}

fn figures(t: &Transfer) -> String {
    let done = format!("{} of {}", size(t.done), size(t.total));
    match &t.phase {
        Phase::Active(_) => {
            let speed = t.speed.map_or_else(String::new, |s| format!(" · {:.1} MB/s", s as f64 / 1e6));
            let left = t.seconds_left().map_or_else(String::new, |s| format!(" · {}", time_left(s)));
            format!("{done}{speed}{left}")
        }
        Phase::Cancelling => format!("{done} · cancelling…"),
        Phase::Stopped { error: None } => format!("{done} · stopped, resumes from here"),
        Phase::Stopped { error: Some(why) } => why.clone(),
        Phase::Done(name) => format!("{} · {name} is ready to start", size(t.total)),
    }
}

fn buttons(t: &Transfer, k: &Kit) -> El {
    let slot = row().gap(8.0).items_center();
    match &t.phase {
        Phase::Active(_) => slot.child(
            action("Cancel", &icons::CLOSE, ButtonVariant::Neutral)
                .on_press(AppState::cancel_download)
                .build(k)
                .key("transfer:cancel"),
        ),
        Phase::Cancelling => slot,
        Phase::Stopped { .. } => slot
            .child(
                IconButton::new(&icons::TRASH)
                    .variant(IconButtonVariant::GhostDanger)
                    .help("Discard what arrived")
                    .on_press(AppState::discard_download)
                    .build(k)
                    .key("transfer:discard"),
            )
            .child(
                action("Resume", &icons::DOWNLOAD, ButtonVariant::Submit)
                    .on_press(AppState::resume_download)
                    .build(k)
                    .key("transfer:resume"),
            ),
        Phase::Done(_) => slot
            .child(
                action("Show in Models", &icons::CUBE, ButtonVariant::Submit)
                    .on_press(AppState::show_downloaded)
                    .build(k)
                    .key("transfer:show"),
            )
            .child(
                IconButton::new(&icons::CLOSE)
                    .variant(IconButtonVariant::Ghost)
                    .label("Dismiss")
                    .on_press(AppState::dismiss_download)
                    .build(k)
                    .key("transfer:dismiss"),
            ),
    }
}

pub fn bar(t: &Transfer, k: &Kit) -> El {
    let (glyph, ink, bar_ink) = match &t.phase {
        Phase::Active(_) | Phase::Cancelling => (&icons::DOWNLOAD, accent(k), accent(k)),
        Phase::Stopped { error: None } => (&icons::DOWNLOAD, k.c.icon_muted, k.c.icon_muted),
        Phase::Stopped { error: Some(_) } => (&icons::OUTLINE_HEXAGONAL_WARNING, k.c.danger.icon, k.c.danger.icon),
        Phase::Done(_) => (&icons::CIRCLE_CHECK, k.c.success.icon, k.c.success.icon),
    };
    let share = if t.total == 0 { 0.0 } else { t.done as f32 / t.total as f32 };
    let name = t.what.repo.rsplit('/').next().unwrap_or(&t.what.repo).trim_end_matches("-GGUF");
    let mut lines = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(text(name).font(k.ty.text_small_medium).color(k.c.text_base).truncate().shrink())
                .child(quant(&t.what.version.label, k)),
        )
        .child(quiet(figures(t), k).key("transfer:figures").truncate());
    if !matches!(t.phase, Phase::Done(_)) {
        lines = lines.child(Progress::new(Some(share)).height(5.0).color(bar_ink).build(k).label("Download"));
    }
    row()
        .key("transfer")
        .transition(Transition::opacity())
        .w_full()
        .px(PAD)
        .py(12.0)
        .gap(14.0)
        .items_center()
        .fill(k.c.bg_base)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
        .child(icon(glyph, 20.0).color(ink))
        .child(lines)
        .child(buttons(t, k))
}
