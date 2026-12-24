//! The download under way: a card under the Start button.

use super::group::{button, panel, quiet, size};
use crate::gui::state::{AppState, Phase, Transfer};
use rune::{El, col, row, text};
use rune_kit::{ButtonVariant, Kit, Progress};

fn time_left(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s left"),
        60..3600 => format!("{} min left", seconds.div_ceil(60)),
        _ => format!("{} h {} min left", seconds / 3600, seconds % 3600 / 60),
    }
}

/// "5.2 of 16.7 GB", or "84 MB of 16.7 GB" while the units differ.
fn arrived(t: &Transfer) -> String {
    let (done, total) = (size(t.done), size(t.total));
    match (done.split_once(' '), total.split_once(' ')) {
        (Some((figure, unit)), Some((_, whole))) if unit == whole => format!("{figure} of {total}"),
        _ => format!("{done} of {total}"),
    }
}

fn figures(t: &Transfer) -> String {
    let done = format!("{} · {}", t.what.version.label, arrived(t));
    match &t.phase {
        Phase::Active(_) => {
            let speed = t.speed.map_or_else(String::new, |s| format!(" · {:.1} MB/s", s as f64 / 1e6));
            let left = t.seconds_left().map_or_else(String::new, |s| format!(" · {}", time_left(s)));
            format!("{done}{speed}{left}")
        }
        Phase::Cancelling => format!("{done} · cancelling…"),
        Phase::Stopped { error: None } => format!("{done} · stopped"),
        Phase::Stopped { error: Some(why) } => why.clone(),
        Phase::Done(_) => done,
    }
}

fn action(label: &str, key: &str, on: fn(&mut AppState), k: &Kit) -> El {
    button(label, ButtonVariant::Neutral).on_press(on).build(k).key(key)
}

/// The card under Start. A finished download has none: its model is in the list.
pub fn card(t: &Transfer, k: &Kit) -> Option<El> {
    let actions = match &t.phase {
        Phase::Active(_) => vec![action("Cancel", "transfer:cancel", AppState::cancel_download, k)],
        Phase::Cancelling => vec![],
        Phase::Stopped { .. } => vec![
            action("Discard", "transfer:discard", AppState::discard_download, k),
            action("Resume", "transfer:resume", AppState::resume_download, k),
        ],
        Phase::Done(_) => return None,
    };
    let name = t.what.repo.rsplit('/').next().unwrap_or(&t.what.repo).trim_end_matches("-GGUF");
    let line = quiet(figures(t), k)
        .font(super::group::figures(k.ty.small.lh(16.0)))
        .key("transfer:figures")
        .wrap()
        .max_lines(4)
        .w_full();
    let line = if matches!(t.phase, Phase::Stopped { error: Some(_) }) { line.color(k.c.danger.fg) } else { line };
    let share = if t.total == 0 { 0.0 } else { t.done as f32 / t.total as f32 };
    let about = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(text(name).font(k.ty.ui.lh(18.0)).color(k.c.text_base).truncate().w_full())
        .child(line)
        .child(Progress::new(Some(share)).build(k).label("Download").mt(6.0));
    let line = row().w_full().gap(12.0).center_y().child(about).children(actions);
    Some(panel(k).key("transfer").w(460.0).px(16.0).pt(14.0).pb(16.0).child(line))
}
