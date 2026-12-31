//! The look the owner approved (`docs/design/ember-window-design.html`, "settings demo" look): Rune's
//! kit with its own metrics and colours set to those values. Views take every colour from here.

use crate::memory::Part;
use rune::{Color, Shadow};
use rune_kit::{
    BadgeMetrics, ButtonMetrics, BySize, Kit, PopoverMetrics, ProgressMetrics, SegmentedLook, SegmentedMetrics,
    SwitchLook, SwitchMetrics,
};

/// Height of the bar on top, which is also what moves the window.
pub const TITLE_BAR: f32 = 48.0;

/// Height of the one large button, Start or Stop.
pub const HERO_BUTTON: f32 = 44.0;

/// Between a notice and the edges of the window.
pub const NOTICE_MARGIN: f32 = 24.0;

/// From the bottom of the window to a notice that must not cover the memory band.
pub const ABOVE_MEMORY: f32 = 203.0;

/// The colours, as `0xRRGGBB`. All of them are opaque, so blending does not change them.
struct Colours {
    page: u32,
    card: u32,
    line: u32,
    separator: u32,
    track: u32,
    off: u32,
    indicator: u32,
    ink: u32,
    muted: u32,
    accent: u32,
    free: u32,
    danger: u32,
}

const DARK: Colours = Colours {
    page: 0x0012_1315,
    card: 0x001c_1d20,
    line: 0x0042_4343,
    separator: 0x0049_494a,
    track: 0x0046_4647,
    off: 0x0057_5758,
    indicator: 0x004e_5053,
    ink: 0x00f0_f0f2,
    muted: 0x00a3_a5aa,
    accent: 0x0043_92f7,
    free: 0x003b_3c3e,
    danger: 0x00f7_9a9a,
};

const LIGHT: Colours = Colours {
    page: 0x00f0_f1f3,
    card: 0x00ff_ffff,
    line: 0x00e0_e0e0,
    separator: 0x00de_dede,
    track: 0x00da_dbde,
    off: 0x00b9_bbc0,
    indicator: 0x00ff_ffff,
    ink: 0x001a_1b1e,
    muted: 0x005f_6167,
    accent: 0x0024_72d4,
    free: 0x00d5_d6da,
    danger: 0x00a3_201a,
};

pub fn kit(dark: bool) -> Kit {
    let look = if dark { &DARK } else { &LIGHT };
    let mut k = Kit::neutral(dark);
    colours(&mut k, look);
    metrics(&mut k, look);
    k
}

fn colours(k: &mut Kit, look: &Colours) {
    let line = Color::srgb(look.line);
    let c = &mut k.c;
    (c.page, c.bg_deep) = (Color::srgb(look.page), Color::srgb(look.page));
    let card = Color::srgb(look.card);
    (c.bg_base, c.layer_01, c.surface_raised, c.surface_raised_base) = (card, card, card, card);
    (c.border_base, c.border_strong, c.border_weak) = (line, line, line);
    c.border_muted = Color::srgb(look.separator);
    let track = Color::srgb(look.track);
    (c.bg_button_neutral, c.layer_02) = (track, track);
    // the switch that is off, and the rails of a progress bar and a slider
    let off = Color::srgb(look.off);
    (c.layer_04, c.surface_base, c.layer_03) = (off, off, off);
    // the part of the memory bar that nothing uses
    c.surface_weak = Color::srgb(look.free);
    let ink = Color::srgb(look.ink);
    (c.text_base, c.text_strong, c.std_text, c.icon_base) = (ink, ink, ink, ink);
    let muted = Color::srgb(look.muted);
    (c.text_muted, c.text_faint, c.text_weak, c.icon_muted) = (muted, muted, muted, muted);
    let accent = Color::srgb(look.accent);
    (c.bg_accent, c.border_active, c.border_focus, c.text_accent) = (accent, accent, accent, accent);
    // the main button is blue with white words
    (c.bg_icon_button_contrast, c.submit_fg, c.submit_icon) = (accent, c.white, c.white);
    c.submit_highlight = c.white.alpha(0.0);
    c.hover = if k.dark { c.white.alpha(0.08) } else { c.black.alpha(0.06) };
    c.pressed = if k.dark { c.white.alpha(0.15) } else { c.black.alpha(0.12) };
    c.danger.fg = Color::srgb(look.danger);
}

