//! What the window draws, on Rune's own shell and stock controls at their default look. Every
//! function here is a pure function of `AppState`: handlers call the state's action functions and
//! nothing else.

mod dialogs;
mod download;
mod group;
mod memory;
mod model;
mod sidebar;
mod transfer;

use super::state::{AppState, Over, Page, Phase, Transfer};
use crate::hf;
use rune::{Cx, El, FileDialogOptions, ScrollSpec, Transition, Tx, col, el, icon, text};
use rune_kit::shell::{SidebarToggle, SplitView, Toolbar};
use rune_kit::{ControlSize, Kit, Toast, ToastRegion};
use rune_theme_opencode::icons;

pub fn root(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let k = &kit(cx.system_dark());
    let mut layer = Vec::new();
    let (title, main) = match s.page {
        Page::Models => model::page(s, k),
        Page::Download => ("Download".to_string(), download::page(s, k)),
    };
    let shell = SplitView::new(main)
        .sidebar(&s.sidebar, |s: &mut AppState| &mut s.sidebar, sidebar::build(s, k, &mut layer))
        .toolbar(Toolbar::new().title(title))
        .titlebar_inset(cx.titlebar_inset())
        .frame_inset(8.0)
        .toolbar_in_panel()
        .sidebar_padding(10.0, 10.0)
        .sidebar_toggle(SidebarToggle::new().size(ControlSize::Large).edge(18.0).in_header())
        .reduced_motion(cx.is_reduced_motion())
        .build(k);
    let mut page = col()
        .key("page")
        .w_full()
        .h_full()
        .accepts_extensions(&["gguf"])
        .on_drop_hover_within(|s: &mut AppState, over, _| s.point_at(Over::WindowWithFile, over))
        .on_drop_files(|s: &mut AppState, files, _| s.drop_files(files))
        .child(shell);
    if s.over == Over::WindowWithFile {
        page = page.child(drop_overlay(k));
    }
    let mut toasts = Vec::new();
    if let Some(Transfer { phase: Phase::Done(name), .. }) = &s.transfer {
        let name = hf::split_quant(name).0;
        toasts.push(
            Toast::new("downloaded", format!("{name} is downloaded."))
                .wrap_title(true)
                .action(k, "Open", true, |s: &mut AppState, _| s.show_downloaded())
                .on_close(AppState::dismiss_download)
                .build(k),
        );
    }
    if let Some(notice) = &s.notice {
        toasts.push(Toast::new("notice", notice.as_str()).wrap_title(true).on_close(AppState::dismiss_notice).build(k));
    }
    if !toasts.is_empty() {
        // above the fixed area of the Download page, when it has one
        let bottom = if s.page == Page::Download && s.downloadable().is_some() { 140.0 } else { 24.0 };
        let region = ToastRegion::new().pin(None, None, Some(24.0), Some(bottom));
        layer.push(toasts.into_iter().fold(region, ToastRegion::toast).build(k));
    }
    dialogs::build(s, k, &mut layer);
    rune_kit::root(page, layer)
}

/// Rune's neutral kit. Its faint dark overlays (hairlines, the selected row) are drawn for blending
/// in linear light, as Rune's demos do; in the default blending they nearly vanish, so on dark they
/// get the strength they have in the demos.
fn kit(dark: bool) -> Kit {
    let mut k = Kit::neutral(dark);
    if dark {
        let line = k.c.white.alpha(0.17);
        let c = &mut k.c;
        (c.border_muted, c.border_base, c.border_strong, c.border_weak) = (line, line, line, line);
        (c.hover, c.pressed) = (c.white.alpha(0.08), c.white.alpha(0.15));
        (c.layer_02, c.layer_03, c.surface_base) = (line, c.white.alpha(0.24), line);
        let e = &mut k.elevation;
        for ring in [&mut e.raised, &mut e.floating, &mut e.overlay, &mut e.button_neutral] {
            if let Some(ring) = ring.last_mut() {
                ring.color = line;
            }
        }
    }
    k
}

/// The scrolling part of a page: its groups in one centred column.
fn scroller(key: impl Into<String>, groups: impl IntoIterator<Item = El>) -> El {
    col()
        .key(key.into())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .clip_fade(0.0, 8.0, 0.0, 24.0)
        .px(24.0)
        .pt(16.0)
        .pb(24.0)
        .items_center()
        .child(col().w_full().max_w(640.0).gap(24.0).children(groups))
}

/// Opens the Download page and looks at the clipboard, to offer a model link found there.
fn open_download(s: &mut AppState, tx: &mut Tx) {
    s.show_page(Page::Download);
    tx.focus_when_shown("link", false);
    tx.read_clipboard(|s: &mut AppState, content, _| s.clipboard_read(content.text()));
}

fn choose_file(_: &mut AppState, tx: &mut Tx) {
    let mut options = FileDialogOptions::new().filter("GGUF model", &["gguf"]);
    options.title = "Add a model file".into();
    tx.open_file::<AppState>(options, |s, result, _| s.file_chosen(result.map_err(|e| e.0)));
}

/// Covers the window while a model file is held over it.
fn drop_overlay(k: &Kit) -> El {
    el().key("drop-overlay")
        .transition(Transition::opacity())
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .inert()
        .padding(8.0)
        .fill(k.c.bg_deep.alpha(0.97))
        .child(
            col()
                .w_full()
                .h_full()
                .center()
                .gap(12.0)
                .radius(k.radius.lg)
                .border(1.0, k.c.border_strong)
                .border_dash(6.0, 5.0)
                .child(icon(&icons::DOWNLOAD, 24.0).color(k.c.icon_muted))
                .child(text("Drop to add the model").font(k.ty.body_medium).color(k.c.text_base)),
        )
}
