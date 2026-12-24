//! The download under way, in the sidebar above the memory bar.

use super::group::{quiet, size};
use crate::gui::state::{AppState, Phase, Transfer};
use rune::{El, col, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, Progress, glyphs};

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
    let done = arrived(t);
    match &t.phase {
        Phase::Active(_) => {
            let speed = t.speed.map_or_else(String::new, |s| format!(" · {:.1} MB/s", s as f64 / 1e6));
            let left = t.seconds_left().map_or_else(String::new, |s| format!(" · {}", time_left(s)));
            format!("{done}{speed}{left}")
        }
        Phase::Cancelling => format!("{done} · cancelling…"),
        Phase::Stopped { error: None } => format!("{done} · stopped, resumes from here"),
        Phase::Stopped { error: Some(why) } => why.clone(),
        Phase::Done(_) => format!("{} · ready to start", size(t.total)),
    }
}

fn close(label: &str, key: &str, on: fn(&mut AppState), k: &Kit) -> El {
    IconButton::new(&glyphs::CLOSE).variant(IconButtonVariant::GhostMuted).help(label).on_press(on).build(k).key(key)
}

fn button(label: &str, key: &str, on: fn(&mut AppState), k: &Kit) -> El {
    Button::new(label).variant(ButtonVariant::Neutral).on_press(on).build(k).key(key)
}

pub fn build(t: &Transfer, k: &Kit) -> El {
    let name = t.what.repo.rsplit('/').next().unwrap_or(&t.what.repo).trim_end_matches("-GGUF");
    let mut head = row()
        .w_full()
        .min_h(24.0)
        .gap(6.0)
        .center_y()
        .child(text(name).font(k.ty.ui_medium).color(k.c.text_base).truncate().grow(1.0).shrink());
    let mut below = None;
    match &t.phase {
        Phase::Active(_) => {
            head = head.child(close("Cancel the download", "transfer:cancel", AppState::cancel_download, k));
        }
        Phase::Cancelling => {}
        Phase::Stopped { .. } => {
            head = head.child(close("Discard what arrived", "transfer:discard", AppState::discard_download, k));
            below = Some(button("Resume", "transfer:resume", AppState::resume_download, k));
        }
        Phase::Done(_) => {
            head = head.child(close("Dismiss", "transfer:dismiss", AppState::dismiss_download, k));
            below = Some(button("Show the model", "transfer:show", AppState::show_downloaded, k));
        }
    }
    let share = if t.total == 0 { 0.0 } else { t.done as f32 / t.total as f32 };
    let line = quiet(figures(t), k).key("transfer:figures").wrap().max_lines(4).w_full();
    let line = if matches!(t.phase, Phase::Stopped { error: Some(_) }) { line.color(k.c.danger.fg) } else { line };
    let mut area = col().key("transfer").w_full().px(8.0).pb(16.0).gap(6.0).child(head);
    if !matches!(t.phase, Phase::Done(_)) {
        area = area.child(Progress::new(Some(share)).build(k).label("Download"));
    }
    area.child(line).children(below.map(|b| row().pt(2.0).child(b)))
}
