//! The Add page. First which model: a paste box and links to Hugging Face's listings. Then its
//! versions, with what each is expected to leave free, and the one chosen beside them.

use super::group::{button, figures, heading, muted, panel, quiet, rows, segments, size};
use super::makers::logo;
use super::{change_model, choose_file, memory};
use crate::fit::{self, Fit};
use crate::gpu::Gpu;
use crate::gui::state::{AppState, Listing, Offer, gb};
use crate::hf::{self, Version};
use crate::opencode;
use rune::{Color, El, ScrollSpec, TextStyle, Tx, col, el, row, spacer, text};
use rune_kit::{Badge, Button, ButtonVariant, Callout, ControlSize, Kit, SegmentedControl, Spinner, Switch, TextInput};

/// Hugging Face's own listings of GGUF files: how they are sorted, and the word in a model's name.
const LISTINGS: [(&str, &str, &str, &str); 6] = [
    ("trending", "Trending", "trending", ""),
    ("trending-uncensored", "Trending uncensored", "trending", "uncensored"),
    ("trending-abliterated", "Trending abliterated", "trending", "abliterated"),
    ("trending-heretic", "Trending heretic", "trending", "heretic"),
    ("downloads-uncensored", "Most downloaded uncensored", "downloads", "uncensored"),
    ("newest", "Newest", "created", ""),
];

/// The pages to find a model on, as key, label and address. The addresses name this graphics card, so
/// what they list fits it.
fn listings(gpu: Option<&Gpu>) -> impl Iterator<Item = (&'static str, String, String)> {
    let card = gpu.and_then(Gpu::on_hugging_face).map_or_else(String::new, |card| format!("&hardware={card}"));
    LISTINGS.into_iter().map(move |(key, label, sort, search)| {
        let search = if search.is_empty() { String::new() } else { format!("&search={search}") };
        let url = format!("https://huggingface.co/models?library=gguf&sort={sort}{search}{card}");
        (key, label.to_string(), url)
    })
}

