//! The pieces every screen is made of: cards, rows with a control on the right, and text.

use crate::gui::state::AppState;
use crate::paths::{Choice, Kind};
use rune::{Color, El, TextStyle, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, SegmentedControl};

/// A raised card with a hairline border.
pub fn panel(k: &Kit) -> El {
    k.elevate(col().radius(12.0).fill(k.c.layer_01).border(1.0, k.c.border_base), &k.elevation.raised)
}

/// Rows with a hairline between them, but none around the `filled` one.
pub fn rows(rows: impl IntoIterator<Item = El>, filled: Option<usize>, k: &Kit) -> El {
    let mut all = col().w_full();
    for (i, line) in rows.into_iter().enumerate() {
        if i > 0 && filled != Some(i) && filled != Some(i - 1) {
            all = all.child(el().h(1.0).mx(12.0).mb(-1.0).fill(k.c.border_muted).a11y_hidden());
        }
        all = all.child(line);
    }
    all
}

/// The quiet title over a card.
pub fn heading(words: &str, k: &Kit) -> El {
    text(words).font(TextStyle::new(11.5, 600.0).lh(16.0)).color(k.c.text_muted).truncate().ml(12.0)
}

/// A row of 44 points: what it is, a muted second line, and a control.
pub fn setting(words: &str, about: Option<&str>, control: El, k: &Kit) -> El {
    named_setting(label(words, k).truncate().w_full(), about, control, k)
}

pub fn label(words: &str, k: &Kit) -> El {
    text(words).font(k.ty.ui).color(k.c.text_base)
}

/// The same with more than words for a name.
pub fn named_setting(name: El, about: Option<&str>, control: El, k: &Kit) -> El {
    let about = about.map(|about| quiet(about, k).wrap().w_full());
    let names = col().grow(1.0).shrink().min_w(0.0).child(name).children(about);
    row().w_full().min_h(44.0).px(12.0).py(4.0).gap(12.0).center_y().child(names).child(control)
}

/// Digits that keep their width while they change.
pub fn figures(font: TextStyle) -> TextStyle {
    font.features("'tnum' 1")
}

/// A line of small muted text.
pub fn quiet(words: impl Into<String>, k: &Kit) -> El {
    text(words.into()).font(k.ty.small.lh(16.0)).color(k.c.text_muted)
}

/// A line of muted text at the normal size.
pub fn muted(words: impl Into<String>, k: &Kit) -> El {
    text(words.into()).font(k.ty.ui.lh(20.0)).color(k.c.text_muted)
}

/// A button at the size every ordinary one has. Its words are 12 points, as in the design.
pub fn button(label: &str, variant: ButtonVariant) -> Button {
    let words = label.to_string();
    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Regular)
        .label_with(move |font, ink| text(words).font(TextStyle::new(12.0, 500.0).lh(font.line_height)).color(ink))
}

/// The look of a segmented control: each segment is as wide as its words, so none is cut.
pub fn segments(k: &Kit) -> Kit {
    let mut k = k.clone();
    k.segments_fit_labels = true;
    k.ty.ui = TextStyle::new(12.0, 500.0).lh(16.0);
    if let Some(look) = &mut k.metrics.segmented_look {
        look.inactive_ink = k.c.text_base.alpha(0.85);
    }
    k
}

/// ember's own colour. It marks the running model and nothing else.
pub fn ember(k: &Kit) -> Color {
    Color::srgb(if k.dark { 0x00e7_6624 } else { 0x00d9_5a1b })
}

pub fn dot(ink: Color) -> El {
    el().size(8.0, 8.0).radius(4.0).fill(ink)
}

/// Bytes for a person: GB with one decimal, whole MB below one GB.
pub fn size(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= 1024 * MIB {
        format!("{} GB", crate::gui::state::gb(bytes / MIB))
    } else {
        format!("{} MB", bytes / MIB)
    }
}

/// The choice of an engine. The parts are keyed `key:0` and on.
pub fn engines(
    key: &str,
    chosen: Choice,
    width: f32,
    on_pick: impl Fn(&mut AppState, Choice) + Clone + 'static,
    k: &Kit,
) -> El {
    const ALL: [(Choice, &str); 3] =
        [(Choice::Auto, "Auto"), (Choice::Llama, Kind::Llama.name()), (Choice::Flyx, Kind::Flyx.name())];
    let at = ALL.iter().position(|(choice, _)| *choice == chosen);
    let mut pick = SegmentedControl::new(&ALL.map(|(_, name)| name), at).label("Engine").width(Some(width));
    for i in 0..ALL.len() {
        pick = pick.segment_key(i, format!("{key}:{i}"));
    }
    pick.on_pick(move |s: &mut AppState, i, _| on_pick(s, ALL[i].0)).build(&segments(k))
}

/// "Auto" and these contexts, in tokens. `None` for `chosen` is Auto; another size marks none.
/// The parts are keyed `key:0` for Auto, `key:1` for the first size and so on.
pub fn contexts(
    key: &str,
    sizes: Vec<u32>,
    chosen: Option<u32>,
    width: f32,
    on_pick: impl Fn(&mut AppState, Option<u32>) + Clone + 'static,
    k: &Kit,
) -> El {
    let labels: Vec<String> =
        std::iter::once("Auto".to_string()).chain(sizes.iter().map(|n| format!("{}K", n / 1024))).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let chosen = chosen.map_or(Some(0), |ctx| sizes.iter().position(|n| *n == ctx).map(|i| i + 1));
    let mut pick = SegmentedControl::new(&labels, chosen).label("Context").width(Some(width));
    for i in 0..labels.len() {
        pick = pick.segment_key(i, format!("{key}:{i}"));
    }
    pick.on_pick(move |s: &mut AppState, i, _| on_pick(s, i.checked_sub(1).map(|i| sizes[i]))).build(&segments(k))
}
