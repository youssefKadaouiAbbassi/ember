//! Where the card's memory goes: the band at the bottom of the window, and the small bar beside a
//! version that is about to be downloaded. What a model will take before it runs is striped.

use super::group::{dot, figures, muted, quiet};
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

/// One colour per part, in a fixed order that keeps neighbours apart for colour-blind eyes too.
fn colour(part: Part, k: &Kit) -> Color {
    let (light, dark) = match part {
        Part::Other => (0x0073_7780, 0x0073_7780),
        Part::Model => (0x0025_7de0, 0x0033_8ced),
        Part::Context => (0x00f4_7230, 0x00e7_6624),
        Part::Drafter => (0x0000_b894, 0x0000_a888),
        Part::Working => (0x00f2_a600, 0x00d2_8e05),
        Part::Free => return k.c.surface_weak,
    };
    Color::srgb(if k.dark { dark } else { light })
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
fn bar(blocks: &[Block], total_mib: u64, height: f32, radius: f32, k: &Kit) -> El {
    let mut bar = row().w_full().h(height).clip_rounded(radius).fill(k.c.surface_weak);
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

/// The bar of the version about to be downloaded, on a card of `total_mib`.
pub fn preview(others_mib: u64, needs_mib: u64, total_mib: u64, k: &Kit) -> El {
    let others =
        Block { key: "seg:others", label: String::new(), mib: others_mib, ink: Ink::Solid(colour(Part::Other, k)) };
    let needs = striped(String::new(), needs_mib.min(total_mib.saturating_sub(others_mib)), k);
    bar(&[others, needs], total_mib, 20.0, 6.0, k).key("version-bar").role("img").label("GPU memory it would use")
}

/// What there is to say on the right of the band, and whether it is bad news.
fn verdict(s: &AppState, forecast: Option<Forecast>, free_mib: u64, limited: bool) -> Option<(String, bool)> {
    match &s.run {
        Run::Running { overflow: Some(1..), .. } => Some(("GPU memory overflowed".into(), true)),
        // its share of normal RAM has a bar of its own
        Run::Running { state, .. } if state.shares_ram => None,
        Run::Running { overflow, .. } => overflow.map(|_| ("Nothing spilled into system RAM".into(), false)),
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

pub fn about(grows: bool) -> &'static str {
    if grows { "at least" } else { "about" }
}

/// "12.3 GB free" and what of.
fn headline(key: &'static str, free_mib: u64, of: String, k: &Kit) -> El {
    let free = text(format!("{} GB free", gb(free_mib)))
        .key(key)
        .font(figures(TextStyle::new(17.0, 600.0).lh(22.0)))
        .color(k.c.text_base)
        .nowrap();
    row().w_full().gap(6.0).items_baseline().child(free).child(muted(of, k).nowrap()).child(spacer())
}

/// Normal RAM, under the card's memory while a model has a part of it there.
fn ram(s: &AppState, k: &Kit) -> Option<El> {
    let RamStrip { others, model, planned, grows } = s.ram_strip()?;
    let solid = |part, label: &str, mib| {
        let key = if part == Part::Model { "ram:model" } else { "ram:other" };
        Block { key, label: label.into(), mib, ink: Ink::Solid(colour(part, k)) }
    };
    let rest = if s.is_busy() { "In use" } else { name(Part::Other) };
    let mut blocks = vec![solid(Part::Other, rest, others)];
    if model > 0 {
        blocks.push(solid(Part::Model, name(Part::Model), model));
    }
    let mut names: Vec<El> = blocks.iter().map(|b| legend(b, k)).collect();
    if planned > 0 {
        let block = Block { key: "ram:forecast", ..striped(format!("The model, {}", about(grows)), planned, k) };
        names.push(legend(&block, k));
        blocks.push(Block { mib: planned.min(s.ram.free_mib), ..block });
    }
    let of = format!("of {} GB normal RAM", gb(s.ram.total_mib));
    let line = headline("free-ram", s.ram.free_mib, of, k).child(row().mr(-12.0).children(names));
    let drawn = bar(&blocks, s.ram.total_mib, 20.0, 6.0, k).key("ram-strip");
    Some(col().w_full().pt(6.0).gap(8.0).child(line).child(drawn))
}

/// The band at the bottom of the window, always there.
pub fn band(s: &AppState, k: &Kit) -> El {
    let band = col()
        .key("memory")
        .w_full()
        .px(24.0)
        .pt(17.0)
        .pb(20.0)
        .gap(10.0)
        .fill(k.c.layer_01)
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_base)
        .role("group")
        .label("GPU memory");
    let (Some(gpu), Some(segments)) = (&s.gpu, s.strip()) else {
        return band.child(muted("GPU memory cannot be read yet", k).wrap());
    };
    let running = matches!(s.run, Run::Running { .. });
    let free = gpu.total_mib.saturating_sub(gpu.used_mib);
    let limit = s.prefs.vram_cap_mib.filter(|cap| *cap < gpu.total_mib);
    let forecast = s.next_forecast();
    let mut blocks: Vec<Block> = Vec::new();
    for segment in segments {
        // nothing is drawn for what is free, and it is only worth a figure beside the others
        if segment.part != Part::Free || running {
            // while a model comes or goes nobody can tell its part from the rest
            let name = if segment.part == Part::Other && s.is_busy() { "In use" } else { name(segment.part) };
            let (key, label) = (key(segment.part), name.to_string());
            blocks.push(Block { key, label, mib: segment.mib, ink: Ink::Solid(colour(segment.part, k)) });
        }
    }
    let mut names: Vec<El> = blocks.iter().map(|b| legend(b, k)).collect();
    if let Some((model, forecast)) = s.selected().zip(forecast) {
        let guess = if forecast.estimate { " (estimate)" } else { "" };
        let label = format!("{}, once started{guess}", hf::split_quant(model).0);
        let block = striped(label, forecast.mib, k);
        names.push(legend(&block, k));
        // drawn no wider than the room there is
        blocks.push(Block { mib: forecast.mib.min(free), ..block });
    }
    let drawn = bar(&blocks, gpu.total_mib, 28.0, 8.0, k).key("strip");
    let names = row().w_full().flex_wrap().gap(4.0).children(names);
    let within = limit.map_or(free, |cap| cap.min(free));
    let said = verdict(s, forecast, within, within < free).map(|(words, bad)| {
        let line = muted(words, k).key("verdict").truncate().shrink();
        if bad { line.color(k.c.danger.fg) } else { line }
    });
    let limit = limit.map_or_default(|cap| format!(", limit {} GB", cap >> 10));
    let ram = ram(s, k);
    let which = if ram.is_some() { " GPU memory" } else { "" };
    let of = format!("of {} GB{which}{limit}", gb(gpu.total_mib));
    let line = headline("free", free, of, k).children(said);
    band.child(line).child(drawn).child(names).children(ram)
}
