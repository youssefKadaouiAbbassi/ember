//! The sidebar: what can be added, the models, a download under way and the card's memory.

use super::group::{ember, quiet};
use super::{choose_file, memory, open_download, transfer};
use crate::gui::core::ModelInfo;
use crate::gui::state::{AppState, Page, Run};
use crate::hf;
use rune::{El, Tx, el, oklch, row, text};
use rune_kit::shell::{RowStatus, Sidebar, SidebarRow, SidebarSection};
use rune_kit::{Kit, glyphs};
use rune_theme_opencode::icons;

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

fn model_row(s: &AppState, m: &ModelInfo, k: &Kit) -> El {
    let (base, version) = hf::split_quant(&m.name);
    let (doing, status) = match s.slot(&m.name) {
        None | Some(Run::Idle) if m.missing => ("file missing".to_string(), None),
        None | Some(Run::Idle) => (super::group::size(m.size_bytes), None),
        Some(Run::Starting { .. }) => ("loading…".into(), Some(RowStatus::Busy)),
        Some(Run::Stopping { .. }) => ("stopping…".into(), Some(RowStatus::Busy)),
        Some(Run::Running { .. }) => {
            ("running".into(), Some(RowStatus::Other(el().size(7.0, 7.0).radius(3.5).fill(ember(k)))))
        }
        Some(Run::Failed { .. }) => ("stopped with an error".into(), None),
    };
    let under = version.map_or_else(|| doing.clone(), |v| format!("{v} · {doing}"));
    let name = m.name.clone();
    let mut line = SidebarRow::new(base)
        .height(45.0)
        .avatar(avatar(base, k))
        .subtitle(under)
        .selected(s.page == Page::Models && s.selected() == Some(m.name.as_str()))
        .on_select(move |s: &mut AppState, _: &mut Tx| s.select(&name));
    if let Some(status) = status {
        line = line.status(status);
    }
    line.build(k).key(format!("select:{}", m.name))
}

pub fn build(s: &AppState, k: &Kit) -> El {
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
    if let Some(transfer) = &s.transfer {
        sidebar = sidebar.footer(transfer::build(transfer, k));
    }
    let engine = s.engine.clone().unwrap_or_else(|| "not fetched yet".into());
    sidebar
        .footer(memory::strip(s, k))
        .footer(quiet(format!("Engine {engine}"), k).key("engine").color(k.c.text_faint).truncate().px(8.0))
        .build(k)
}
