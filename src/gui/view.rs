//! What the window draws: one model at a time with its Start button, the card's memory at the
//! bottom, a second page to add a model and a third for the settings. The approved design is
//! `docs/design/ember-window-design.html`, layout 2. Every function here is a pure function of
//! `AppState`: handlers call the state's action functions and nothing else.

mod add;
mod dialogs;
mod group;
mod home;
pub mod look;
mod makers;
mod memory;
mod picker;
mod settings;
pub mod setup;
mod transfer;

use super::state::{AppState, Listing, Over, Page, Phase, Transfer, Update, engine_words};
use crate::hf;
use crate::paths::Kind;
use crate::update::Release;
use group::{button, dot};
use rune::{ChromeInsets, Cx, El, FileDialogOptions, Icon, TextStyle, Transition, Tx, col, el, icon, row, text};
use rune_kit::{
    Badge, BadgeMetrics, Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Toast, ToastRegion,
    glyphs,
};
use rune_theme_opencode::icons;

pub fn root(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let k = &look::kit(cx.system_dark());
    let mut layer = Vec::new();
    let mut page = col()
        .key("page")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .accepts_extensions(&["gguf"])
        .on_drop_hover_within(|s: &mut AppState, over, _| s.point_at(Over::WindowWithFile, over))
        .on_drop_files(|s: &mut AppState, files, _| s.drop_files(files))
        .child(title_bar(s, cx.chrome_insets(), k));
    page = match s.page {
        Page::Home => page.child(home::page(s, k, &mut layer)).child(memory::band(s, k)),
        Page::Add => page.child(add::page(s, k)),
        Page::Settings => page.child(settings::page(s, k)),
    };
    if s.over == Over::WindowWithFile {
        page = page.child(drop_overlay(k));
    }
    layer.extend(toasts(s, cx.window_height(), k));
    dialogs::build(s, k, &mut layer);
    // "copy a model's link and come back": the clipboard is looked at again while a link is wanted
    rune_kit::root(page, layer).on_window_focus(|s: &mut AppState, focused, tx| {
        if focused && s.page == Page::Add && !matches!(s.listing, Listing::Ready(_)) {
            tx.read_clipboard(|s: &mut AppState, content, _| {
                s.clipboard_read(content.text());
            });
        }
    })
}

/// The window's own title bar: the engine on the left, the name in the middle, the way to the other
/// page, and room for the buttons Windows puts over it. Dragging it moves the window.
fn title_bar(s: &AppState, window: ChromeInsets, k: &Kit) -> El {
    let (left, right) = match s.page {
        Page::Home => {
            let engine = s.shown_engine().map_or_else(|| "Engine not fetched yet".into(), engine_words);
            let words = if s.has_update() { "Settings: an update is ready" } else { "Settings" };
            let gear = IconButton::new(&GEAR)
                .label(words)
                .help(words)
                .variant(IconButtonVariant::Neutral)
                .control_size(ControlSize::Large)
                .side(28.0)
                .on_press(|s: &mut AppState| s.show_page(Page::Settings))
                .build(k)
                // as the button beside it
                .radius(8.0)
                .key("page:settings");
            // for every newer version, also those the title bar does not offer yet
            let mark = || dot(k.c.bg_accent).key("update-dot").pin(None, Some(-2.0), Some(-2.0), None).inert();
            let gear = el().child(gear).children(s.has_update().then(mark));
            let add = button("Add a model", ButtonVariant::Neutral).on_press(open_add).build(k).key("page:add");
            let left = row().gap(8.0).center_y().child(pill(engine, k).key("engine")).children(update(s, k));
            (left, Some(row().gap(8.0).center_y().child(gear).child(add)))
        }
        Page::Add | Page::Settings => {
            let back = button("Back", ButtonVariant::Neutral)
                .icon(&glyphs::CHEVRON_LEFT)
                .on_press(back)
                .build(k)
                .key("page:back");
            (back, None)
        }
    };
    // both sides are as wide as each other, so the name is in the middle
    let half = || row().flex_basis(0.0).grow(1.0);
    let name = if s.page == Page::Settings { "Settings" } else { "ember" };
    let name = text(name).font(TextStyle::new(13.0, 600.0).lh(18.0)).color(k.c.text_base);
    row()
        .w_full()
        .h(look::TITLE_BAR)
        .px(16.0)
        .center_y()
        .window_drag()
        .child(half().child(el().w(window.leading)).child(left))
        .child(name.key("name"))
        .child(half().justify_end().children(right).child(el().w(window.trailing)))
}

