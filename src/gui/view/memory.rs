//! Where the card's memory goes: the band at the bottom of the window, and the small bar beside a
//! version that is about to be downloaded. What a model will take before it runs is striped.

use super::group::{dot, figures, muted, quiet};
use super::look;
use crate::fit::Fit;
use crate::gui::state::{AppState, Forecast, RamStrip, Run, gb};
use crate::hf;
use crate::memory::Part;
use rune::{Color, El, Shape, TextStyle, canvas_with, col, el, row, spacer, text};
use rune_kit::Kit;

/// How a block of the bar is filled.
#[derive(Clone, Copy)]
enum Ink {
    Solid(Color),
    Striped(Color),
}

struct Block {
    key: &'static str,
    label: String,
    mib: u64,
    ink: Ink,
}

fn key(part: Part) -> &'static str {
    match part {
        Part::Other => "seg:other",
        Part::Model => "seg:model",
        Part::Context => "seg:context",
        Part::Drafter => "seg:drafter",
        Part::Working => "seg:working",
        Part::Free => "seg:free",
    }
}

fn name(part: Part) -> &'static str {
    match part {
        Part::Other => "Other programs",
        Part::Model => "Model",
        Part::Context => "Context",
        Part::Drafter => "Drafter",
        Part::Working => "Working memory",
        Part::Free => "Free",
    }
}

/// Diagonal stripes of 3 points with 3 points between them.
fn stripes(ink: Color) -> El {
    let period = 6.0 * std::f32::consts::SQRT_2;
    canvas_with(move |[w, h], _| {
        let starts = std::iter::successors(Some(0.0_f32), |x| Some(x + period)).take_while(|x| *x < w + h);
        starts.fold(Shape::new(), |shape, from| {
            let to = from + period / 2.0;
            shape.fill(vec![[from, 0.0], [to, 0.0], [to - h, h], [from - h, h]], ink)
        })
    })
}

fn paint(ink: Ink) -> El {
    match ink {
        Ink::Solid(ink) => el().w_full().h_full().fill(ink),
        // the stripes start and end outside their block
        Ink::Striped(ink) => row().w_full().h_full().clip_rounded(0.0).child(stripes(ink).w_full().h_full()),
    }
}

/// Each block is exactly its share of the bar wide, a gap of 1 point to the next included.
fn bar(blocks: &[Block], total_mib: u64, k: &Kit) -> El {
    let mut bar = row().w_full().h(20.0).clip_rounded(6.0).fill(k.c.surface_weak);
    for block in blocks {
        let share = block.mib as f32 / total_mib as f32;
        bar = bar.child(el().key(block.key).w_frac(share).h_full().pr(1.0).child(paint(block.ink)));
    }
    bar
}

fn striped(label: String, mib: u64, k: &Kit) -> Block {
    Block { key: "seg:forecast", label, mib, ink: Ink::Striped(k.c.bg_accent) }
}

fn legend(block: &Block, k: &Kit) -> El {
    let swatch = match block.ink {
        Ink::Solid(ink) => dot(ink),
        Ink::Striped(ink) => row().size(8.0, 8.0).clip_rounded(4.0).child(stripes(ink).w_full().h_full()),
    };
    let figure = text(format!("{} GB", gb(block.mib)));
    // the space to the next one, kept out of the gap between two lines
    row()
        .pr(12.0)
        .gap(6.0)
        .center_y()
        .child(swatch)
        .child(quiet(block.label.as_str(), k).nowrap())
        .child(figure.font(figures(k.ty.small_medium.lh(16.0))).color(k.c.text_base).nowrap().ml(-3.0))
}

/// What the version about to be downloaded would take of one memory: its name, the figure, and the bar.
fn gauge(name: &str, key: &'static str, (others, needs, total): (u64, u64, u64), k: &Kit) -> El {
    let taken =
        Block { key: "seg:others", label: String::new(), mib: others, ink: Ink::Solid(look::memory(Part::Other, k)) };
    let wanted = striped(String::new(), needs.min(total.saturating_sub(others)), k);
    let words = if needs == 0 { "not used".into() } else { format!("{} of {} GB", gb(needs), gb(total)) };
    let line = row().w_full().child(quiet(name, k)).child(spacer()).child(quiet(words, k).nowrap());
    let bar = bar(&[taken, wanted], total, k).key(key).role("img").label(format!("{name} it would use"));
    col().w_full().gap(4.0).child(line).child(bar)
}

