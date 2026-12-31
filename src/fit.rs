//! Whether a model fits this PC: on the card, or partly in normal RAM.

use crate::gpu::{self, Gpu};
use crate::hf::Version;
use crate::http;
use crate::paths::Config;

/// How a version is expected to sit on the card. An estimate, before anything is downloaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    WithDrafter,
    Fits,
    /// Only without the safety margin.
    Tight,
    /// Bigger than the card, but made of experts: part of it waits in normal RAM and it stays fast.
    Shared,
    /// Bigger than the card, and normal RAM is no help: too little of it is free, or the model would be
    /// many times slower there. It is not started.
    TooBig,
}

impl Fit {
    /// Worth offering: it answers at a good speed.
    pub fn runs_well(self) -> bool {
        self != Fit::TooBig
    }
    pub fn on_card(self) -> bool {
        matches!(self, Fit::WithDrafter | Fit::Fits | Fit::Tight)
    }
}

/// Normal RAM (MiB) that stays free for everything else on the PC.
const RAM_KEPT_MIB: u64 = 4096;

/// What a split model leaves to normal RAM beyond its overhang (MiB): the card also holds 64K of context
/// and a wider margin. `Qwen3.8-35B-A3B` as `Q4_K_M` took 8,300 where 6,800 did not fit.
const SPLIT_MIB: u64 = 1536;

/// The memory a model can have, in MiB.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// Free on the card, and within the limit the user set.
    pub card: u64,
    /// To keep free of that.
    pub keep: u64,
    /// Free normal RAM; 0 when it is not known, or is the card's memory too, as on a Mac.
    pub ram: u64,
    /// Free on the card beyond the limit: no model may take it.
    pub beyond: u64,
}

impl Room {
    pub fn now(card: &Gpu, cfg: &Config) -> Room {
        Room::within(card.free_mib(), cfg.vram_cap_mib, cfg.safety_mib, gpu::ram().free_mib)
    }
    /// `free` on the card, of which a model may have `cap` and has to leave `safety`.
    pub fn within(free: u64, cap: Option<u64>, safety: u64, ram: u64) -> Room {
        let card = cap.map_or(free, |cap| cap.min(free));
        let beyond = free - card;
        Room { card, keep: safety.saturating_sub(beyond), ram, beyond }
    }
    /// What a model may take on the card.
    pub fn avail(&self) -> u64 {
        self.card.saturating_sub(self.keep)
    }
    /// What the engine has to leave free on the card.
    pub fn margin(&self) -> u64 {
        self.beyond + self.keep
    }
    /// The same where the card may not be readable.
    pub fn margin_on(room: Option<&Room>, cfg: &Config) -> u64 {
        room.map_or(cfg.safety_mib, Room::margin)
    }
    fn ram(&self) -> u64 {
        self.ram.saturating_sub(RAM_KEPT_MIB)
    }
    /// What a model of `size` bytes does not find on the card, in MiB.
    fn over(&self, size: u64) -> u64 {
        ((size >> 20) + WORK_MIB + self.keep).saturating_sub(self.card)
    }
    /// There is RAM for all experts, and the card can keep copies of the busy ones.
    pub fn holds_all(&self, size: u64) -> bool {
        size >> 20 <= self.ram()
    }
    /// Normal RAM (MiB) that a model of experts takes.
    pub fn ram_for(&self, size: u64) -> u64 {
        if self.holds_all(size) { size >> 20 } else { self.over(size) + SPLIT_MIB }
    }
    /// The normal RAM (MiB) a model takes on FLYX, and whether its word table is a part of that. Where there is room
    /// FLYX keeps a second copy of the experts there, also when the card holds them all: a long chat writes faster
    /// with it. The table comes on top of that, but never on Windows (`keeps_tables`).
    pub fn on_flyx(&self, parts: &Parts, keeps_tables: bool) -> (u64, bool) {
        let copies = if parts.experts { (parts.memory >> 20).saturating_sub(ONLY_ON_CARD_MIB) } else { 0 };
        let table = parts.table >> 20;
        if keeps_tables && table > 0 && copies + table <= self.ram() {
            return (FLYX_MIB + copies + table, true);
        }
        let least = if parts.off_card { self.over(parts.memory) + SPLIT_MIB } else { 0 };
        (FLYX_MIB + if copies <= self.ram() { copies.max(least) } else { least }, false)
    }
    /// It leaves other programs enough normal RAM (MiB) when it takes this much.
    pub fn spares(&self, mib: u64) -> bool {
        mib <= self.ram() + FLYX_MIB
    }
    /// Normal RAM (MiB) that has to be free before ember starts a model of experts of `size` bytes.
    pub fn ram_wanted(&self, size: u64) -> u64 {
        self.ram_for(size) + RAM_KEPT_MIB
    }
}

