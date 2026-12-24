//! The Download page: a paste box, a model's versions with how each is expected to fit the card, and
//! links to Hugging Face's listings.

use super::group::{group, quiet, setting, setting_with, size};
use super::scroller;
use crate::gui::state::{AppState, Listing, Offer, gb};
use crate::hf::{Fit, Version};
use rune::{Color, El, Tx, col, el, icon, row, text};
use rune_kit::{Badge, Button, ButtonVariant, Callout, ControlSize, Field, Kit, RadioItem, Spinner, Switch, TextInput};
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
    let mut groups = vec![paste_box(s, k)];
    match &s.listing {
        Listing::Empty => groups.push(browse(k)),
        Listing::Loading { repo, .. } => {
            groups.push(
                row().px(16.0).gap(10.0).center_y().child(Spinner::new().color(k.c.icon_muted).build(k)).child(
                    text(format!("Reading the versions of {repo}…")).font(k.ty.ui).color(k.c.text_muted).truncate(),
                ),
            );
        }
        Listing::Failed(why) => {
            groups.push(
                Callout::warning()
                    .title("No versions to show")
                    .description(why.as_str())
                    .build(k)
                    .key("listing:failed"),
            );
            groups.push(browse(k));
        }
        Listing::Ready(offer) => {
            groups.push(versions(s, offer, k));
            groups.extend(companions(s, k));
        }
    }
    col().w_full().child(scroller("download", groups)).children(footer(s, k))
}

fn paste_box(s: &AppState, k: &Kit) -> El {
    let input = TextInput::new(&s.link)
        .placeholder("https://huggingface.co/owner/name")
        .label("Hugging Face link or owner/name")
        .large()
        .width(None)
        .on_edit(|s: &mut AppState| &mut s.link)
        .on_submit(|s: &mut AppState, _: &mut Tx| s.look_up())
        .build(k)
        .key("link");
    // one primary button at a time: with versions listed it is Download
    let listed = matches!(s.listing, Listing::Ready(_));
    let variant = if listed { ButtonVariant::Neutral } else { ButtonVariant::Submit };
    let show = Button::new("Show versions")
        .variant(variant)
        .control_size(ControlSize::Large)
        .disabled(s.link.text.trim().is_empty())
        .on_press(AppState::look_up)
        .build(k)
        .key("look-up");
    let line = row().w_full().gap(8.0).center_y().child(el().grow(1.0).min_w(0.0).child(input)).child(show);
    let field = Field::new().label("Hugging Face link or owner/name").control(line).build(k);
    col().w_full().gap(8.0).child(field).children(s.clipboard.as_ref().map(|link| clipboard_offer(link, k)))
}

fn clipboard_offer(link: &str, k: &Kit) -> El {
    let short = link.split_once("://").map_or(link, |(_, rest)| rest);
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            Button::new("Use the copied link")
                .variant(ButtonVariant::Outline)
                .on_press(AppState::use_clipboard)
                .build(k)
                .key("clipboard"),
        )
        .child(quiet(short, k).truncate().shrink())
}

fn browse(k: &Kit) -> El {
    let rows = LISTINGS.map(|(key, label, url)| {
        setting(label, icon(&icons::ARROW_UP_RIGHT, 16.0).color(k.c.icon_muted), k)
            .key(format!("browse:{key}"))
            .role("link")
            .label(label)
            .focusable(true)
            .radius(k.radius.lg)
            .hover(k.c.hover)
            .press(k.c.pressed)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                if let Err(why) = tx.open_url(url) {
                    s.say(format!("The browser could not be opened: {why}"));
                }
            })
    });
    group("Browse on Hugging Face", rows, k)
}

