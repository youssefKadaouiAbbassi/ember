//! What the window draws. Every function here is a pure function of `AppState`: handlers call
//! the state's action functions and nothing else.

mod dialogs;
mod download;
mod models;
mod strip;
mod theme;
mod transfer;

use super::state::{AppState, Page, Run};
use rune::{Cx, El, ScrollSpec, Transition, Tx, col, el, icon, row, text};
use rune_kit::{IconButton, IconButtonVariant, Kit, SegmentedControl};
use rune_theme_opencode::icons;
use theme::{chip_with, glass, ink, warm};

/// Space between the window's edge and what it holds.
const PAD: f32 = 20.0;
const BAR_HEIGHT: f32 = 56.0;

pub fn root(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let k = theme::kit(cx.system_dark());
    let width = cx.window_size().0;
    let mut layer = Vec::new();
    let content = match s.page {
        Page::Models => models::page(s, k, &mut layer),
        Page::Download => download::page(s, k),
    };
    // the content scrolls under the top bar, which blurs it
    let mut stage =
        el().key("stage").w_full().grow(1.0).min_h(0.0).clip_x().clip_y().child(content).child(top_bar(s, k));
    if let Some(notice) = &s.notice {
        stage = stage.child(notice_line(notice, k));
    }
    let mut page = col()
        .key("page")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .accepts_extensions(&["gguf"])
        .on_drop_hover_within(|s: &mut AppState, over, _| s.drop_hover = over)
        .on_drop_files(|s: &mut AppState, files, _| s.drop_files(files))
        .child(warm(k))
        .child(stage);
    if s.page == Page::Download
        && let Some(bar) = download::footer(s, k)
    {
        page = page.child(bar);
    }
    if matches!(s.run, Run::Running { overflow: true, .. }) {
        page = page.child(strip::overflow_banner(k));
    }
    if let Some(transfer) = &s.transfer {
        page = page.child(transfer::bar(transfer, k));
    }
    page = page.child(strip::strip(s, k, width - 2.0 * PAD));
    if s.drop_hover {
        page = page.child(drop_overlay(k));
    }
    dialogs::build(s, k, &mut layer);
    rune_kit::root(page, layer)
}

/// The scrolling part of a page. It starts below the top bar and ends above a notice.
fn scroller(key: &'static str, s: &AppState) -> El {
    col()
        .key(key)
        .w_full()
        .h_full()
        .scroll(ScrollSpec::default())
        .px(PAD)
        .pt(BAR_HEIGHT + 14.0)
        .pb(if s.notice.is_some() { 72.0 } else { 16.0 })
        .gap(12.0)
}

fn mark(k: &Kit) -> El {
    let (top, bottom) = theme::flame(k);
    el().size(26.0, 26.0).radius(8.0).center().gradient(top, bottom).child(icon(&theme::FLAME, 17.0).color(ink()))
}

/// Shows a page. Opening Download looks at the clipboard, to offer a model link found there.
fn open_page(s: &mut AppState, page: Page, tx: &mut Tx) {
    s.show_page(page);
    if page == Page::Download {
        tx.focus_when_shown("link", false);
        tx.read_clipboard(|s: &mut AppState, content, _| s.clipboard_read(content.text()));
    }
}

fn top_bar(s: &AppState, k: &Kit) -> El {
    let selected = match s.page {
        Page::Models => 0,
        Page::Download => 1,
    };
    let pages = SegmentedControl::new(&["Models", "Download"], Some(selected))
        .key("pages")
        .label("Page")
        .icon(0, &icons::CUBE)
        .icon(1, &icons::DOWNLOAD)
        .segment_key(0, "page:models")
        .segment_key(1, "page:download")
        .width(Some(230.0))
        .on_pick(|s: &mut AppState, i, tx| open_page(s, if i == 0 { Page::Models } else { Page::Download }, tx))
        .build(k);
    let engine = s.engine.clone().unwrap_or_else(|| "no engine yet".into());
    let side = || row().grow(1.0).min_w(0.0).items_center();
    glass(row(), k)
        .key("top")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(BAR_HEIGHT)
        .px(PAD)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted)
        .child(side().gap(10.0).child(mark(k)).child(text("ember").font(theme::BRAND).color(k.c.text_base)))
        .child(pages)
        .child(side().justify_end().child(chip_with(&icons::SERVER, engine, k).key("engine").help("Engine in use")))
}

fn notice_line(notice: &str, k: &Kit) -> El {
    let close = IconButton::new(&icons::CLOSE)
        .variant(IconButtonVariant::Ghost)
        .label("Dismiss")
        .on_press(AppState::dismiss_notice)
        .build(k)
        .key("notice:dismiss");
    let line = glass(row(), k)
        .key("notice")
        .transition(Transition::opacity())
        .max_w(620.0)
        .pl(14.0)
        .pr(8.0)
        .py(8.0)
        .gap(10.0)
        .items_center()
        .radius(12.0)
        .border(1.0, k.c.border_base)
        .shadow(8.0, 24.0, theme::shade(k))
        .child(icon(&icons::INFO, 16.0).color(theme::accent(k)))
        .child(text(notice).font(k.ty.text_small).color(k.c.text_base).wrap().shrink())
        .child(close);
    row().key("notice-area").pin(Some(PAD), None, Some(PAD), Some(12.0)).justify_center().child(line)
}

/// Covers the window while a model file is held over it.
fn drop_overlay(k: &Kit) -> El {
    let accent = theme::accent(k);
    el().key("drop-overlay")
        .transition(Transition::opacity())
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .inert()
        .padding(12.0)
        .fill(k.c.page.alpha(0.88))
        .child(
            col()
                .w_full()
                .h_full()
                .center()
                .gap(10.0)
                .radius(16.0)
                .fill(accent.alpha(0.08))
                .border(2.0, accent)
                .border_dash(8.0, 6.0)
                .child(icon(&icons::ARROW_DOWN_TO_LINE, 32.0).color(accent))
                .child(text("Drop to add the model").font(theme::TITLE).color(k.c.text_base)),
        )
}
