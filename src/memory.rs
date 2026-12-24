//! Where the card's memory goes: what the engine says it took, and the blocks the window draws.

use serde::{Deserialize, Serialize};

/// What the engine reports having put on the card when it loaded. Every figure is in MiB.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct MemoryReport {
    pub model: u64,
    pub context: u64,
    pub compute: u64,
    /// Everything the draft model took, when one was loaded.
    pub draft: Option<u64>,
}

impl MemoryReport {
    pub fn total(&self) -> u64 {
        self.model + self.context + self.compute + self.draft.unwrap_or(0)
    }
}

/// One GPU row of the engine's table: `(self = model + context + compute)`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Row {
    own: u64,
    model: u64,
    context: u64,
    compute: u64,
}

fn parse_row(line: &str) -> Option<Row> {
    // the card's name comes first and may hold brackets of its own: the figures are the last pair
    let inside = &line[line.rfind('(')? + 1..];
    let inside = &inside[..inside.find(')')?];
    let (own, parts) = inside.split_once('=')?;
    let mut parts = parts.split('+').map(|n| n.trim().parse::<u64>());
    let row = Row {
        own: own.trim().parse().ok()?,
        model: parts.next()?.ok()?,
        context: parts.next()?.ok()?,
        compute: parts.next()?.ok()?,
    };
    Some(row)
}

/// Reads the engine's "memory breakdown" tables from its log. The first table is the model's.
/// After the line announcing the "extra model", the first table that differs is the drafter's.
pub fn parse_report(log: &str) -> Option<MemoryReport> {
    let (mut main, mut draft, mut extra_announced) = (None, None, false);
    for line in log.lines() {
        if line.contains("extra model") {
            extra_announced = true;
        }
        // the row of the system RAM and the heading hold no figures in brackets
        if !line.contains("common_memory_breakdown_print") {
            continue;
        }
        let Some(row) = parse_row(line) else { continue };
        match main {
            None => main = Some(row),
            Some(first) if extra_announced && draft.is_none() && row != first => draft = Some(row.own),
            Some(_) => {}
        }
    }
    let main = main?;
    Some(MemoryReport { model: main.model, context: main.context, compute: main.compute, draft })
}

/// What a block of the memory strip stands for, in the order the strip draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Other programs: the desktop, a browser, a game.
    Other,
    Model,
    Context,
    Drafter,
    /// What the engine holds beyond what its report names.
    Working,
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub part: Part,
    pub mib: u64,
}

/// The strip's blocks for a card of `total_mib` with `used_mib` in use, `own_mib` of that by
/// ember's engine. Readings that do not add up are cut to fit, so the blocks always sum to the
/// card; blocks of 0 MiB are left out.
pub fn segments(total_mib: u64, used_mib: u64, own_mib: Option<u64>, report: Option<&MemoryReport>) -> Vec<Segment> {
    let used = used_mib.min(total_mib);
    let own = own_mib.unwrap_or(0).min(used);
    let mut blocks = vec![Segment { part: Part::Other, mib: used - own }];
    match report {
        Some(r) => {
            let mut left = own;
            for (part, want) in
                [(Part::Model, r.model), (Part::Context, r.context), (Part::Drafter, r.draft.unwrap_or(0))]
            {
                let mib = want.min(left);
                left -= mib;
                blocks.push(Segment { part, mib });
            }
            blocks.push(Segment { part: Part::Working, mib: left });
        }
        None => blocks.push(Segment { part: Part::Model, mib: own }),
    }
    blocks.push(Segment { part: Part::Free, mib: total_mib - used });
    blocks.retain(|s| s.mib > 0);
    blocks
}

/// GPU memory (MiB) that spilled into system RAM, or 0. `host_mib` is what the engine keeps there on
/// purpose; up to 300 MiB beside it is the driver's own and does not slow the PC down.
pub fn overflow(shared_mib: Option<u64>, host_mib: u64) -> u64 {
    shared_mib.map(|mib| mib.saturating_sub(host_mib)).filter(|mib| *mib > 300).unwrap_or(0)
}

/// The buffers the engine reports in system RAM for the GPU to reach, of the model and its drafter.
/// It may size one buffer twice while it starts; the last size counts.
pub fn parse_host(log_text: &str) -> u64 {
    let size = |line: &str| line.rsplit_once('=')?.1.trim().strip_suffix("MiB")?.trim().parse::<f64>().ok();
    let (mut total, mut compute) = (0.0, 0.0);
    for line in log_text.lines().filter(|l| l.contains("_Host") && l.contains("buffer size")) {
        let Some(mib) = size(line) else { continue };
        if line.contains("compute buffer") {
            compute = mib;
        } else {
            // the output buffer comes first: the next model begins
            total += compute + mib;
            compute = 0.0;
        }
    }
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a small positive size")]
    let mib = f64::ceil(total + compute) as u64;
    mib
}