/// A gear with teeth, in the line of Rune's own icons: Rune has only a hexagon for settings.
static GEAR: Icon = Icon {
    name: "gear",
    view: 16.0,
    body: r#"<path d="M6.89 3.02L7.19 1.15L8.81 1.15L9.11 3.02L10.73 3.69L12.27 2.58L13.42 3.73L12.31 5.27L12.98 6.89L14.85 7.19L14.85 8.81L12.98 9.11L12.31 10.73L13.42 12.27L12.27 13.42L10.73 12.31L9.11 12.98L8.81 14.85L7.19 14.85L6.89 12.98L5.27 12.31L3.73 13.42L2.58 12.27L3.69 10.73L3.02 9.11L1.15 8.81L1.15 7.19L3.02 6.89L3.69 5.27L2.58 3.73L3.73 2.58L5.27 3.69Z" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor"/><circle cx="8" cy="8" r="2.1" stroke="currentColor"/>"#,
};

/// A newer ember, or else a newer engine: a button, then how far its download is.
fn update(s: &AppState, k: &Kit) -> Option<El> {
    match &s.update {
        Update::Ready(newer) => return Some(update_button(s, newer).build(k).key("update")),
        Update::Fetching { percent, .. } => return Some(pill(format!("Updating, {percent}%"), k).key("updating")),
        Update::Unknown | Update::Looking | Update::Newest => {}
    }
    [Kind::Llama, Kind::Flyx].into_iter().find_map(|kind| match &s.engine(kind).update {
        Update::Ready(newer) if newer.due => {
            let words = format!("Update {}", kind.name());
            Some(update_engine_button(&words, kind).build(k).key("update-engine"))
        }
        Update::Fetching { percent, .. } => {
            Some(pill(format!("Updating {}, {percent}%", kind.name()), k).key("updating-engine"))
        }
        _ => None,
    })
}

fn update_engine_button(words: &str, kind: Kind) -> Button {
    button(words, ButtonVariant::Submit).on_press(move |s: &mut AppState| s.update_engine(kind))
}

fn update_button(s: &AppState, newer: &Release) -> Button {
    button(&format!("Update to {}", newer.version), ButtonVariant::Submit)
        .disabled(!s.can_update())
        .on_press(AppState::press_update)
}

fn pill(words: String, k: &Kit) -> El {
    let mut k = k.clone();
    k.metrics.badge = Some(BadgeMetrics { height: 22.0, padding_x: 8.0, radius: 6.0, border_width: 0.0 });
    let ink = if k.dark { k.c.text_muted } else { k.c.text_base };
    let font = TextStyle::new(12.0, 500.0).lh(16.0);
    (k.ty.small, k.ty.small_medium) = (font, font);
    (k.c.text_base, k.c.text_muted) = (ink, ink);
    Badge::new(words).build(&k)
}

fn toasts(s: &AppState, height: f32, k: &Kit) -> Option<El> {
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
    // above the memory band, unless the window is so low that it would cover a button there
    let bottom = match s.page {
        Page::Home if height >= 600.0 => look::ABOVE_MEMORY,
        Page::Home | Page::Add | Page::Settings => look::NOTICE_MARGIN,
    };
    let region = ToastRegion::new().pin(None, None, Some(look::NOTICE_MARGIN), Some(bottom));
    (!toasts.is_empty()).then(|| toasts.into_iter().fold(region, ToastRegion::toast).build(k))
}

/// One step back: from a model's versions to the paste box, from there to the first page.
fn back(s: &mut AppState, tx: &mut Tx) {
    if matches!(s.listing, Listing::Ready(_)) {
        change_model(s, tx);
    } else {
        s.show_page(Page::Home);
    }
}

fn change_model(s: &mut AppState, tx: &mut Tx) {
    s.change_model();
    tx.focus_when_shown("link", false);
}

/// Opens the Add page. A model link on the clipboard is looked up at once; without one the page
/// asks which model.
fn open_add(s: &mut AppState, tx: &mut Tx) {
    s.open_add();
    tx.focus_when_shown("link", false);
    tx.read_clipboard(|s: &mut AppState, content, _| {
        if !s.clipboard_read(content.text()) {
            s.change_model();
        }
    });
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
                .radius(12.0)
                .border(1.0, k.c.border_strong)
                .border_dash(6.0, 5.0)
                .child(icon(&icons::DOWNLOAD, 24.0).color(k.c.icon_muted))
                .child(text("Drop to add the model").font(k.ty.body_medium).color(k.c.text_base)),
        )
}
