//! The sidebar: what can be added, the models, a download under way and the card's memory.

use super::group::{ember, quiet};
use super::{choose_file, memory, open_download, transfer};
use crate::gui::core::ModelInfo;
use crate::gui::state::{AppState, Page, Run};
use crate::hf;
use rune::{El, Icon, el, oklch, row, text};
use rune_kit::shell::{Sidebar, SidebarRow, SidebarSection};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, ListRow, Spinner, glyphs};
use rune_theme_opencode::icons;

/// Rune's icon sets have a stop square but no play triangle.
static PLAY: Icon =
    Icon { name: "ember-play", view: 16.0, body: r#"<path d="M4.500 3V13L13 8L4.500 3Z" fill="currentColor"/>"# };

/// A letter on a colour that follows from the name, so the same model always looks the same.
fn avatar(name: &str, k: &Kit) -> El {
    let hue = name.bytes().fold(0_u16, |hue, b| (hue * 31 + u16::from(b)) % 360);
    let letter = name.chars().next().unwrap_or('?').to_uppercase().to_string();
    row()
        .size(16.0, 16.0)
        .center()
        .radius(4.0)
        .fill(oklch(0.62, 0.12, f32::from(hue)))
        .child(text(letter).font(k.ty.small_medium).color(k.c.white))
}

/// Start or Stop on the row itself. A model that is stopping has neither.
fn row_button(s: &AppState, m: &ModelInfo, k: &Kit) -> Option<El> {
    let small = |glyph, label: &str| {
        IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Small).help(label)
    };
    match s.slot(&m.name) {
        Some(Run::Stopping { .. }) => None,
        Some(Run::Starting { .. } | Run::Running { .. }) => Some(
            small(&icons::STOP, "Stop").on_press(AppState::press_stop).build(k).key(format!("row-stop:{}", m.name)),
        ),
        None | Some(Run::Idle | Run::Failed { .. }) => {
            let name = m.name.clone();
            Some(
                small(&PLAY, "Start")
                    .disabled(m.missing || s.is_busy())
                    .on_press(move |s: &mut AppState| s.press_start(&name, false))
                    .build(k)
                    .key(format!("row-start:{}", m.name)),
            )
        }
    }
}

/// A kit list row rather than the shell's sidebar row: a long name takes two lines, and the button
/// at its end is a control of its own.
fn model_row(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    let (base, version) = hf::split_quant(&m.name);
    let spinner = || Spinner::new().color(k.c.icon_muted).build(k);
    let (doing, status) = match s.slot(&m.name) {
        None | Some(Run::Idle) if m.missing => ("file missing".to_string(), None),
        None | Some(Run::Idle) => (super::group::size(m.size_bytes), None),
        Some(Run::Starting { .. }) => ("loading…".into(), Some(spinner())),
        Some(Run::Stopping { .. }) => ("stopping…".into(), Some(spinner())),
        Some(Run::Running { .. }) => ("running".into(), Some(el().size(7.0, 7.0).radius(3.5).fill(ember(k)))),
        Some(Run::Failed { .. }) => ("stopped with an error".into(), None),
    };
    let under = version.map_or_else(|| doing.clone(), |v| format!("{v} · {doing}"));
    let name = m.name.clone();
    let (title, font) = (base.to_string(), k.ty.ui_medium.lh(17.0));
    let mut line = ListRow::new(base)
        .control_size(ControlSize::Small)
        .title_with(move |_, ink| text(title).key("title").font(font).color(ink).wrap().max_lines(2).w_full())
        .description(under)
        .leading(avatar(base, k))
        .selected(s.page == Page::Models && s.selected() == Some(m.name.as_str()))
        .on_press(move |s: &mut AppState| s.select(&name));
    if let Some(status) = status {
        line = line.trailing_accessory(status);
    }
    if let Some(button) = row_button(s, m, k) {
        line = line.trailing(button);
    }
    line.build(k).key(format!("select:{}", m.name))
}

pub fn build(s: &AppState, k: &Kit, layer: &mut Vec<El>) -> El {
    let mut sidebar = Sidebar::new()
        .label("Models")
        .inset(0.0)
        .header_gap(4.0)
        .header_padding(0.0, 12.0)
        .row_gap(4.0)
        .header(
            SidebarRow::new("Download a model")
                .icon(&icons::DOWNLOAD)
                .height(32.0)
                .selected(s.page == Page::Download)
                .on_select(open_download)
                .build(k)
                .key("page:download"),
        )
        .header(
            SidebarRow::new("Add a file from disk")
                .icon(&glyphs::PLUS)
                .height(32.0)
                .on_select(choose_file)
                .build(k)
                .key("add-file"),
        );
    let stray = s.stray();
    let rows: Vec<El> = stray.iter().chain(&s.models).map(|m| model_row(s, m, k)).collect();
    if !rows.is_empty() {
        sidebar = sidebar.section(SidebarSection::new("Models").rows(rows));
    }
    if let Some(line) = s.transfer.as_ref().and_then(|t| transfer::row_of(t, k)) {
        sidebar = sidebar.footer(line);
    }
    let engine = s.engine.clone().unwrap_or_else(|| "not fetched yet".into());
    sidebar
        .footer(memory::strip(s, k, layer))
        .footer(quiet(format!("Engine {engine}"), k).key("engine").color(k.c.text_faint).truncate().px(8.0))
        .build(k)
}
