//! GPU memory readings. An NVIDIA card is read through its driver; a Mac
//! shares its memory with the GPU; any other card is read by asking the engine. On Windows also
//! the "shared" memory a process spilled into when the card ran out.

use crate::paths::Config;
use nvml_wrapper::{Nvml, error::NvmlError};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub total_mib: u64,
    pub used_mib: u64,
    /// Empty when it is not known.
    pub driver: String,
}

impl Gpu {
    pub fn free_mib(&self) -> u64 {
        self.total_mib.saturating_sub(self.used_mib)
    }

    /// What is printed on its box: drivers report a little less.
    pub fn total_gb(&self) -> u64 {
        (self.total_mib + 512) / 1024
    }

    /// The card as Hugging Face's listings name it, like `rtx-4080-super-16gb`. One it does not know is
    /// left out of the listing's filters there.
    pub fn on_hugging_face(&self) -> Option<String> {
        const NOISE: [&str; 8] = ["nvidia", "geforce", "amd", "radeon", "intel", "intel(r)", "graphics", "gpu"];
        // `AMD Radeon RX 7800 XT (RADV NAVI32)`
        let name = self.name.to_lowercase();
        let name = name.split(" (").next().unwrap_or(&name);
        let words = name.split_whitespace().map(|w| if w == "arc(tm)" { "arc" } else { w });
        let words: Vec<&str> = words.filter(|w| !NOISE.contains(w)).collect();
        words
            .iter()
            .any(|w| w.contains(|c: char| c.is_ascii_digit()))
            .then(|| format!("{}-{}gb", words.join("-"), self.total_gb()))
    }
}

/// The GPU models run on. `index` counts NVIDIA cards. None when nothing can tell.
pub fn query(index: u32) -> Option<Gpu> {
    query_since(index, Duration::ZERO)
}

/// For a display that asks all the time: where only the engine can tell, its answer may be 10 s old.
pub fn glance(index: u32) -> Option<Gpu> {
    query_since(index, Duration::from_secs(10))
}

fn query_since(index: u32, age: Duration) -> Option<Gpu> {
    if cfg!(target_os = "macos") {
        return mac();
    }
    nvidia(index).or_else(|| {
        let cfg = Config::load().ok()?;
        ask_engine(&cfg.engines.get(cfg.engine.as_ref()?)?.server, age)
    })
}

/// The kind of engine build that uses this machine's GPU best.
pub fn backend() -> &'static str {
    if cfg!(target_os = "macos") {
        "metal"
    } else if nvidia(0).is_some() {
        "cuda"
    } else {
        // AMD and Intel; without any GPU this build runs on the processor
        "vulkan"
    }
}

/// None when there is no NVIDIA card or its driver does not answer.
fn nvidia(index: u32) -> Option<Gpu> {
    static DRIVER: Mutex<Option<Nvml>> = Mutex::new(None);
    let mut driver = DRIVER.lock().unwrap_or_else(PoisonError::into_inner);
    if driver.is_none() {
        *driver = Nvml::init().ok();
    }
    let gpu = read_nvidia(driver.as_ref()?, index).ok();
    if gpu.is_none() {
        // the driver may have been updated meanwhile: the next reading opens it anew
        *driver = None;
    }
    gpu
}

fn read_nvidia(driver: &Nvml, index: u32) -> Result<Gpu, NvmlError> {
    let card = driver.device_by_index(index)?;
    let memory = card.memory_info()?;
    Ok(Gpu {
        name: card.name()?,
        total_mib: memory.total >> 20,
        used_mib: memory.used >> 20,
        driver: driver.sys_driver_version()?,
    })
}

/// The memory of a Mac, which its GPU shares. What the GPU may not have counts as in use.
fn mac() -> Option<Gpu> {
    let ram = read_ram()?;
    Some(Gpu { name: chip(), ..shared_with_gpu(ram.total_mib, ram.free_mib) })
}

/// The processor's name, `Apple M4 Max`: on a Mac the GPU is a part of it.
fn chip() -> String {
    static NAME: OnceLock<String> = OnceLock::new();
    let read = || {
        let mut sys = sysinfo::System::new().ok()?;
        sys.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
        Some(sys.cpus().first()?.brand().to_string())
    };
    NAME.get_or_init(|| read().unwrap_or_else(|| "Apple GPU".into())).clone()
}

/// Normal RAM in MiB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ram {
    pub total_mib: u64,
    /// What programs can still have.
    pub free_mib: u64,
}

fn read_ram() -> Option<Ram> {
    let mut sys = sysinfo::System::new().ok()?;
    sys.refresh_memory();
    Some(Ram { total_mib: sys.total_memory() >> 20, free_mib: sys.available_memory() >> 20 })
}

/// macOS lets the GPU have two thirds of the memory, three quarters on a Mac with more than 36 GB.
fn shared_with_gpu(total_mib: u64, available_mib: u64) -> Gpu {
    let most = if total_mib > 36 * 1024 { total_mib / 4 * 3 } else { total_mib / 3 * 2 };
    Gpu { name: String::new(), total_mib, used_mib: total_mib - available_mib.min(most), driver: String::new() }
}