/// Both memories with what the version about to be downloaded would take of them.
pub fn preview(s: &AppState, card_mib: u64, ram_mib: u64, k: &Kit) -> El {
    let card =
        s.gpu.as_ref().map(|gpu| gauge("GPU memory", "version-bar", (s.others_mib(), card_mib, gpu.total_mib), k));
    let ram = s.ram_strip().map(|ram| {
        let taken = ram.others + ram.model;
        gauge("Normal RAM", "version-ram-bar", (taken, ram_mib, s.ram.total_mib), k)
    });
    col().w_full().gap(6.0).children(card).children(ram)
}

/// What there is to say on the right of the band, and whether it is bad news.
fn verdict(s: &AppState, forecast: Option<Forecast>, free_mib: u64, limited: bool) -> Option<(String, bool)> {
    match &s.run {
        Run::Running { overflow: Some(1..), .. } => Some(("GPU memory overflowed".into(), true)),
        Run::Running { overflow, .. } => overflow.map(|_| ("Nothing overflowed".into(), false)),
        Run::Starting { .. } | Run::Measuring { .. } | Run::Stopping { .. } => None,
        Run::Idle | Run::Failed { .. } => {
            let Forecast { mib, grows, .. } = forecast?;
            let name = hf::split_quant(s.selected()?).0;
            let most = if grows { "at most " } else { "" };
            if let Some(left) = free_mib.checked_sub(mib) {
                return Some((format!("{name} would leave {most}{} GB free", gb(left)), false));
            }
            let than = if limited { "it may take" } else { "is free" };
            Some((format!("{name} would need {} GB more than {than}", gb(mib - free_mib)), true))
        }
    }
}

/// The same for normal RAM.
fn ram_verdict(s: &AppState, planned: u64) -> Option<(String, bool)> {
    let model = s.picked().filter(|_| s.next_forecast().is_some())?;
    let name = hf::split_quant(&model.name).0;
    let fit = s.fit_alone_of(model);
    if planned == 0 {
        return fit.filter(|fit| fit.on_card()).map(|_| (format!("{name} fits on the GPU"), false));
    }
    let Some(left) = s.ram.free_mib.checked_sub(planned) else {
        return Some((format!("{name} would need {} GB more than is free", gb(planned - s.ram.free_mib)), true));
    };
    let poor = fit == Some(Fit::TooBig);
    let only = if poor { "only " } else { "" };
    Some((format!("{name} would leave {only}{} GB free", gb(left)), poor))
}

pub fn about(grows: bool) -> &'static str {
    if grows { "at least" } else { "about" }
}

/// One memory: what is free of it, what there is to say about that, its bar, and what the colours mean.
struct Meter {
    /// Of the figure, and of the bar.
    keys: (&'static str, &'static str),
    free_mib: u64,
    total_mib: u64,
    of: String,
    said: Option<(String, bool)>,
    blocks: Vec<Block>,
}

fn meter(meter: &Meter, k: &Kit) -> El {
    let Meter { keys, free_mib, total_mib, of, said, blocks } = meter;
    let free = text(format!("{} GB free", gb(*free_mib)))
        .key(keys.0)
        .font(figures(TextStyle::new(17.0, 600.0).lh(22.0)))
        .color(k.c.text_base)
        .nowrap();
    let said = said.as_ref().map(|(words, bad)| {
        let line = muted(words.as_str(), k).key(format!("{}:verdict", keys.1)).truncate().shrink();
        if *bad { line.color(k.c.danger.fg) } else { line }
    });
    let of = muted(format!("of {} GB {of}", gb(*total_mib)), k).nowrap();
    let line = row().w_full().gap(6.0).items_baseline().child(free).child(of).child(spacer()).children(said);
    let names = row().w_full().flex_wrap().gap(4.0).children(blocks.iter().map(|block| legend(block, k)));
    // drawn no wider than the room there is
    let mut room = *total_mib;
    let drawn: Vec<Block> = blocks
        .iter()
        .map(|block| {
            let mib = block.mib.min(room);
            room -= mib;
            Block { mib, label: String::new(), ..*block }
        })
        .collect();
    col().w_full().gap(8.0).child(line).child(bar(&drawn, *total_mib, k).key(keys.1)).child(names)
}

