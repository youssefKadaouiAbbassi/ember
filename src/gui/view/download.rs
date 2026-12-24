//! The Download page: links to Hugging Face's listings, a paste box, and a model's versions with
//! how each is expected to fit the card.

use super::theme::{NUMBER, TITLE, accent, accent_text, action, card, quiet, size};
use super::{PAD, scroller};
use crate::gui::state::{AppState, Listing, Offer, gb};
use crate::hf::{self, Fit, Version};
use rune::{Align, Color, El, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Kit, Spinner, TextInput};
use rune_theme_opencode::icons;

/// Hugging Face's own listings, filtered to GGUF files.
pub const LISTINGS: [(&str, &str, &str); 5] = [
    ("trending", "Trending", "https://huggingface.co/models?library=gguf&sort=trending"),
    (
        "trending-uncensored",
        "Trending uncensored",
        "https://huggingface.co/models?library=gguf&sort=trending&search=uncensored",
    ),
    (
        "trending-abliterated",
        "Trending abliterated",
        "https://huggingface.co/models?library=gguf&sort=trending&search=abliterated",
    ),
    (
        "downloads-uncensored",
        "Most downloaded uncensored",
        "https://huggingface.co/models?library=gguf&sort=downloads&search=uncensored",
    ),
    ("newest", "Newest", "https://huggingface.co/models?library=gguf&sort=created"),
];

pub fn page(s: &AppState, k: &Kit) -> El {
    let below = match &s.listing {
        Listing::Empty => hint(
            icon(&icons::DOWNLOAD, 28.0).color(k.c.icon_muted),
            "Paste a model to see its versions",
            "ember marks the one that fits your card best.",
            k,
        ),
        Listing::Loading { repo, .. } => {
            hint(Spinner::new().size(24.0).color(accent(k)).build(k), "Reading the versions…", repo, k)
        }
        Listing::Failed(why) => {
            hint(icon(&icons::OUTLINE_HEXAGONAL_WARNING, 28.0).color(k.c.danger.icon), "No versions to show", why, k)
                .key("listing:failed")
        }
        Listing::Ready(offer) => versions(s, offer, k),
    };
    scroller("download", s).child(paste_card(s, k)).child(below)
}

fn hint(glyph: El, title: &str, line: &str, k: &Kit) -> El {
    col()
        .key("listing:hint")
        .w_full()
        .py(34.0)
        .gap(8.0)
        .items_center()
        .child(glyph)
        .child(text(title).font(TITLE).color(k.c.text_base))
        .child(text(line).font(k.ty.text_small).color(k.c.text_muted).align(Align::Center).wrap().max_w(520.0))
}

fn paste_card(s: &AppState, k: &Kit) -> El {
    let input = TextInput::new(&s.link)
        .placeholder("Hugging Face link, or owner/model")
        .label("Model link or name")
        .large()
        .height(30.0)
        .width(None)
        .leading_icon(&icons::LINK)
        .on_edit(|s: &mut AppState| &mut s.link)
        .on_submit(|s: &mut AppState, _: &mut Tx| s.look_up())
        .build(k)
        .key("link");
    let show = action("Show versions", &icons::MAGNIFYING_GLASS, ButtonVariant::Submit)
        .disabled(s.link.text.trim().is_empty())
        .on_press(AppState::look_up)
        .build(k)
        .key("look-up");
    let mut body = card(col(), k)
        .padding(16.0)
        .gap(12.0)
        .child(text("Add a model from Hugging Face").font(TITLE).color(k.c.text_base))
        .child(row().w_full().gap(10.0).items_center().child(el().grow(1.0).min_w(0.0).child(input)).child(show));
    if let Some(link) = &s.clipboard {
        body = body.child(clipboard_offer(link, k));
    }
    let mut listings = row().w_full().flex_wrap().gaps(6.0, 6.0).items_center().child(quiet("Browse:", k));
    for (key, label, url) in LISTINGS {
        listings = listings.child(
            Button::new(label)
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .trailing_with(|ink| icon(&icons::ARROW_UP_RIGHT, 14.0).color(ink))
                .help("Opens in your browser")
                .on_press(move |s: &mut AppState, tx: &mut Tx| {
                    if let Err(why) = tx.open_url(url) {
                        s.say(format!("The browser could not be opened: {why}"));
                    }
                })
                .build(k)
                .key(format!("browse:{key}")),
        );
    }
    body.child(listings)
}