/// Normal RAM (MiB) that is certainly the engine's own: on Linux all of it that is not a file's, on Windows what
/// the card can reach. 0 when that cannot be told.
pub fn held_mib(pid: u32) -> u64 {
    if cfg!(target_os = "linux") {
        std::fs::read_to_string(format!("/proc/{pid}/status")).map_or(0, |status| own_kib(&status) >> 10)
    } else {
        shared_mib(pid).unwrap_or(0)
    }
}

/// From Linux' account of a process, in KiB.
fn own_kib(status: &str) -> u64 {
    let kib = |line: &str| {
        let size = line.strip_prefix("RssAnon:").or_else(|| line.strip_prefix("RssShmem:"))?;
        size.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()
    };
    status.lines().filter_map(kib).sum()
}

/// Normal RAM beside the card's. Nothing on a Mac, where the card takes from the same memory.
pub fn ram() -> Ram {
    if cfg!(target_os = "macos") { Ram::default() } else { read_ram().unwrap_or_default() }
}

/// What the engine says about the card it would use: an AMD or Intel one, through Vulkan. It has
/// to load its whole GPU part for that, so an answer up to `age` old is used again.
fn ask_engine(server: &Path, age: Duration) -> Option<Gpu> {
    static LAST: Mutex<Option<(PathBuf, Instant, Option<Gpu>)>> = Mutex::new(None);
    // on Windows the engine is told what it may use, not what other programs hold: only the card
    // itself is taken from it, and that does not change
    let used = adapters_used_mib();
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let known = last.as_ref().filter(|(of, at, _)| of == server && (used.is_some() || at.elapsed() < age));
    let gpu = if let Some((_, _, gpu)) = known {
        gpu.clone()
    } else {
        let out = crate::proc::command(server).arg("--list-devices").output().ok()?;
        let gpu = parse_devices(&String::from_utf8_lossy(&out.stdout));
        *last = Some((server.into(), Instant::now(), gpu.clone()));
        gpu
    };
    gpu.map(|gpu| Gpu { used_mib: used.map_or(gpu.used_mib, |used| used.min(gpu.total_mib)), ..gpu })
}

/// The first line like `  Vulkan0: AMD Radeon RX 7800 XT (16368 MiB, 15006 MiB free)`.
fn parse_devices(text: &str) -> Option<Gpu> {
    text.lines().find_map(|line| {
        let (_, device) = line.strip_prefix("  ")?.split_once(": ")?;
        let (name, memory) = device.rsplit_once(" (")?;
        let (total, free) = memory.strip_suffix(" MiB free)")?.split_once(" MiB, ")?;
        let (total_mib, free) = (total.parse().ok()?, free.parse::<u64>().ok()?);
        Some(Gpu { name: name.into(), total_mib, used_mib: total_mib.saturating_sub(free), driver: String::new() })
    })
}

/// System RAM (MiB) that process `pid` is using as overflow GPU memory. Windows only; a value
/// well above zero means the model no longer fits on the card and everything slows down.
#[cfg(windows)]
pub fn shared_mib(pid: u32) -> Option<u64> {
    counter_mib("\\GPU Process Memory(*)\\Shared Usage", &format!("pid_{pid}_"))
}

/// Memory (MiB) all programs together hold on the graphics cards.
#[cfg(windows)]
fn adapters_used_mib() -> Option<u64> {
    counter_mib("\\GPU Adapter Memory(*)\\Dedicated Usage", "")
}

/// The sum of a Windows performance counter over the instances whose name starts with `prefix`.
#[cfg(windows)]
fn counter_mib(path: &str, prefix: &str) -> Option<u64> {
    use windows_sys::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_LARGE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW,
        PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    };
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let prefix: Vec<u16> = prefix.encode_utf16().collect();
    // SAFETY: plain PDH calls on handles owned by this function; the item buffer is sized and
    // aligned as PDH asks, and item names are NUL-terminated strings inside that buffer.
    unsafe {
        let mut query: PDH_HQUERY = std::ptr::null_mut();
        if PdhOpenQueryW(std::ptr::null(), 0, &raw mut query) != 0 {
            return None;
        }
        let mut counter: PDH_HCOUNTER = std::ptr::null_mut();
        let mut result = None;
        if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &raw mut counter) == 0 && PdhCollectQueryData(query) == 0 {
            let (mut size, mut count) = (0u32, 0u32);
            let rc = PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_LARGE,
                &raw mut size,
                &raw mut count,
                std::ptr::null_mut(),
            );
            if rc == PDH_MORE_DATA && size > 0 {
                let mut buf = vec![0u64; (size as usize).div_ceil(8)];
                let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                if PdhGetFormattedCounterArrayW(counter, PDH_FMT_LARGE, &raw mut size, &raw mut count, items) == 0 {
                    let mut bytes = 0u64;
                    for i in 0..count as usize {
                        let item = &*items.add(i);
                        let mut len = 0;
                        while *item.szName.add(len) != 0 {
                            len += 1;
                        }
                        let name = std::slice::from_raw_parts(item.szName, len);
                        if name.starts_with(&prefix) && item.FmtValue.CStatus == 0 {
                            bytes += u64::try_from(item.FmtValue.Anonymous.largeValue).unwrap_or(0);
                        }
                    }
                    result = Some(bytes >> 20);
                }
            }
        }
        PdhCloseQuery(query);
        result
    }
}

