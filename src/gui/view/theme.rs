//! ember's look: the opencode kit's type, spacing and icons, with ember's warm orange as the one
//! accent on deep neutral surfaces, and the small pieces every page is made of.

use rune::{Color, El, Icon, TextStyle, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, CheckboxColors, ControlSize, Kit, StateColors};
use std::sync::OnceLock;

/// Text on the accent and on the memory strip's colours: dark ink reads on all of them.
pub fn ink() -> Color {
    Color::srgb(0x000c_0c0d)
}

pub const BRAND: TextStyle = TextStyle::new(16.0, 650.0).lh(20.0).tracking(-0.2);
pub const TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0).tracking(-0.1);
pub const FIGURE: TextStyle = TextStyle::new(34.0, 650.0).lh(38.0).tracking(-0.8).features("'tnum' 1");
pub const NUMBER: TextStyle = TextStyle::new(12.0, 500.0).lh(16.0).features("'tnum' 1");
pub const EYEBROW: TextStyle = TextStyle::new(11.0, 600.0).lh(14.0).tracking(0.3);

pub static FLAME: Icon = Icon {
    name: "ember-flame",
    view: 16.0,
    body: r#"<path d="M8.6 1.2c.5 2.7 3.9 4.2 3.9 8A4.5 4.5 0 0 1 8 13.9a4.500 4.500 0 0 1-4.500-4.600c0-1.900 1-3.100 1.900-4 .2 1.200.700 1.900 1.400 2.200C6.600 5.200 7.100 2.900 8.600 1.200Z" fill="currentColor"/>"#,
};
pub static PLAY: Icon = Icon {
    name: "ember-play",
    view: 16.0,
    body: r#"<path d="M5 3.600c0-.700.750-1.130 1.350-.780l6.300 3.650c.600.350.600 1.220 0 1.560l-6.300 3.650C5.750 12.030 5 11.600 5 10.900V3.600Z" transform="translate(0 .75)" fill="currentColor"/>"#,
};
pub static STOP: Icon = Icon {
    name: "ember-stop",
    view: 16.0,
    body: r#"<rect x="4" y="4" width="8" height="8" rx="1.5" fill="currentColor"/>"#,
};

/// ember's own colour, for the primary action and the running state.
pub fn accent(k: &Kit) -> Color {
    Color::srgb(if k.dark { 0x00e7_6624 } else { 0x00d9_5a1b })
}

/// The mark's two ends, lighter at the top.
pub fn flame(k: &Kit) -> (Color, Color) {
    (Color::srgb(0x00ff_9a4d), accent(k))
}

/// The accent as text on a surface: dark enough on white to be read at small sizes.
pub fn accent_text(k: &Kit) -> Color {
    Color::srgb(if k.dark { 0x00ff_8a4a } else { 0x00b8_4510 })
}

pub fn shade(k: &Kit) -> Color {
    Color::BLACK.alpha(if k.dark { 0.45 } else { 0.10 })
}

pub fn kit(dark: bool) -> &'static Kit {
    static DARK: OnceLock<Kit> = OnceLock::new();
    static LIGHT: OnceLock<Kit> = OnceLock::new();
    if dark { DARK.get_or_init(|| build(true)) } else { LIGHT.get_or_init(|| build(false)) }
}