/// Rankings of models by others. Only Moa can be told how much memory there is; the first opens at its
/// chart by GPU memory.
fn rankings(gpu: Option<&Gpu>) -> [(&'static str, String, String); 3] {
    /// The sizes Moa has.
    const SIZES: [u64; 12] = [8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256, 512];
    let moa = "https://localaimoa.com/en/models?cat=text";
    let fits = gpu.and_then(|g| SIZES.into_iter().rfind(|gb| *gb <= g.total_gb()));
    let (label, moa) = match fits {
        Some(gb) => (format!("Best for {gb} GB"), format!("{moa}&fit=1&mem={gb}")),
        None => ("Best for chat".into(), moa.into()),
    };
    let coding = "https://openevals-local-llm-leaderboard.static.hf.space/index.html#frontier-vram";
    [
        ("best-coding", "Best for coding".into(), coding.into()),
        ("best-fitting", label, moa),
        ("best-uncensored", "Best uncensored".into(), "https://dontplantoend-ugi-leaderboard.hf.space/".into()),
    ]
}

/// The versions of a model once they are read, else the question which model.
pub fn page(s: &AppState, k: &Kit) -> El {
    let content = match &s.listing {
        Listing::Ready(offer) => versions(s, offer, k),
        Listing::Empty => find(s, None, k),
        Listing::Loading { repo, engine, .. } => {
            let words = match engine {
                Some(percent) => format!("Fetching the engine first, to see what fits your card: {percent}%"),
                None => format!("Reading the versions of {repo}"),
            };
            let words = muted(words, k).truncate().shrink();
            let line = row().gap(10.0).center_y().child(Spinner::new().color(k.c.icon_muted).build(k)).child(words);
            find(s, Some(line), k)
        }
        Listing::Failed(why) => {
            let callout = Callout::warning().title("No versions to show").description(why.as_str()).build(k);
            find(s, Some(callout.key("listing:failed")), k)
        }
    };
    col()
        .key("add")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .px(24.0)
        .pt(16.0)
        .pb(24.0)
        .items_center()
        .child(content)
}

fn find(s: &AppState, answer: Option<El>, k: &Kit) -> El {
    // the field is a hole in the page, not a card on it
    let mut hole = k.clone();
    hole.c.bg_base = k.c.page;
    let input = TextInput::new(&s.link)
        .placeholder("Paste a Hugging Face link or owner/name")
        .label("Hugging Face link or owner/name")
        .large()
        .width(None)
        .on_edit(|s: &mut AppState| &mut s.link)
        .on_submit(|s: &mut AppState, _: &mut Tx| s.look_up())
        .on_input_paste(|s: &mut AppState, pasted, _| s.paste_link(pasted.text()))
        .build(&hole)
        .key("link");
    let show = button("Show versions", ButtonVariant::Submit)
        .control_size(ControlSize::Large)
        .disabled(s.link.text.trim().is_empty())
        .on_press(AppState::look_up)
        .build(k)
        .key("look-up");
    let title = text("Which model?").font(TextStyle::new(20.0, 600.0).lh(26.0)).color(k.c.text_base).role("heading");
    let line = row().w_full().gap(8.0).center_y().child(el().grow(1.0).min_w(0.0).child(input)).child(show);
    let small = |label: &str| button(label, ButtonVariant::Neutral).control_size(ControlSize::Small);
    let to_page = |(key, label, url): (&str, String, String)| {
        small(&label)
            .on_press(move |s: &mut AppState, tx: &mut Tx| {
                if let Err(why) = tx.open_url(&url) {
                    s.say(format!("The browser could not be opened: {why}"));
                }
            })
            .build(k)
            .key(format!("browse:{key}"))
            .role("link")
    };
    let gpu = s.gpu.as_ref();
    let links = |all: Vec<El>| row().max_w(520.0).flex_wrap().gap(6.0).children(all);
    let ranked = links(rankings(gpu).into_iter().map(to_page).collect());
    let listed = links(listings(gpu).map(to_page).collect());
    let known = gpu.and_then(Gpu::on_hugging_face).is_some();
    let where_from = if known { "Hugging Face, for your graphics card" } else { "Hugging Face" };
    let browse = format!("Or browse {where_from}. Copy a model's link and come back: ember picks it up.");
    let best = "Or see which are best. For coding, look above your GPU memory: the highest dot wins.";
    let file = small("Add a file from disk").on_press(choose_file).build(k).key("add-file");
    col()
        .w_full()
        .max_w(560.0)
        .pt(90.0)
        .gap(16.0)
        .child(col().w_full().gap(14.0).child(title).child(line))
        .children(answer)
        .child(col().w_full().gap(10.0).child(muted(browse, k).wrap()).child(listed))
        .child(col().w_full().gap(10.0).child(muted(best, k).wrap()).child(ranked))
        .child(col().gap(10.0).items_start().child(muted("Or use a .gguf file you already have.", k)).child(file))
}

fn versions(s: &AppState, offer: &Offer, k: &Kit) -> El {
    let model = hf::short_name(&offer.repo);
    let best = s.best_of(&offer.versions);
    let order = s.version_order(&offer.versions);
    let hidden = |i: usize| s.fit_of(&offer.versions[i]).is_some_and(|fit| !fit.runs_well());
    let some_fit = s.card_free_mib().is_some() && !order.iter().all(|&i| hidden(i));
    let shown = some_fit.then(|| which(offer, k));
    let listed: Vec<usize> = order.into_iter().filter(|&i| offer.all || !hidden(i)).collect();
    let filled = listed.iter().position(|&i| i == offer.chosen);
    let lines = listed.into_iter().map(|i| version_row(s, offer, i, best == Some(i), k));
    let family = opencode::family(model, "");
    let head = row()
        .w_full()
        .min_h(28.0)
        .pl(12.0)
        .center_y()
        .child(logo(family.as_deref(), 18.0, k))
        .child(heading(model, k).ml(8.0).mr(12.0).shrink().grow(1.0))
        .children(shown);
    let list = panel(k)
        .w_full()
        .padding(4.0)
        .key("versions")
        .role("radiogroup")
        .label("Versions")
        .child(rows(lines, filled, k));
    let from = if s.copied { format!("{}, the link you copied.", offer.repo) } else { format!("{}.", offer.repo) };
    let change = text("Change").font(TextStyle { weight: 500.0, ..k.ty.small.lh(16.0) }).color(k.c.text_accent);
    let change = row()
        .key("change-model")
        .role("button")
        .label("Change the model")
        .focusable(true)
        .on_press(change_model)
        .child(change);
    let source = row().px(12.0).mt(4.0).gap(4.0).child(quiet(from, k).truncate().shrink()).child(change);
    let choice = offer.version().map(|version| {
        let head = row().min_h(28.0).center_y().child(heading("Your choice", k));
        col().w(300.0).gap(8.0).child(head).child(choice(s, offer, version, k))
    });
    row()
        .w_full()
        .gap(32.0)
        .items_start()
        .child(col().grow(1.0).shrink().min_w(0.0).gap(8.0).child(head).child(list).child(source))
        .children(choice)
}

/// Those that run well here, or all of them.
fn which(offer: &Offer, k: &Kit) -> El {
    let all = format!("All {}", offer.versions.len());
    SegmentedControl::new(&["Runs well", all.as_str()], Some(usize::from(offer.all)))
        .label("Versions shown")
        .segment_key(0, "show:fit")
        .segment_key(1, "show:all")
        .width(Some(184.0))
        .on_pick(|s: &mut AppState, i, _| s.show_all_versions(i == 1))
        .build(&segments(k))
}

/// What this version is like on this PC, in few words: what the card would have left when it fits.
fn leaves(s: &AppState, version: &Version, drafter: bool, k: &Kit) -> Option<(String, Color)> {
    let (fit, free) = (s.fit_of(version)?, s.card_free_mib()?);
    Some(match (fit, free.checked_sub(AppState::version_mib(version, drafter))) {
        (Fit::Shared, _) => ("good, uses RAM".into(), k.c.text_base),
        (Fit::TooBig, _) => ("too big".into(), k.c.text_muted),
        // only the chosen one, with its drafter switched on by hand
        (Fit::WithDrafter | Fit::Fits | Fit::Tight, None) => ("too much".into(), k.c.danger.fg),
        (Fit::WithDrafter | Fit::Fits | Fit::Tight, Some(left)) => {
            let ink = if s.room().is_some_and(|room| left < room.keep) { k.c.warning.fg } else { k.c.text_base };
            (format!("leaves {} GB", gb(left)), ink)
        }
    })
}

/// One version. The chosen one is filled like the pill of a segmented control.
fn version_row(s: &AppState, offer: &Offer, index: usize, best: bool, k: &Kit) -> El {
    let version = &offer.versions[index];
    let chosen = index == offer.chosen;
    let drafter = if chosen { offer.drafter } else { s.takes_drafter(version) };
    let left = leaves(s, version, drafter, k);
    let fit = s.fit_of(version);
    let poor = fit.is_some_and(|fit| !fit.runs_well());
    let alone = version.drafter.is_some() && !drafter && fit.is_none_or(Fit::on_card);
    let ink = |rest: Color| if poor { k.c.text_muted } else { rest };
    let font = figures(k.ty.ui);
    let mut bright = k.clone();
    bright.c.text_muted = k.c.text_base;
    let name = text(version.label.as_str()).font(k.ty.ui).color(ink(k.c.text_base)).nowrap();
    let bytes = text(size(version.size())).font(font);
    let line = row()
        .key(format!("version:{}", version.label))
        .role("radio")
        .label(version.label.as_str())
        .checked(chosen)
        .focusable(true)
        .on_press(move |s: &mut AppState| s.choose_version(index))
        .w_full()
        .h(36.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .child(name)
        .children(best.then(|| Badge::new("Best fit").build(&bright)))
        .children(alone.then(|| quiet("no drafter", k).truncate().shrink()))
        .child(spacer())
        .child(bytes.color(if chosen { k.c.text_base } else { k.c.text_muted }).nowrap())
        .children(
            left.map(|(words, ink)| row().w(104.0).justify_end().child(text(words).font(font).color(ink).nowrap())),
        );
    if chosen {
        // light has no fill between the card and the track that would show
        k.elevate(line.fill(if k.dark { k.c.layer_03 } else { k.c.layer_02 }), &k.elevation.elements)
    } else {
        line.hover(k.c.hover)
    }
}

/// The chosen version: what comes along, what it does to the card, and Download.
fn choice(s: &AppState, offer: &Offer, version: &Version, k: &Kit) -> El {
    let mut total = version.size();
    let mut switches = Vec::new();
    let companions = [
        (&version.images, offer.images, "with:images", "Image projector", AppState::toggle_images as fn(&mut AppState)),
        (&version.drafter, offer.drafter, "with:drafter", "Drafter", AppState::toggle_drafter),
    ];
    for (file, on, key, label, toggle) in companions {
        let Some(file) = file else { continue };
        if on {
            total += file.size;
        }
        let words = text(label).font(k.ty.ui).color(k.c.text_base).grow(1.0);
        let switch = Switch::new(on).key(key).label(label).hide_label().on_toggle(toggle).build(k);
        switches.push(row().w_full().gap(12.0).center_y().child(words).child(switch));
    }
    let title = text(version.label.as_str()).font(TextStyle::new(20.0, 600.0).lh(26.0)).color(k.c.text_base).truncate();
    let bytes = text(format!("{} to download", size(total)))
        .font(figures(TextStyle::new(12.0, 400.0).lh(16.0)))
        .color(k.c.text_muted);
    let needs = AppState::version_mib(version, offer.drafter);
    let alone_fits = version.drafter.is_some() && matches!(s.fit_of(version), Some(Fit::Fits | Fit::Tight));
    let line = |words: String| text(words).font(figures(k.ty.ui.lh(18.0))).color(k.c.text_base).wrap();
    let fit = s.fit_of(version);
    let off_card = fit.is_some_and(|fit| !fit.on_card());
    // a model of experts fills the card and goes on in normal RAM; the image projector is always there
    let shared = s.room().filter(|_| off_card && version.experts);
    let (on_card, beside) = shared.map_or((needs, 0), |room| (room.avail(), room.ram_for(version.in_memory())));
    let in_ram = beside + version.images.as_ref().filter(|_| offer.images).map_or(0, |file| file.size >> 20);
    let said = match (fit, s.room()) {
        (Some(Fit::Shared), _) => vec![
            line("Bigger than your GPU, but made for this: it should still be fast.".into()),
            line(format!("Uses your GPU and about {} GB of normal RAM.", gb(in_ram))).color(k.c.text_muted),
        ],
        (Some(Fit::TooBig), Some(room)) => vec![
            line("Too big for the memory that is free right now.".into()).color(k.c.danger.fg),
            line(fit::too_big(version.in_memory(), version.experts, &room)).color(k.c.text_muted),
        ],
        (Some(_), _) if s.card_free_mib().is_some_and(|free| needs <= free) => {
            vec![line("Runs fully on your GPU, at full speed.".into())]
        }
        _ => vec![line(format!("Uses about {} GB of GPU memory.", gb(needs)))],
    };
    let table = (version.table > 0).then(|| {
        line(format!("{} of it stays on your disk and takes no memory.", size(version.table))).color(k.c.text_muted)
    });
    let mut card = panel(k)
        .w_full()
        .px(16.0)
        .py(15.0)
        .gap(12.0)
        .child(col().child(title).child(bytes.key("download-holds")))
        .children(switches)
        .children(said)
        .children(table);
    let on_gpu = s.gpu.as_ref().zip(s.card_free_mib());
    if on_gpu.is_some() {
        card = card.child(memory::preview(s, on_card, in_ram, k));
    }
    if let Some((gpu, free)) = on_gpu.filter(|_| !off_card) {
        // `free` is what the limit leaves of the card, when there is one
        let (whole, than) = if s.room().is_some_and(|room| room.beyond > 0) {
            (format!("your limit of {} GB", gb(free)), "your GPU memory limit")
        } else {
            (format!("{} GB", gb(gpu.total_mib)), "your card has free")
        };
        let after = if let Some(left) = free.checked_sub(needs) {
            line(format!("Leaves {} GB free of {whole}.", gb(left))).color(k.c.text_muted)
        } else {
            let way_out = if offer.drafter && alone_fits { " It fits without the drafter." } else { "" };
            let over = gb(needs - free);
            line(format!("That is {over} GB more than {than}.{way_out}")).color(k.c.danger.fg)
        };
        card = card.child(after.key("leaves"));
        if alone_fits && !offer.drafter {
            card =
                card.child(line("Without the drafter: there is no safe room for both.".into()).color(k.c.text_muted));
        }
    }
    let busy = s.is_downloading();
    let label = if busy { "Another download is running" } else { "Download" };
    let download = Button::new(label)
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::ExtraLarge)
        .disabled(busy)
        .on_press(AppState::press_download)
        .build(k)
        .w_full()
        .key("download-start");
    card.child(download)
}