fn clipboard_offer(link: &str, k: &Kit) -> El {
    let short = link.split_once("://").map_or(link, |(_, rest)| rest);
    row()
        .key("clipboard")
        .role("button")
        .label(format!("Use the copied link {short}"))
        .w_full()
        .h(34.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(accent(k).alpha(0.10))
        .hover(k.c.hover)
        .press(k.c.pressed)
        .on_press(AppState::use_clipboard)
        .child(icon(&icons::COPY, 16.0).color(accent_text(k)))
        .child(text("Use the copied link").font(k.ty.text_small_medium).color(accent_text(k)).nowrap())
        .child(text(short).font(k.ty.text_xsmall).color(k.c.text_muted).truncate().shrink())
}

fn versions(s: &AppState, offer: &Offer, k: &Kit) -> El {
    let best = s.best_of(&offer.versions);
    let room = s.card_free_mib().map_or_else(
        || "The card's memory cannot be read, so nothing is said about what fits.".to_string(),
        |free| format!("Estimates, for the {} GB your card has beside other programs.", gb(free)),
    );
    let head = col()
        .w_full()
        .px(16.0)
        .pt(14.0)
        .pb(10.0)
        .gap(4.0)
        .child(text(offer.repo.as_str()).font(TITLE).color(k.c.text_base).truncate())
        .child(quiet(room, k));
    let mut list = col().key("versions").role("radiogroup").label("Versions").w_full().px(8.0).pb(8.0).gap(2.0);
    // the best fit first, then the others from large to small
    let others = (0..offer.versions.len()).filter(|i| best != Some(*i));
    for i in best.into_iter().chain(others) {
        list = list.child(version_row(s, &offer.versions[i], i, i == offer.chosen, best == Some(i), k));
    }
    card(col(), k).key("offer").child(head).child(list)
}

fn fit_words(fit: Fit, k: &Kit) -> (&'static str, Color) {
    match fit {
        Fit::WithDrafter => ("fits with drafter", k.c.success.icon),
        Fit::Fits => ("fits", k.c.success.icon),
        Fit::Tight => ("tight", k.c.warning.icon),
        Fit::TooBig => ("too big", k.c.danger.icon),
    }
}

fn radio(chosen: bool, k: &Kit) -> El {
    let ring = el().size(16.0, 16.0).radius(8.0).center();
    if chosen {
        ring.fill(accent(k)).child(el().size(6.0, 6.0).radius(3.0).fill(super::ink()))
    } else {
        ring.border(1.5, k.c.border_strong)
    }
}

/// How much of the room the version needs, in the colour of its verdict.
fn fit_bar(need: u64, free: u64, ink: Color, k: &Kit) -> El {
    let share = if free == 0 { 1.0 } else { (need as f32 / free as f32).min(1.0) };
    el().grow(1.0)
        .min_w(60.0)
        .h(6.0)
        .radius(3.0)
        .fill(k.c.layer_02)
        .child(el().w_frac(share).h_full().radius(3.0).fill(ink))
}

fn version_row(s: &AppState, version: &Version, index: usize, chosen: bool, best: bool, k: &Kit) -> El {
    let accent = accent(k);
    let mut name = row()
        .w(230.0)
        .gap(8.0)
        .items_center()
        .child(text(version.label.as_str()).font(k.ty.text_small_medium).color(k.c.text_base).truncate().shrink());
    if best {
        name = name.child(
            row()
                .h(18.0)
                .px(7.0)
                .items_center()
                .radius(9.0)
                .fill(accent)
                .child(text("Best fit").font(super::theme::EYEBROW).color(super::ink()).nowrap()),
        );
    }
    let mut line = row()
        .key(format!("version:{}", version.label))
        .role("radio")
        .checked(chosen)
        .label(version.label.clone())
        .w_full()
        .h(38.0)
        .px(10.0)
        .gap(12.0)
        .items_center()
        .radius(9.0)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .on_press(move |s: &mut AppState| s.choose_version(index))
        .child(radio(chosen, k))
        .child(name)
        .child(
            row().w(58.0).justify_end().child(text(size(version.size())).font(NUMBER).color(k.c.text_muted).nowrap()),
        );
    if chosen {
        line = line.fill(accent.alpha(if k.dark { 0.12 } else { 0.08 })).border(1.0, accent.alpha(0.45));
    }
    if let (Some(fit), Some(free)) = (s.fit_of(version), s.card_free_mib()) {
        let (words, ink) = fit_words(fit, k);
        line = line
            .child(fit_bar(hf::needs_mib(version), free, if fit == Fit::TooBig { ink.alpha(0.45) } else { ink }, k))
            .child(
                row()
                    .w(118.0)
                    .gap(7.0)
                    .items_center()
                    .child(el().size(7.0, 7.0).radius(3.5).fill(ink))
                    .child(text(words).font(k.ty.text_xsmall_medium).color(k.c.text_base).nowrap()),
            );
    }
    line
}

/// What comes along and the Download button, always in reach under the list.
pub fn footer(s: &AppState, k: &Kit) -> Option<El> {
    let offer = s.downloadable()?;
    let version = offer.version()?;
    let mut total = version.size();
    let mut bar = row()
        .key("offer-footer")
        .w_full()
        .px(PAD)
        .py(12.0)
        .gap(20.0)
        .items_center()
        .fill(k.c.bg_base)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted);
    if let Some(file) = &version.images {
        total += if offer.images { file.size } else { 0 };
        bar = bar.child(
            Checkbox::new(offer.images)
                .label(format!("Image projector, {}", size(file.size)))
                .on_toggle(AppState::toggle_images)
                .build(k)
                .key("with:images"),
        );
    }
    if let Some(file) = &version.drafter {
        total += if offer.drafter { file.size } else { 0 };
        bar = bar.child(
            Checkbox::new(offer.drafter)
                .label(format!("Drafter, {}", size(file.size)))
                .on_toggle(AppState::toggle_drafter)
                .build(k)
                .key("with:drafter"),
        );
    }
    let words = format!("Download {}, {}", version.label, size(total));
    let download = action(&words, &icons::DOWNLOAD, ButtonVariant::Submit)
        .on_press(AppState::press_download)
        .build(k)
        .key("download-start");
    Some(bar.child(el().grow(1.0)).child(download))
}
