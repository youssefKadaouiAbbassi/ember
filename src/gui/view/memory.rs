//! Where the card's memory goes: one slim bar in the sidebar, always visible, and the same bar
//! with its figures on a model's page.

use super::group::{group, quiet, value};
use crate::gui::state::{AppState, Run, gb};
use crate::memory::{Part, Segment};
use rune::{Color, El, col, el, row, text};
use rune_kit::Kit;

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
fn bar(prefix: &str, segments: &[Segment], total_mib: u64, overflow: bool, k: &Kit) -> El {
    let mut bar = row().w_full().h(HEIGHT).clip_rounded(HEIGHT / 2.0);
    for segment in segments {
        bar = bar.child(
            el().key(format!("{prefix}:{}", key(segment.part)))
                .w_frac(segment.mib as f32 / total_mib as f32)
                .h_full()
                .px(1.0)
                .child(el().w_full().h_full().fill(colour(segment.part, k, overflow))),
        );
    }
    bar
}

/// The bar and its one line, at the bottom of the sidebar.
pub fn strip(s: &AppState, k: &Kit) -> El {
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
    area.child(bar("seg", &segments, gpu.total_mib, overflow, k).key("strip")).child(line)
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

/// The same bar with a line per part, on a model's page.
pub fn details(s: &AppState, k: &Kit) -> Option<El> {
    let (gpu, segments) = (s.gpu.as_ref()?, s.strip()?);
    let overflow = overflowed(s);
    let mut body = col()
        .key("memory")
        .w_full()
        .padding(16.0)
        .gap(10.0)
        .child(bar("part", &segments, gpu.total_mib, overflow, k).mb(6.0));
    for segment in segments {
        body = body.child(figure(Some(colour(segment.part, k, overflow)), name(segment.part), segment.mib, k));
    }
    body = body.child(figure(None, "Safety margin kept free", s.safety_mib, k));
    Some(group("GPU memory", [body], k))
}