fn versions(s: &AppState, offer: &Offer, k: &Kit) -> El {
    let best = s.best_of(&offer.versions);
    // the best fit first, then the others from large to small
    let others = (0..offer.versions.len()).filter(|i| best != Some(*i));
    let rows = best
        .into_iter()
        .chain(others)
        .map(|i| version_row(s, &offer.versions[i], i, i == offer.chosen, best == Some(i), k));
    let list = group(&offer.repo, rows, k).key("versions").role("radiogroup").label("Versions");
    let room = s.card_free_mib().map_or_else(
        || "The card's memory cannot be read, so nothing is said about what fits.".to_string(),
        |free| format!("Estimates, for the {} GB your card has beside other programs.", gb(free)),
    );
    list.child(quiet(room, k).wrap().mx(16.0))
}

fn fit_words(fit: Fit, k: &Kit) -> (&'static str, Color) {
    match fit {
        Fit::WithDrafter => ("fits with drafter", k.c.text_base),
        Fit::Fits => ("fits", k.c.text_base),
        Fit::Tight => ("tight", k.c.warning.fg),
        Fit::TooBig => ("too big", k.c.text_faint),
    }
}

fn version_row(s: &AppState, version: &Version, index: usize, chosen: bool, best: bool, k: &Kit) -> El {
    let radio = RadioItem::new(version.label.as_str(), chosen)
        .key(format!("version:{}", version.label))
        .on_select(move |s: &mut AppState| s.choose_version(index))
        .build(k);
    let mut line = row()
        .w_full()
        .h(44.0)
        .px(16.0)
        .gap(10.0)
        .center_y()
        // the whole line answers to a click, not only the control
        .on_press(move |s: &mut AppState| s.choose_version(index))
        .role("group")
        .child(radio);
    if best {
        line = line.child(Badge::new("Best fit").build(k));
    }
    let figure = |words: String, ink: Color, width: f32| {
        row().w(width).justify_end().child(quiet(words, k).font(k.ty.ui.features("'tnum' 1")).color(ink).nowrap())
    };
    line = line.child(el().grow(1.0)).child(figure(size(version.size()), k.c.text_muted, 64.0));
    if let Some(fit) = s.fit_of(version) {
        let (words, ink) = fit_words(fit, k);
        line = line.child(figure(words.into(), ink, 108.0));
    }
    line
}

/// What can come along with the chosen version.
fn companions(s: &AppState, k: &Kit) -> Option<El> {
    let offer = s.downloadable()?;
    let version = offer.version()?;
    let mut rows = Vec::new();
    if let Some(file) = &version.images {
        let switch = Switch::new(offer.images)
            .key("with:images")
            .label("Image projector")
            .hide_label()
            .on_toggle(AppState::toggle_images)
            .build(k);
        rows.push(setting_with(
            "Image projector",
            &format!("{}, lets the model read images", size(file.size)),
            switch,
            k,
        ));
    }
    if let Some(file) = &version.drafter {
        let switch = Switch::new(offer.drafter)
            .key("with:drafter")
            .label("Drafter")
            .hide_label()
            .on_toggle(AppState::toggle_drafter)
            .build(k);
        rows.push(setting_with("Drafter", &format!("{}, makes answers faster", size(file.size)), switch, k));
    }
    (!rows.is_empty()).then(|| group("Download with it", rows, k))
}

/// The Download button, always in reach under the list.
fn footer(s: &AppState, k: &Kit) -> Option<El> {
    let offer = s.downloadable()?;
    let version = offer.version()?;
    let images = version.images.as_ref().filter(|_| offer.images).map_or(0, |f| f.size);
    let drafter = version.drafter.as_ref().filter(|_| offer.drafter).map_or(0, |f| f.size);
    let total = version.size() + images + drafter;
    let download = Button::new(format!("Download {}, {}", version.label, size(total)))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Large)
        .on_press(AppState::press_download)
        .build(k)
        .key("download-start");
    let line = row().w_full().max_w(640.0).justify_end().child(download);
    Some(col().key("offer-footer").w_full().px(24.0).py(16.0).items_center().child(line))
}