fn build(dark: bool) -> Kit {
    let mut k = rune_theme_opencode::kit(dark).clone();
    let accent = accent(&k);
    let c = &mut k.c;
    if dark {
        c.page = Color::srgb(0x000e_0e10);
        c.bg_base = Color::srgb(0x0016_1618);
        c.layer_01 = Color::srgb(0x0018_181b);
        c.layer_02 = Color::srgb(0x0023_2327);
        c.bg_deep = Color::srgb(0x000a_0a0b);
        c.text_muted = Color::srgb(0x00a0_a0a8);
        c.text_faint = Color::srgb(0x0085_858e);
    } else {
        c.page = Color::srgb(0x00f6_f5f3);
        c.bg_base = Color::WHITE;
        c.layer_01 = Color::WHITE;
        c.layer_02 = Color::srgb(0x00ed_ecea);
        c.bg_deep = Color::srgb(0x00f3_f2f0);
        c.text_muted = Color::srgb(0x005f_5f66);
        c.text_faint = Color::srgb(0x006e_6e76);
    }
    // calmer than the kit's green, which glows on dark
    c.success.icon = Color::srgb(if dark { 0x003f_b96a } else { 0x001f_8a4c });
    // the primary button
    c.bg_icon_button_contrast = accent;
    c.submit_highlight = Color::WHITE.alpha(0.18);
    c.submit_hover = Color::WHITE.alpha(0.12);
    c.submit_fg = ink();
    c.submit_icon = ink();
    c.border_focus = accent;
    c.bg_accent = accent;
    c.text_accent = Color::srgb(if dark { 0x00ff_8a4a } else { 0x00b8_4510 });
    c.icon_accent = accent;
    // the neutral button's soft edge: the contrast one is a black line, too hard around orange
    k.elevation.button_contrast.clone_from(&k.elevation.button_neutral);
    k.metrics.checkbox = Some(CheckboxColors { fill: accent, border: accent, mark: ink(), ..CheckboxColors::kit(&k) });
    k
}

/// A faint warmth behind the top of the window.
pub fn warm(k: &Kit) -> El {
    let glow = accent(k).alpha(if k.dark { 0.10 } else { 0.07 });
    el().key("warmth").pin(Some(0.0), Some(0.0), Some(0.0), None).h(260.0).inert().gradient(glow, accent(k).alpha(0.0))
}

/// Blurs what is behind and tints it with the page.
pub fn glass(e: El, k: &Kit) -> El {
    e.backdrop_blur(18.0).fill(k.c.bg_base.alpha(if k.dark { 0.72 } else { 0.78 }))
}

pub fn card(e: El, k: &Kit) -> El {
    let e = e.w_full().radius(14.0).fill(k.c.layer_01).border(1.0, k.c.border_muted);
    if k.dark { e } else { e.shadow(1.0, 3.0, Color::BLACK.alpha(0.05)) }
}

pub fn quiet(line: impl Into<String>, k: &Kit) -> El {
    text(line.into()).font(k.ty.text_xsmall).color(k.c.text_muted).nowrap()
}

fn pill(k: &Kit) -> El {
    row().h(24.0).px(9.0).gap(6.0).items_center().radius(12.0).fill(k.c.layer_02)
}

pub fn chip_with(glyph: &'static Icon, label: impl Into<String>, k: &Kit) -> El {
    pill(k)
        .child(icon(glyph, 14.0).color(k.c.icon_muted))
        .child(text(label.into()).font(NUMBER).color(k.c.text_muted).nowrap())
}

/// A model's quantisation, beside its name.
pub fn quant(label: &str, k: &Kit) -> El {
    row()
        .h(20.0)
        .px(7.0)
        .items_center()
        .radius(6.0)
        .fill(accent(k).alpha(if k.dark { 0.16 } else { 0.10 }))
        .child(text(label).font(NUMBER).color(accent_text(k)).nowrap())
}

/// A status that needs its own colours, such as "file missing".
pub fn status(glyph: &'static Icon, label: &str, c: StateColors) -> El {
    row()
        .h(24.0)
        .px(9.0)
        .gap(6.0)
        .items_center()
        .radius(12.0)
        .fill(c.bg)
        .child(icon(glyph, 14.0).color(c.icon))
        .child(text(label).font(NUMBER).color(c.fg).nowrap())
}

/// The kit's button with an icon before its words.
pub fn action(label: &str, glyph: &'static Icon, variant: ButtonVariant) -> Button {
    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Large)
        .leading_with(move |ink| icon(glyph, 16.0).color(ink))
}

/// Bytes for a person: GB with one decimal, MB below a tenth of that.
pub fn size(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= 100 * MIB {
        format!("{} GB", crate::gui::state::gb(bytes / MIB))
    } else {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    }
}