#[cfg(not(windows))]
pub fn shared_mib(_pid: u32) -> Option<u64> {
    None
}

#[cfg(not(windows))]
fn adapters_used_mib() -> Option<u64> {
    None
}

/// Watches GPU memory in the background while a model loads and runs, keeping the peaks.
pub struct Sampler {
    /// Dropped to say that it is over.
    stop: Sender<()>,
    thread: JoinHandle<Peaks>,
}

#[derive(Default)]
pub struct Peaks {
    pub used_mib: Option<u64>,
    pub shared_mib: Option<u64>,
}

impl Sampler {
    pub fn start(gpu_index: u32, pid: u32) -> Sampler {
        let (stop, stopped) = channel::<()>();
        let thread = std::thread::spawn(move || {
            let mut peaks = Peaks::default();
            loop {
                let last = !matches!(stopped.recv_timeout(Duration::from_millis(400)), Err(RecvTimeoutError::Timeout));
                // where the engine has to be asked, it would take speed from the one that is measured
                let age = if last { Duration::ZERO } else { Duration::from_secs(5) };
                peaks.used_mib = peaks.used_mib.max(query_since(gpu_index, age).map(|gpu| gpu.used_mib));
                peaks.shared_mib = peaks.shared_mib.max(shared_mib(pid));
                if last {
                    return peaks;
                }
            }
        });
        Sampler { stop, thread }
    }

    /// Reads a last time, so the engine must still be there.
    pub fn finish(self) -> Peaks {
        drop(self.stop);
        self.thread.join().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_program_holds_itself_leaves_out_its_files() {
        // FLYX with Qwen4 `AD-IQ2_XXS`, whose word table is in shared memory
        let status =
            "Name:\tflyx\nVmRSS:\t25280512 kB\nRssAnon:\t  587202 kB\nRssFile:\t13212057 kB\nRssShmem:\t11481907 kB\n";
        assert_eq!(own_kib(status) >> 10, 11_786);
        assert_eq!(own_kib("Name:\tkthreadd\n"), 0);
    }

    #[test]
    fn hugging_face_is_told_which_card_this_is() {
        let slug = |name: &str, total_mib| {
            Gpu { name: name.into(), total_mib, used_mib: 0, driver: String::new() }.on_hugging_face()
        };
        for (name, mib, there) in [
            ("NVIDIA GeForce RTX 4080 SUPER", 16376, "rtx-4080-super-16gb"),
            ("NVIDIA GeForce RTX 4060 Ti", 8188, "rtx-4060-ti-8gb"),
            ("NVIDIA GeForce RTX 4090 Laptop GPU", 16376, "rtx-4090-laptop-16gb"),
            ("AMD Radeon RX 7900 XTX (RADV NAVI31)", 24560, "rx-7900-xtx-24gb"),
            ("Intel(R) Arc(tm) B580 Graphics (BMG G21)", 12216, "arc-b580-12gb"),
            ("Apple M4 Max", 36 << 10, "apple-m4-max-36gb"),
        ] {
            assert_eq!(slug(name, mib).as_deref(), Some(there));
        }
        assert_eq!(slug("AMD Radeon Graphics", 512), None);
    }

    #[test]
    fn reads_the_card_from_the_engines_device_list() {
        let list = "Available devices:\n  Vulkan0: AMD Radeon RX 7800 XT (RADV NAVI32) (16368 MiB, 15006 MiB free)\n";
        let g = parse_devices(list).unwrap();
        assert_eq!((g.name.as_str(), g.total_mib, g.used_mib), ("AMD Radeon RX 7800 XT (RADV NAVI32)", 16368, 1362));
        assert_eq!(parse_devices("Available devices:\n  (none)\n"), None);
    }

    #[test]
    #[cfg(unix)]
    fn a_display_does_not_start_the_engine_for_every_reading() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ember-ask-engine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (server, asked) = (dir.join("llama-server"), dir.join("asked"));
        let script = "#!/bin/sh\necho x >> \"${0%/*}/asked\"\necho '  Vulkan0: Card (100 MiB, 60 MiB free)'\n";
        std::fs::write(&server, script).unwrap();
        std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ask = |age| ask_engine(&server, Duration::from_secs(age)).unwrap().used_mib;
        let times = || std::fs::read_to_string(&asked).unwrap().lines().count();
        assert_eq!([ask(10), ask(10), ask(10)], [40; 3]);
        assert_eq!(times(), 1);
        ask(0);
        assert_eq!(times(), 2, "Start and Stop need the memory of right now");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mac_keeps_part_of_its_memory_from_the_gpu() {
        let free = |total, available| {
            let g = shared_with_gpu(total, available);
            g.total_mib - g.used_mib
        };
        assert_eq!(free(24576, 20000), 16384);
        assert_eq!(free(24576, 9000), 9000);
        assert_eq!(free(65536, 60000), 49152);
    }
}
