//! The memory strip: where the card's memory goes, always visible at the bottom.

use super::PAD;
use super::theme::{NUMBER, ink, quiet};
use crate::gui::state::{AppState, Run, gb};
use crate::memory::{Part, Segment};
use rune::{Color, El, col, el, icon, row, text, tok};
use rune_kit::{ButtonVariant, Kit};
use rune_theme_opencode::icons;

const BAR_HEIGHT: f32 = 30.0;

fn name(part: Part) -> &'static str {
    match part {
        Part::Other => "other",
        Part::Model => "model",
        Part::Context => "context",
        Part::Drafter => "drafter",
        Part::Working => "working",
        Part::Free => "free",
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
        Part::Free => return if overflow { k.c.danger.icon } else { k.c.layer_02 },
    };
    Color::srgb(if k.dark { dark } else { light })
}

fn legend(segment: Segment, k: &Kit, overflow: bool) -> El {
    let dot = el().size(9.0, 9.0).radius(3.0).fill(colour(segment.part, k, overflow));
    let dot = if segment.part == Part::Free { dot.border(1.0, k.c.border_strong) } else { dot };
    row()
        .key(format!("legend:{}", name(segment.part)))
        .gap(6.0)
        .items_center()
        .child(dot)
        .child(text(format!("{} {}", name(segment.part), gb(segment.mib))).font(NUMBER).color(k.c.text_muted).nowrap())
}

/// One block: exactly its share wide, with a 2 point gap to the next and its name when it has room.
fn block(segment: Segment, share: f32, k: &Kit, overflow: bool) -> El {
    let label = format!("{} {}", name(segment.part), gb(segment.mib));
    let ink = if segment.part == Part::Free && !overflow { k.c.text_muted } else { ink() };
    let mut face = row().w_full().h_full().radius(6.0).center().clip_x().fill(colour(segment.part, k, overflow));
    // about 6.6 points a letter at this size, plus room on both sides
    if share > label.len() as f32 * 6.6 + 14.0 {
        face = face.child(text(label).font(NUMBER).color(ink).nowrap());
    }
    el().key(format!("seg:{}", name(segment.part)))
        .animated_width(share, tok::motion::CALM)
        .h_full()
        .px(1.0)
        .child(face)
}

fn heading(s: &AppState, k: &Kit, overflow: bool) -> El {
    let line = row().w_full().h(18.0).items_center().gap(8.0);
    let Some(gpu) = &s.gpu else { return line };
    let free = gb(gpu.total_mib.saturating_sub(gpu.used_mib));
    let (word, ink) =
        if overflow { ("Overflowed".to_string(), k.c.danger.fg) } else { (format!("{free} GB free"), k.c.text_base) };
    line.child(text("GPU memory").font(k.ty.text_xsmall_medium).color(k.c.text_base).nowrap())
        .child(quiet(gpu.name.trim_start_matches("NVIDIA GeForce ").to_string(), k))
        .child(el().grow(1.0))
        .child(text(word).font(k.ty.text_xsmall_medium).color(ink).nowrap())
        .child(quiet(format!("of {} GB", gb(gpu.total_mib)), k))
}

/// `width` is the room the bar has, in points.
pub fn strip(s: &AppState, k: &Kit, width: f32) -> El {
    let area = col()
        .key("strip-area")
        .w_full()
        .px(PAD)
        .pt(12.0)
        .pb(14.0)
        .gap(9.0)
        .fill(k.c.bg_base)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted);
    let (Some(gpu), Some(segments)) = (&s.gpu, s.strip()) else {
        return area.child(quiet("GPU memory cannot be read (nvidia-smi not found)", k));
    };
    let overflow = matches!(s.run, Run::Running { overflow: true, .. });
    let total = gpu.total_mib as f32;
    let mut labels = row().key("legend").w_full().gap(14.0).items_center();
    let mut bar = row().key("strip").w(width).h(BAR_HEIGHT).clip_rounded(8.0);
    for segment in segments {
        labels = labels.child(legend(segment, k, overflow));
        bar = bar.child(block(segment, width * segment.mib as f32 / total, k, overflow));
    }
    // where the safety margin starts: a model should not grow past this
    let margin_at = width * (gpu.total_mib.saturating_sub(s.safety_mib)) as f32 / total;
    // a tick on each side of the bar, so it never crosses a label
    let tick = |y: f32| el().absolute(margin_at - 1.0, y).size(2.0, 5.0).fill(k.c.text_base);
    let mut frame = el().w(width).h(BAR_HEIGHT).child(bar).child(tick(-5.0)).child(tick(BAR_HEIGHT));
    if overflow {
        // a danger outline around the whole bar
        frame = frame.child(
            el().absolute(-3.0, -3.0).size(width + 6.0, BAR_HEIGHT + 6.0).radius(11.0).border(2.0, k.c.danger.icon),
        );
    }
    let margin = row()
        .gap(6.0)
        .items_center()
        .child(el().size(2.0, 11.0).radius(1.0).fill(k.c.text_base))
        .child(text(format!("safety margin {}", gb(s.safety_mib))).font(NUMBER).color(k.c.text_muted).nowrap());
    area.child(heading(s, k, overflow)).child(frame).child(labels.child(el().grow(1.0)).child(margin))
}

pub fn overflow_banner(k: &Kit) -> El {
    row()
        .key("overflow")
        .w_full()
        .px(PAD)
        .py(10.0)
        .gap(12.0)
        .items_center()
        .fill(k.c.danger.bg)
        .child(icon(&icons::OUTLINE_HEXAGONAL_WARNING, 18.0).color(k.c.danger.icon))
        .child(
            text("The model overflowed into system RAM. It will be slow and the PC may stutter.")
                .font(k.ty.text_small_medium)
                .color(k.c.text_base)
                .wrap()
                .grow(1.0),
        )
        .child(
            super::theme::action("Stop", &super::theme::STOP, ButtonVariant::Danger)
                .on_press(AppState::press_stop)
                .build(k)
                .key("overflow:stop"),
        )
}