fn metrics(k: &mut Kit, look: &Colours) {
    let (shadow, soft) = (k.c.black.alpha(0.42), k.c.black.alpha(0.28));
    let (shadow, soft) = if k.dark { (shadow, soft) } else { (shadow.alpha(0.16), soft.alpha(0.07)) };
    let ring = Shadow { spread: 1.0, color: Color::srgb(look.line), ..Shadow::default() };
    let e = &mut k.elevation;
    e.raised = vec![drop(1.0, 2.0, shadow), drop(8.0, 24.0, soft)];
    (e.button_neutral, e.button_contrast) = (Vec::new(), Vec::new());
    e.floating = vec![drop(8.0, 28.0, shadow), ring];
    // what a popover draws; its border is its own
    e.md = vec![drop(8.0, 28.0, shadow)];
    // the knob of a switch and the pill of a segmented control
    e.elements = vec![drop(1.0, 3.0, shadow)];
    let border = Shadow { inset: true, ..ring };
    k.elevation = k.elevation.clone().with_input(vec![border]);

    let border_color = Some(Color::srgb(look.line));
    let popover = PopoverMetrics { border_width: 1.0, border_color, ..PopoverMetrics::kit(k) };
    let button = |height, padding_x, radius| ButtonMetrics { height, padding_x, radius, icon: 16.0 };
    let m = &mut k.metrics;
    m.button = Some(BySize {
        mini: button(20.0, 8.0, 6.0),
        small: button(24.0, 8.0, 6.0),
        regular: button(28.0, 12.0, 8.0),
        large: button(32.0, 12.0, 8.0),
        extra_large: button(36.0, 24.0, 8.0),
    });
    let switch =
        SwitchMetrics { track_width: 38.0, track_height: 22.0, knob_width: 18.0, knob_height: 18.0, inset: 2.0 };
    m.switch = Some(BySize { mini: switch, small: switch, regular: switch, large: switch, extra_large: switch });
    let clear = k.c.black.alpha(0.0);
    m.switch_look = Some(SwitchLook {
        sheen: false,
        knob_depth: false,
        track_border: 0.0,
        track_border_off: clear,
        track_border_on: clear,
    });
    m.segmented = Some(SegmentedMetrics { height: 28.0, padding_x: 12.0, radius: 8.0, inset: 2.0, gap: 0.0 });
    m.progress = Some(ProgressMetrics { height: 4.0, border_width: 0.0, track_radius: 2.0, fill_radius: 2.0 });
    m.popover = Some(popover);
    m.badge = Some(BadgeMetrics { height: 16.0, padding_x: 4.0, radius: 2.0, border_width: 0.5 });
    let segments = SegmentedLook {
        track_fill: k.c.layer_02,
        track_border_width: 0.0,
        indicator_fill: Color::srgb(look.indicator),
        indicator_border_width: 0.0,
        indicator_elevated: true,
        ..SegmentedLook::recessed(k)
    };
    k.metrics.segmented_look = Some(segments);
}

fn drop(y: f32, blur: f32, color: Color) -> Shadow {
    Shadow { y, blur, color, ..Shadow::default() }
}

/// ember's own colour. It marks the running model and nothing else.
pub fn ember(k: &Kit) -> Color {
    Color::srgb(if k.dark { 0x00e7_6624 } else { 0x00d9_5a1b })
}

/// One colour per part, in a fixed order that keeps neighbours apart for colour-blind eyes too.
pub fn memory(part: Part, k: &Kit) -> Color {
    let (light, dark) = match part {
        Part::Other => (0x0073_7780, 0x0073_7780),
        Part::Model => (0x0025_7de0, 0x0033_8ced),
        Part::Context => (0x00f4_7230, 0x00e7_6624),
        Part::Drafter => (0x0000_b894, 0x0000_a888),
        Part::Working => (0x00f2_a600, 0x00d2_8e05),
        Part::Free => return k.c.surface_weak,
    };
    Color::srgb(if k.dark { dark } else { light })
}
