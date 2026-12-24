//! The Download page: a paste box, a model's versions with how each is expected to fit the card, and
//! links to Hugging Face's listings.

use super::group::{group, quiet, size};
use super::{scroller, transfer};
use crate::gui::state::{AppState, Listing, Offer, gb};
use crate::hf::{Fit, Version};
use rune::{Color, El, Tx, col, el, row, text};
use rune_kit::{Badge, Button, ButtonVariant, Callout, ControlSize, Field, Kit, RadioItem, Spinner, Switch, TextInput};
use std::fmt::Write;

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
    let mut groups: Vec<El> = s.transfer.as_ref().and_then(|t| transfer::group_of(t, k)).into_iter().collect();
    groups.push(paste_box(s, k));
    match &s.listing {
        Listing::Empty => {}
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
        }
        Listing::Ready(offer) => groups.push(versions(s, offer, k)),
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
        .on_input_paste(|s: &mut AppState, pasted, _| s.paste_link(pasted.text()))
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
    let offer = s.clipboard.as_ref().map(|link| clipboard_offer(link, k));
    col().w_full().gap(8.0).child(field).children(offer).child(browse(k))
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

/// Hugging Face's listings, as small links that stay under the box.
fn browse(k: &Kit) -> El {
    let links = LISTINGS.map(|(key, label, url)| {
        Button::new(label)
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                if let Err(why) = tx.open_url(url) {
                    s.say(format!("The browser could not be opened: {why}"));
                }
            })
            .build(k)
            .key(format!("browse:{key}"))
            .role("link")
    });
    // the words of the first link stand under the label, its own padding outside
    let links = row().flex_wrap().ml(-10.0).children(links);
    col().w_full().pt(4.0).gap(2.0).child(quiet("Browse on Hugging Face", k)).child(links)
}

fn versions(s: &AppState, offer: &Offer, k: &Kit) -> El {
    let best = s.best_of(&offer.versions);
    let rows = s
        .version_order(&offer.versions)
        .into_iter()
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
        Fit::TooBig => ("too big", k.c.text_muted),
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
    let Some(fit) = s.fit_of(version) else { return line };
    let (words, ink) = fit_words(fit, k);
    line = line.child(figure(words.into(), ink, 108.0));
    if fit == Fit::TooBig { line.opacity(0.55) } else { line }
}

/// Always in reach under the list: what comes along, what the total holds, and Download.
fn footer(s: &AppState, k: &Kit) -> Option<El> {
    let offer = s.downloadable()?;
    let version = offer.version()?;
    let mut holds = format!("{} {}", version.label, size(version.size()));
    let mut total = version.size();
    let mut switches = row().w_full().gap(24.0).center_y();
    let companions = [
        (&version.images, offer.images, "with:images", "Image projector", AppState::toggle_images as fn(&mut AppState)),
        (&version.drafter, offer.drafter, "with:drafter", "Drafter", AppState::toggle_drafter),
    ];
    for (file, on, key, label, toggle) in companions {
        let Some(file) = file else { continue };
        switches = switches.child(Switch::new(on).key(key).label(label).on_toggle(toggle).build(k));
        if on {
            let _ = write!(holds, " + {} {}", label.to_lowercase(), size(file.size));
            total += file.size;
        }
    }
    let download = Button::new(format!("Download {}", size(total)))
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Large)
        .on_press(AppState::press_download)
        .build(k)
        .key("download-start");
    let holds = quiet(holds, k).key("download-holds").wrap().grow(1.0).shrink();
    let line = row().w_full().gap(16.0).center_y().child(holds).child(download);
    let any = version.images.is_some() || version.drafter.is_some();
    let area = col().w_full().max_w(640.0).gap(12.0).children(any.then_some(switches)).child(line);
    Some(col().key("offer-footer").w_full().px(24.0).py(16.0).items_center().child(area))
}
