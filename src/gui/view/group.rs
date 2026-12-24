//! Groups of rows in the manner of Rune's settings demo: a quiet title over a card, each row with
//! its label on the left and one control or figure on the right.

use rune::{Color, El, col, el, row, text};
use rune_kit::Kit;

/// A card of rows with a hairline between them.
pub fn card(rows: impl IntoIterator<Item = El>, k: &Kit) -> El {
    let mut card = col().w_full().radius(k.radius.lg).fill(k.c.layer_01).border(1.0, k.c.border_muted);
    for (i, line) in rows.into_iter().enumerate() {
        if i > 0 {
            card = card.child(el().h(1.0).mx(16.0).fill(k.c.border_muted).a11y_hidden());
        }
        card = card.child(line);
    }
    card
}

pub fn group(title: &str, rows: impl IntoIterator<Item = El>, k: &Kit) -> El {
    col()
        .w_full()
        .gap(8.0)
        .child(text(title).font(k.ty.ui_medium).color(k.c.text_muted).truncate().ml(16.0))
        .child(card(rows, k))
}

fn line(label: El, control: El) -> El {
    row().w_full().min_h(48.0).px(16.0).py(8.0).gap(16.0).center_y().child(label.grow(1.0).shrink()).child(control)
}

fn label(words: &str, k: &Kit) -> El {
    text(words).font(k.ty.ui).color(k.c.text_base).truncate()
}

pub fn setting(words: &str, control: El, k: &Kit) -> El {
    line(label(words, k), control)
}

/// A row with a second, muted line under its label.
pub fn setting_with(words: &str, about: &str, control: El, k: &Kit) -> El {
    let about = text(about).font(k.ty.small.lh(14.0)).color(k.c.text_muted).truncate().w_full();
    line(col().min_w(0.0).gap(2.0).child(label(words, k).w_full()).child(about), control)
}

/// A figure or a word on the right of a row.
pub fn value(words: impl Into<String>, k: &Kit) -> El {
    text(words.into()).font(k.ty.ui.features("'tnum' 1")).color(k.c.text_muted).nowrap()
}

/// A line of small muted text.
pub fn quiet(words: impl Into<String>, k: &Kit) -> El {
    text(words.into()).font(k.ty.small.lh(16.0).features("'tnum' 1")).color(k.c.text_muted)
}

/// ember's own colour. It marks the running model and nothing else.
pub fn ember(k: &Kit) -> Color {
    Color::srgb(if k.dark { 0x00e7_6624 } else { 0x00d9_5a1b })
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
