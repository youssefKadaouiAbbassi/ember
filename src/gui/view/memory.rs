//! Where the card's memory goes: one slim bar in the sidebar, always visible. Its parts are listed
//! in a card that opens on hover and on keyboard focus.

use super::group::{quiet, value};
use crate::gui::state::{AppState, Over, Run, gb};
use crate::memory::{Part, Segment};
use rune::{Color, El, Tx, col, el, row, text};
use rune_kit::{HoverCard, Kit, Placement};

const HEIGHT: f32 = 6.0;

fn key(part: Part) -> &'static str {
    match part {
        Part::Other => "other",
        Part::Model => "model",
        Part::Context => "context",
        Part::Drafter => "drafter",
        Part::Working => "working",
        Part::Free => "free",
    }
}

fn name(part: Part) -> &'static str {
    match part {
        Part::Other => "Other programs",
        Part::Model => "Model",
        Part::Context => "Context",
        Part::Drafter => "Drafter",
        Part::Working => "Working memory",
        Part::Free => "Free",
    }
}

/// One colour per part, in a fixed order that keeps neighbours apart for colour-blind eyes too.
/// Free memory is the empty track; other programs are neutral.
fn colour(part: Part, k: &Kit, overflow: bool) -> Color {
    let (light, dark) = match part {
        Part::Other => (0x008a_8f98, 0x0073_7780),
        Part::Model => (0x0025_7de0, 0x0033_8ced),
        Part::Context => (0x00f4_7230, 0x00e7_6624),
        Part::Drafter => (0x0000_b894, 0x0000_a888),
        Part::Working => (0x00f2_a600, 0x00d2_8e05),
        Part::Free => return if overflow { k.c.danger.icon } else { k.c.pressed },
    };
    Color::srgb(if k.dark { dark } else { light })
}

fn overflowed(s: &AppState) -> bool {
    matches!(s.run, Run::Running { overflow: true, .. })
}

/// Each block is exactly its share of the bar wide, with a 2 point gap to the next.
fn bar(segments: &[Segment], total_mib: u64, overflow: bool, k: &Kit) -> El {
    let mut bar = row().w_full().h(HEIGHT).clip_rounded(HEIGHT / 2.0);
    for segment in segments {
        bar = bar.child(
            el().key(format!("seg:{}", key(segment.part)))
                .w_frac(segment.mib as f32 / total_mib as f32)
                .h_full()
                .px(1.0)
                .child(el().w_full().h_full().fill(colour(segment.part, k, overflow))),
        );
    }
    bar
}

/// The bar and its one line, at the bottom of the sidebar.
pub fn strip(s: &AppState, k: &Kit, layer: &mut Vec<El>) -> El {
    let area = col().key("strip-area").w_full().px(8.0).gap(8.0);
    let (Some(gpu), Some(segments)) = (&s.gpu, s.strip()) else {
        return area.child(quiet("GPU memory cannot be read (nvidia-smi not found)", k).wrap());
    };
    let overflow = overflowed(s);
    let line = if overflow {
        quiet("GPU memory overflowed", k).color(k.c.danger.fg)
    } else {
        let free = gb(gpu.total_mib.saturating_sub(gpu.used_mib));
        quiet(format!("{free} GB free of {} GB", gb(gpu.total_mib)), k)
    };
    let trigger = area
        .child(bar(&segments, gpu.total_mib, overflow, k).key("strip"))
        .child(line)
        .focusable(true)
        .role("group")
        .label("GPU memory")
        .on_hover_change(|s: &mut AppState, over, _| s.point_at(Over::MemoryBar, over));
    HoverCard::new("memory")
        .trigger(trigger)
        .open(s.over == Over::MemoryBar)
        .placement(Placement::TopStart)
        .gutter(8.0)
        .width(248.0)
        .label("GPU memory")
        .on_trigger_focus(|s: &mut AppState, focused| s.point_at(Over::MemoryBar, focused))
        .on_escape(|s: &mut AppState, _: &mut Tx| s.point_at(Over::MemoryBar, false))
        .child(parts(s, &segments, overflow, k))
        .build(k, layer)
}

fn figure(swatch: Option<Color>, words: &str, mib: u64, k: &Kit) -> El {
    let dot = el().size(8.0, 8.0).radius(4.0);
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(if let Some(ink) = swatch { dot.fill(ink) } else { dot })
        .child(text(words).font(k.ty.ui).color(k.c.text_muted).grow(1.0))
        .child(value(format!("{} GB", gb(mib)), k))
}

/// A line per part of the bar, and what is kept free of it.
fn parts(s: &AppState, segments: &[Segment], overflow: bool, k: &Kit) -> El {
    let mut body = col().w_full().padding(8.0).gap(6.0);
    for segment in segments {
        body = body.child(figure(Some(colour(segment.part, k, overflow)), name(segment.part), segment.mib, k));
    }
    body.child(figure(None, "Safety margin kept free", s.safety_mib, k))
}