/// Normal RAM, beside which a model may need a part of. It looks like the card's memory.
fn ram(s: &AppState, k: &Kit) -> Option<Meter> {
    let RamStrip { others, model, planned, grows } = s.ram_strip()?;
    let solid =
        |key, part, label: &str, mib| Block { key, label: label.into(), mib, ink: Ink::Solid(look::memory(part, k)) };
    let rest = if s.is_busy() { "In use" } else { name(Part::Other) };
    let mut blocks = vec![solid("ram:other", Part::Other, rest, others)];
    if model > 0 {
        blocks.push(solid("ram:model", Part::Model, name(Part::Model), model));
    }
    if let Some(name) = s.selected().filter(|_| planned > 0) {
        let least = if grows { " (at least)" } else { "" };
        let label = format!("{}, once started{least}", hf::split_quant(name).0);
        blocks.push(Block { key: "ram:forecast", ..striped(label, planned, k) });
    }
    Some(Meter {
        keys: ("free-ram", "ram-strip"),
        free_mib: s.ram.free_mib,
        total_mib: s.ram.total_mib,
        of: "normal RAM".into(),
        said: ram_verdict(s, planned),
        blocks,
    })
}

/// The card's memory, while it can be read.
fn card(s: &AppState, k: &Kit) -> Option<Meter> {
    let (gpu, segments) = s.gpu.as_ref().zip(s.strip())?;
    let free = gpu.total_mib.saturating_sub(gpu.used_mib);
    let limit = s.prefs.vram_cap_mib.filter(|cap| *cap < gpu.total_mib);
    let forecast = s.next_forecast();
    let mut blocks: Vec<Block> = Vec::new();
    // nothing is drawn for what is free
    for segment in segments.into_iter().filter(|segment| segment.part != Part::Free) {
        // while a model comes or goes nobody can tell its part from the rest
        let name = if segment.part == Part::Other && s.is_busy() { "In use" } else { name(segment.part) };
        let (key, label) = (key(segment.part), name.to_string());
        blocks.push(Block { key, label, mib: segment.mib, ink: Ink::Solid(look::memory(segment.part, k)) });
    }
    if let Some((model, forecast)) = s.selected().zip(forecast) {
        let guess = if forecast.estimate { " (estimate)" } else { "" };
        let label = format!("{}, once started{guess}", hf::split_quant(model).0);
        blocks.push(striped(label, forecast.mib, k));
    }
    let within = limit.map_or(free, |cap| cap.min(free));
    let limit = limit.map_or_default(|cap| format!(", limit {} GB", cap >> 10));
    Some(Meter {
        keys: ("free", "strip"),
        free_mib: free,
        total_mib: gpu.total_mib,
        of: format!("GPU memory{limit}"),
        said: verdict(s, forecast, within, within < free),
        blocks,
    })
}

/// The band at the bottom of the window, always there: the card's memory and normal RAM, drawn alike.
pub fn band(s: &AppState, k: &Kit) -> El {
    let card = card(s, k).map_or_else(|| muted("GPU memory cannot be read yet", k).wrap(), |card| meter(&card, k));
    col()
        .key("memory")
        .w_full()
        .px(24.0)
        .pt(17.0)
        .pb(18.0)
        .gap(14.0)
        .fill(k.c.layer_01)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_base)
        .role("group")
        .label("Memory")
        .child(card)
        .children(ram(s, k).map(|ram| meter(&ram, k)))
}