/// Normal RAM FLYX takes for itself: 0.8 to 1.2 GB with Qwen4 `AD-IQ2_XXS`.
const FLYX_MIB: u64 = 1024;
/// What of a model with experts is not in them, so that FLYX has it on the card only: 2.1 GB of Qwen4 `AD-IQ2_XXS`,
/// 2.3 GB of `UD-IQ3_XXS`.
const ONLY_ON_CARD_MIB: u64 = 2200;

/// What of a model may be in normal RAM, in bytes.
pub struct Parts {
    /// What has to be in memory while it runs, on the card or not.
    pub memory: u64,
    /// Its word table, see `gguf::Meta::table_bytes`.
    pub table: u64,
    /// The image projector: llama.cpp keeps it there, FLYX on the disk.
    pub images: u64,
    /// See `gguf::Meta::has_experts`.
    pub experts: bool,
    /// It is made of experts and bigger than the card.
    pub off_card: bool,
}

/// The least the engine needs beyond the file for its context and working memory, and what a
/// drafter needs beyond its own file: measured on the test model at 16k context.
pub const WORK_MIB: u64 = 512;

/// The memory a version needs on the card, in MiB, without the drafter.
pub fn needs_mib(version: &Version) -> u64 {
    (version.in_memory() >> 20) + WORK_MIB
}

/// `free_mib` is the card minus what other programs hold. The image projector is not counted:
/// ember runs it on the CPU.
pub fn of(version: &Version, room: &Room) -> Fit {
    let drafter = version.drafter.as_ref().map(|d| (d.size >> 20) + WORK_MIB);
    if drafter.is_some_and(|d| needs_mib(version) + d + room.keep <= room.card) {
        return Fit::WithDrafter;
    }
    alone(version.in_memory(), version.experts, room)
}

/// The same for the model without its drafter, from what it has in memory.
pub fn alone(size: u64, experts: bool, room: &Room) -> Fit {
    let alone = (size >> 20) + WORK_MIB;
    if room.over(size) == 0 {
        Fit::Fits
    } else if alone <= room.card {
        Fit::Tight
    } else if experts && room.ram_for(size) <= room.ram() {
        Fit::Shared
    } else {
        Fit::TooBig
    }
}

/// Why a model that is `Fit::TooBig` cannot run, and what helps.
pub fn too_big(size: u64, experts: bool, room: &Room) -> String {
    let gb = |mib| format!("{} GB", http::gb(mib));
    let limit = if room.beyond > 0 { ", raise the GPU memory limit in Settings" } else { "" };
    if experts && room.ram > 0 {
        let (needs, has) = (gb(room.ram_wanted(size)), gb(room.ram));
        return format!(
            "It needs about {needs} of free normal RAM, and you have {has}. Close other programs{limit} or pick a smaller version."
        );
    }
    let ram = if experts { "" } else { " Normal RAM is no help: this kind of model would be very slow there." };
    format!(
        "It needs about {}, and your GPU has {} for it.{ram} Close other programs{limit} or pick a smaller version.",
        gb((size >> 20) + WORK_MIB),
        gb(room.avail())
    )
}