#[cfg(test)]
mod tests {
    use super::Part::{Context, Drafter, Free, Model, Other, Working};
    use super::*;

    const LOG: &str = include_str!("../tests/fixtures/load.log");

    fn seg(part: Part, mib: u64) -> Segment {
        Segment { part, mib }
    }

    #[test]
    fn reads_the_main_model_and_the_drafter_from_a_real_log() {
        assert_eq!(
            parse_report(LOG),
            Some(MemoryReport { model: 11380, context: 305, compute: 148, draft: Some(1990) })
        );
    }

    #[test]
    fn a_log_without_the_table_gives_nothing() {
        assert_eq!(parse_report("load_tensors: done"), None);
    }

    #[test]
    fn a_log_with_one_table_has_no_drafter() {
        let first: Vec<&str> = LOG.lines().take(3).collect();
        assert_eq!(
            parse_report(&first.join("\n")),
            Some(MemoryReport { model: 11380, context: 305, compute: 148, draft: None })
        );
    }

    #[test]
    fn a_table_cut_in_the_middle_gives_nothing() {
        let row = LOG.lines().nth(1).unwrap();
        assert_eq!(parse_report(&row[..row.find('(').unwrap() + 9]), None);
    }

    #[test]
    fn idle_card_is_other_and_free() {
        assert_eq!(segments(16380, 1057, None, None), [seg(Other, 1057), seg(Free, 15323)]);
    }

    #[test]
    fn running_with_a_report_splits_the_engine() {
        let r = MemoryReport { model: 9465, context: 929, compute: 209, draft: Some(1990) };
        assert_eq!(
            segments(16380, 15146, Some(14089), Some(&r)),
            [
                seg(Other, 1057),
                seg(Model, 9465),
                seg(Context, 929),
                seg(Drafter, 1990),
                seg(Working, 1705),
                seg(Free, 1234)
            ]
        );
    }

    #[test]
    fn running_without_a_report_is_one_model_block() {
        assert_eq!(segments(16380, 15146, Some(14089), None), [seg(Other, 1057), seg(Model, 14089), seg(Free, 1234)]);
    }

    #[test]
    fn a_report_larger_than_what_the_engine_holds_is_cut_to_fit() {
        let r = MemoryReport { model: 9465, context: 929, compute: 209, draft: Some(1990) };
        assert_eq!(
            segments(16380, 11000, Some(10000), Some(&r)),
            [seg(Other, 1000), seg(Model, 9465), seg(Context, 535), seg(Free, 5380)]
        );
    }

    #[test]
    fn readings_that_do_not_add_up_are_clamped_and_always_sum_to_the_card() {
        let r = MemoryReport { model: 9465, context: 929, compute: 209, draft: Some(1990) };
        for (t, u, own) in
            [(16380, 17000, Some(14089)), (16380, 9000, Some(14089)), (0, 0, None), (16380, 15146, Some(0))]
        {
            assert_eq!(segments(t, u, own, None).iter().map(|s| s.mib).sum::<u64>(), t);
            assert_eq!(segments(t, u, own, Some(&r)).iter().map(|s| s.mib).sum::<u64>(), t);
        }
    }

    #[test]
    fn overflow_starts_above_300_mib_beside_what_the_engine_keeps_in_ram() {
        assert_eq!([overflow(None, 0), overflow(Some(300), 0), overflow(Some(301), 0)], [0, 0, 301]);
        assert_eq!([overflow(Some(490), 196), overflow(Some(600), 196)], [0, 404]);
    }

    #[test]
    fn the_engines_buffers_in_ram_are_added_up_from_its_log() {
        let log = "\
0.04.919.350 I llama_context:  CUDA_Host  output buffer size =     0.77 MiB
0.04.972.671 I sched_reserve:      CUDA0 compute buffer size =   209.00 MiB
0.04.972.671 I sched_reserve:  CUDA_Host compute buffer size =   109.78 MiB
0.06.135.868 I llama_context:  CUDA_Host  output buffer size =     0.77 MiB
0.06.140.494 I sched_reserve:  CUDA_Host compute buffer size =    90.00 MiB
0.06.197.464 I sched_reserve:  CUDA_Host compute buffer size =   109.78 MiB
";
        assert_eq!(parse_host(log), 222);
        assert_eq!(parse_host("nothing"), 0);
    }
}