/// The largest version that fits safely. A smaller one that has room for its drafter, and so
/// answers faster, is better only while it is at most an eighth smaller: speed is not worth more
/// quality than that.
pub fn best(versions: &[Version], room: &Room) -> Option<usize> {
    let largest = |wanted: &[Fit]| {
        (0..versions.len()).filter(|&i| wanted.contains(&of(&versions[i], room))).max_by_key(|&i| versions[i].size())
    };
    let Some(safe) = largest(&[Fit::WithDrafter, Fit::Fits]) else {
        // none on the card alone: a model of experts still runs well with normal RAM
        return largest(&[Fit::Shared]);
    };
    let close = |i: &usize| versions[*i].size() >= versions[safe].size() / 8 * 7;
    largest(&[Fit::WithDrafter]).filter(close).or(Some(safe))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hf::tests::{muse, qwen4};
    use crate::hf::versions;

    /// A card with this much free, on a PC with 24 GB of free RAM.
    fn room(card_mib: u64) -> Room {
        Room { card: card_mib, keep: 512, ram: 24 << 10, beyond: 0 }
    }

    #[test]
    fn flyx_keeps_a_second_copy_of_the_experts_where_there_is_room() {
        // Qwen4 `AD-IQ2_XXS` on a 16 GB card: 9.5 GB measured with the table on the disk, 1.2 GB with little RAM free
        let parts =
            Parts { memory: 11_080 << 20, table: 10_987 << 20, images: 861 << 20, experts: true, off_card: false };
        let room = |ram| Room { card: 15_400, keep: 1024, ram, beyond: 0 };
        assert_eq!(room(57_139).on_flyx(&parts, false), (9904, false), "Windows");
        assert_eq!(room(57_139).on_flyx(&parts, true), (20_891, true), "Linux");
        assert_eq!(room(14_500).on_flyx(&parts, true), (9904, false));
        assert_eq!(room(9000).on_flyx(&parts, true), (1024, false));
        assert_eq!(room(57_139).on_flyx(&Parts { experts: false, table: 0, ..parts }, true), (1024, false));
    }

    #[test]
    fn a_model_of_experts_may_be_bigger_than_the_card() {
        let size = 21_713_462_944; // Qwen3.8-35B-A3B Q4_K_M
        let pc = |ram_gb: u64| Room { ram: ram_gb << 10, ..room(15_458) };
        assert_eq!(alone(size, true, &pc(24)), Fit::Shared);
        assert_eq!(alone(size, false, &pc(24)), Fit::TooBig, "it would crawl in normal RAM");
        assert_eq!(alone(size, true, &pc(12)), Fit::Shared);
        assert_eq!(alone(size, true, &pc(11)), Fit::TooBig, "it would take 7.6 GB and leave less than 4");
        assert_eq!(alone(size, true, &pc(0)), Fit::TooBig, "a Mac, or not known");
        assert_eq!(alone(size / 2, true, &pc(24)), Fit::Fits);
        // all of it in RAM when there is room for that, else only what the card cannot take
        assert_eq!((pc(28).ram_for(size), pc(16).ram_for(size)), (20_707, 7_809));
    }

    #[test]
    fn a_limit_is_what_a_model_may_take_of_the_card() {
        let free = 15_458;
        let whole = Room::within(free, None, 512, 0);
        assert_eq!((whole.avail(), whole.margin()), (free - 512, 512));
        // the limit leaves more than enough beside the model: all of it is for the model
        let half = Room::within(free, Some(8192), 512, 0);
        assert_eq!((half.avail(), half.margin()), (8192, free - 8192));
        // a limit just under what is free still keeps the safety margin
        let near = Room::within(free, Some(free - 100), 512, 0);
        assert_eq!((near.avail(), near.margin()), (free - 512, 512));
        // more than there is free
        assert_eq!(Room::within(free, Some(16_384), 512, 0).avail(), free - 512);
    }

    #[test]
    fn what_is_recommended_follows_the_limit() {
        let all = muse();
        let (whole, capped) = (Room::within(15_458, None, 512, 0), Room::within(15_458, Some(13 << 10), 512, 0));
        assert!(all.iter().any(|v| of(v, &whole).on_card() && !of(v, &capped).on_card()), "the limit rules one out");
        let best = &all[super::best(&all, &capped).unwrap()];
        assert!(of(best, &capped).on_card() && (best.size() >> 20) + WORK_MIB <= 13 << 10, "{}", best.label);
        assert!(too_big(20 << 30, false, &Room::within(15_458, Some(8192), 512, 0)).contains("limit"));
        assert!(!too_big(20 << 30, false, &Room::within(15_458, None, 512, 0)).contains("limit"));
    }

    #[test]
    fn a_word_table_needs_no_memory() {
        let mut all = versions(&qwen4()).into_iter().map(|v| Version { experts: true, ..v }).collect::<Vec<_>>();
        // 15 GB free on the card and 16 GB of normal RAM
        let pc = Room { ram: 16 << 10, ..room(15_458) };
        assert_eq!(all.iter().map(|v| of(v, &pc)).collect::<Vec<_>>(), [Fit::TooBig, Fit::TooBig]);
        for version in &mut all {
            version.table = version.files[1].size;
        }
        assert_eq!(all.iter().map(|v| of(v, &pc)).collect::<Vec<_>>(), [Fit::Shared, Fit::Shared]);
        assert_eq!(all[1].size(), 31_090_258_240, "all of it is downloaded");
    }

    #[test]
    fn the_fit_labels_and_the_best_fit_follow_the_card() {
        let all = muse();
        // a 16 GB card with 0.9 GB held by other programs
        let free = 16380 - 922;
        assert_eq!(
            all.iter().map(|v| of(v, &room(free))).collect::<Vec<_>>(),
            [Fit::TooBig, Fit::Tight, Fit::Fits, Fit::WithDrafter, Fit::WithDrafter, Fit::WithDrafter]
        );
        let best = |free| super::best(&all, &room(free)).map(|i| all[i].label.as_str());
        assert_eq!(best(free), Some("IQ3_S"));
        // less room: the largest alone, not a much smaller one with its drafter; then nothing
        assert_eq!(best(16380 - 2048), Some("Q3_K_M"));
        assert_eq!(best(16380 - 2600), Some("IQ3_XXS"));
        assert_eq!(best(16380 - 2830), Some("IQ3_S"));
        assert_eq!(best(11700), Some("IQ3_XXS"));
        assert_eq!(best(6000), None);
        // no drafter in the repository: the largest that fits alone
        let plain: Vec<Version> = all.iter().cloned().map(|v| Version { drafter: None, ..v }).collect();
        assert_eq!(super::best(&plain, &room(free)).map(|i| plain[i].label.as_str()), Some("Q3_K_M"));
    }
}
