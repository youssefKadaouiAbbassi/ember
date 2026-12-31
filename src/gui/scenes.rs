//! Fixed states of the window: what the screenshots show and what the view tests draw.

use super::core::{Chosen, ModelInfo, Prefs};
use super::state::{AppState, Dialog, Listing, Msg, Offer, Over, Page, Phase, Run, Transfer, Update};
use crate::engine::Newer;
use crate::events::{Cancel, Step};
use crate::gpu::{Gpu, Ram};
use crate::hf::{self, Pending, RepoFile};
use crate::memory::MemoryReport;
use crate::paths::{Choice, Defaults, Kind, State};
use crate::server::Live;
use rune::TextEdit;

/// A name, and what turns an empty window into that state.
type Scene = (&'static str, fn(&mut AppState));

pub const ALL: &[Scene] = &[
    ("empty", empty),
    ("idle", idle),
    ("notice", notice),
    ("fetching", fetching),
    ("loading", loading),
    ("running", running),
    ("picker", picker),
    ("options", options),
    ("options-running", options_running),
    ("options-add", options_add),
    ("finding-drafter", finding_drafter),
    ("other-running", other_running),
    ("failed", failed),
    ("overflow", overflow),
    ("switch", switch),
    ("close", close),
    ("missing", missing),
    ("drop", drop_hover),
    ("remove", remove),
    ("find", find),
    ("download-loading", download_loading),
    ("versions", versions),
    ("versions-drafter", versions_drafter),
    ("versions-experts", versions_experts),
    ("versions-table", versions_table),
    ("idle-table", idle_table),
    ("versions-small-card", versions_small_card),
    ("idle-experts", idle_experts),
    ("running-experts", running_experts),
    ("comparing", comparing),
    ("options-engine", options_engine),
    ("versions-busy", versions_busy),
    ("settings", settings),
    ("settings-limit", settings_limit),
    ("options-own", options_own),
    ("cannot-start", cannot_start),
    ("downloading", downloading),
    ("download-stopped", download_stopped),
    ("download-done", download_done),
    ("download-error", download_error),
    ("download-close", download_close),
];

const MUSE: &str = "Muse-Glimmer-1.5-30B-Uncensored-IQ3_S";
const GEMMA: &str = "gemma-3-4b-it-Q4_K_M";
/// What other programs hold in every scene: 0.9 GB.
const OTHER_MIB: u64 = 922;
const ENGINE_MIB: u64 = 14089;
const FLYX: &str = "flyx-0.4.3";
const STARTED_UNIX: u64 = 1_798_000_000;

fn card(used_mib: u64) -> Gpu {
    Gpu { name: "NVIDIA GeForce RTX 4080 SUPER".into(), total_mib: 16380, used_mib, driver: "591.44".into() }
}

/// A PC with 32 GB of normal RAM.
fn ram(free_mib: u64) -> Ram {
    Ram { total_mib: 32_600, free_mib }
}

fn gigabytes(tenths: u64) -> u64 {
    tenths * 1024 * 1024 * 1024 / 10
}

fn models() -> Vec<ModelInfo> {
    vec![
        ModelInfo {
            own: Chosen::default(),
            name: MUSE.into(),
            file: "C:\\Models\\Muse-Glimmer-1.5-30B-Uncensored-IQ3_S.gguf".into(),
            size_bytes: gigabytes(125),
            memory_bytes: gigabytes(125),
            images: Some("mmproj-Muse-Glimmer-1.5-30B-f16.gguf".into()),
            images_bytes: 3671 << 20,
            drafter: Some("Muse-Glimmer-1.5-DFlash2-Q8_0.gguf".into()),
            found_images: Some("mmproj-Muse-Glimmer-1.5-30B-f16.gguf".into()),
            found_drafter: Some("Muse-Glimmer-1.5-DFlash2-Q8_0.gguf".into()),
            built_in_drafter: None,
            measured_tps: Some(40.0),
            last_tps: Some(56.0),
            taken_ram_mib: None,
            ram_beside_mib: None,
            experts: false,
            family: Some("llama".into()),
            measured_mib: Some((true, ENGINE_MIB)),
            engine: Choice::Auto,
            race: None,
            drafter_bytes: 1434 << 20,
            ctx: None,
            auto_ctx: Some(65536),
            max_ctx: Some(1 << 20),
            missing: false,
            repo: None,
            downloaded: true,
            extra_args: Vec::new(),
        },
        ModelInfo {
            own: Chosen::default(),
            name: GEMMA.into(),
            file: "C:\\Models\\gemma-3-4b-it-Q4_K_M.gguf".into(),
            size_bytes: gigabytes(25),
            memory_bytes: gigabytes(25),
            images: Some("mmproj-gemma-3-4b-it-f16.gguf".into()),
            images_bytes: 812 << 20,
            drafter: None,
            found_images: Some("mmproj-gemma-3-4b-it-f16.gguf".into()),
            found_drafter: None,
            built_in_drafter: None,
            measured_tps: None,
            last_tps: None,
            taken_ram_mib: None,
            ram_beside_mib: None,
            experts: false,
            family: Some("gemma".into()),
            measured_mib: None,
            engine: Choice::Auto,
            race: None,
            drafter_bytes: 0,
            ctx: None,
            auto_ctx: None,
            max_ctx: Some(131_072),
            missing: false,
            repo: None,
            downloaded: true,
            extra_args: Vec::new(),
        },
    ]
}

fn empty(s: &mut AppState) {
    s.loaded = true;
    s.gpu = Some(card(OTHER_MIB));
    s.prefs = Prefs {
        safety_mib: 512,
        models_dir: r"C:\Users\me\AppData\Local\ember\models".into(),
        auto_engines: [Kind::Llama, Kind::Flyx].into(),
        ..Prefs::default()
    };
    s.ram = ram(20 << 10);
    s.now_unix = STARTED_UNIX;
}

fn idle(s: &mut AppState) {
    empty(s);
    s.models = models();
    s.llama.name = Some("b13681".into());
    s.select(MUSE);
}

fn notice(s: &mut AppState) {
    idle(s);
    s.notice = Some("Stopped. 13.8 GB of GPU memory is free again.".into());
    // not old enough for the title bar: only the dot on the gear says it
    s.llama.update = Update::Ready(Newer { tag: "b13810".into(), due: false, unasked: false });
}

fn fetching(s: &mut AppState) {
    idle(s);
    s.llama.name = None;
    s.run = Run::Starting {
        model: MUSE.into(),
        step: Step::FetchingEngine,
        progress: Some((120 * 1024 * 1024, 300 * 1024 * 1024)),
        cancel: Cancel::default(),
        without_draft: false,
    };
}

fn loading(s: &mut AppState) {
    idle(s);
    s.run = Run::Starting {
        model: MUSE.into(),
        step: Step::LoadingModel,
        progress: None,
        cancel: Cancel::default(),
        without_draft: false,
    };
}

fn finding_drafter(s: &mut AppState) {
    idle(s);
    s.run = Run::Measuring {
        model: MUSE.into(),
        step: Step::TestingDrafter { at: 2, of: 4 },
        progress: None,
        cancel: Cancel::default(),
    };
}

fn engine() -> State {
    State {
        kind: Kind::Llama,
        born: None,
        pid: 4242,
        port: 9931,
        model: MUSE.into(),
        alias: MUSE.to_lowercase(),
        engine: "b13681".into(),
        ctx: 65536,
        label: "ctx 65536 kv f16 +draft".into(),
        drafter: true,
        vision: true,
        family: None,
        started_unix: STARTED_UNIX,
        log: "server.log".into(),
        own_mib: Some(ENGINE_MIB),
        report: Some(MemoryReport { model: 9465, context: 929, compute: 209, draft: Some(1990) }),
        host_mib: 0,
        chat_host_mib: 0,
        ram_mib: 0,
        shares_ram: false,
    }
}

fn running(s: &mut AppState) {
    idle(s);
    s.gpu = Some(card(OTHER_MIB + ENGINE_MIB));
    s.now_unix = STARTED_UNIX + 12 * 60 + 20;
    s.run = Run::Running {
        model: MUSE.into(),
        state: Box::new(engine()),
        live: Some(Live { ctx: 65536, used: 3120, decoded: 0, busy: false, host_mib: 0 }),
        tps: Some(40.3),
        overflow: Some(0),
    };
}

/// The list is open; the model picked in it never ran, so its forecast is an estimate.
fn picker(s: &mut AppState) {
    idle(s);
    s.select(GEMMA);
    s.picker.open();
}

fn options(s: &mut AppState) {
    idle(s);
    // as on a PC where nothing was measured from a terminal
    (s.models[0].auto_ctx, s.models[0].measured_mib, s.models[0].measured_tps) = (None, None, None);
    s.over = Over::Options;
}

fn options_running(s: &mut AppState) {
    running(s);
    s.over = Over::Options;
}

/// The model was downloaded without its companions.
fn options_add(s: &mut AppState) {
    options(s);
    let m = &mut s.models[0];
    m.repo = Some(MUSE_REPO.into());
    (m.images, m.found_images, m.drafter, m.found_drafter) = (None, None, None, None);
    let versions = hf::versions(&repo_files());
    s.apply(Msg::Listed { repo: MUSE_REPO.into(), found: Ok(versions) }, std::time::Instant::now());
}

fn other_running(s: &mut AppState) {
    running(s);
    s.select(GEMMA);
}

fn failed(s: &mut AppState) {
    idle(s);
    s.run = Run::Failed {
        model: MUSE.into(),
        error: "the engine exited while loading the model".into(),
        log: "\
srv    load_model: loading draft model 'Muse-Glimmer-1.5-DFlash2-Q8_0.gguf'
llama_model_load_from_file_impl: using device CUDA0 (NVIDIA GeForce RTX 4080 SUPER) - 1311 MiB free
ggml_backend_cuda_buffer_type_alloc_buffer: allocating 1990.05 MiB on device 0: cudaMalloc failed: out of memory
llama_model_load: error loading model: unable to allocate CUDA0 buffer
srv    load_model: failed to load draft model
main: exiting due to model loading error"
            .into(),
        had_draft: true,
    };
}

fn overflow(s: &mut AppState) {
    running(s);
    s.gpu = Some(card(16290));
    if let Run::Running { overflow, .. } = &mut s.run {
        *overflow = Some(614);
    }
}

fn switch(s: &mut AppState) {
    running(s);
    s.dialog = Some(Dialog::Switch { from: MUSE.into(), to: GEMMA.into() });
}

fn close(s: &mut AppState) {
    running(s);
    s.dialog = Some(Dialog::CloseWhileRunning);
}

fn missing(s: &mut AppState) {
    idle(s);
    if let Some(model) = s.models.iter_mut().find(|m| m.name == GEMMA) {
        model.missing = true;
    }
    s.select(GEMMA);
}

fn drop_hover(s: &mut AppState) {
    idle(s);
    s.over = Over::WindowWithFile;
}

fn remove(s: &mut AppState) {
    idle(s);
    s.select(GEMMA);
    s.dialog = Some(Dialog::Remove { model: GEMMA.into() });
}

const REPO: &str = "unsloth/gemma-3-12b-it-GGUF";
const MUSE_REPO: &str = "AtomicChat/Muse-Glimmer-1.5-30B-Uncensored-GGUF";

fn find(s: &mut AppState) {
    idle(s);
    s.page = Page::Add;
}

fn download_loading(s: &mut AppState) {
    find(s);
    s.link = TextEdit::new(format!("https://huggingface.co/{REPO}"));
    s.listing = Listing::Loading { repo: REPO.into(), file: None, engine: None };
}

/// The versions the design page shows.
fn gemma_files() -> Vec<RepoFile> {
    [
        ("gemma-3-12b-it-BF16.gguf", 219),
        ("gemma-3-12b-it-Q8_0.gguf", 116),
        ("gemma-3-12b-it-Q6_K.gguf", 90),
        ("gemma-3-12b-it-Q5_K_M.gguf", 79),
        ("gemma-3-12b-it-Q4_K_M.gguf", 68),
        ("gemma-3-12b-it-Q3_K_M.gguf", 56),
        ("mmproj-gemma-3-12b-it-F16.gguf", 8),
    ]
    .map(|(path, tenths)| RepoFile { path: path.into(), size: gigabytes(tenths), sha256: None })
    .into()
}

/// The test model's files as Hugging Face listed them on 2026-12-24.
fn repo_files() -> Vec<RepoFile> {
    [
        ("Muse-Glimmer-1.5-30B-Uncensored-Q8_0.gguf", 29_612_982_752),
        ("Muse-Glimmer-1.5-30B-Uncensored-Q6_K.gguf", 22_867_239_904),
        ("Muse-Glimmer-1.5-30B-Uncensored-Q4_K_M.gguf", 16_935_316_192),
        ("Muse-Glimmer-1.5-30B-Uncensored-IQ4_XS.gguf", 15_218_454_464),
        ("Muse-Glimmer-1.5-30B-Uncensored-Q3_K_M.gguf", 13_680_542_176),
        ("Muse-Glimmer-1.5-30B-Uncensored-IQ3_S.gguf", 12_524_102_336),
        ("Muse-Glimmer-1.5-30B-Uncensored-IQ3_XXS.gguf", 11_142_406_592),
        ("Muse-Glimmer-1.5-30B-Uncensored-IQ2_M.gguf", 9_845_178_816),
        ("mmproj-Muse-Glimmer-1.5-30B-Uncensored-F16.gguf", 3_849_174_048),
        ("dflash-Muse-Glimmer-1.5-30B-Q4_0.gguf", 1_573_620_736),
    ]
    .map(|(path, size)| RepoFile { path: path.into(), size, sha256: None })
    .into()
}

fn offer(s: &mut AppState, repo: &str, files: &[RepoFile]) {
    find(s);
    s.link = TextEdit::new(format!("https://huggingface.co/{repo}"));
    s.copied = true;
    let versions = hf::versions(files);
    let chosen = s.best_of(&versions).unwrap_or(0);
    let repo = repo.into();
    s.listing = Listing::Ready(Offer { repo, versions, chosen, images: true, drafter: true, all: false });
}

fn versions(s: &mut AppState) {
    offer(s, REPO, &gemma_files());
}

/// A model with a drafter, and with versions that are too big listed too.
fn versions_drafter(s: &mut AppState) {
    offer(s, MUSE_REPO, &repo_files());
    s.show_all_versions(true);
}

const EXPERTS: &str = "Qwen3.8-35B-A3B";

/// A model of experts: most of its versions are bigger than the card.
fn versions_experts(s: &mut AppState) {
    let files = [("Q8_0", 378), ("Q5_K_M", 253), ("Q4_K_M", 217), ("Q3_K_M", 177), ("Q2_K", 138), ("IQ2_M", 126)].map(
        |(label, tenths)| RepoFile {
            path: format!("{EXPERTS}-{label}.gguf"),
            size: tenths * 100_000_000,
            sha256: None,
        },
    );
    offer(s, "empero-ai/Qwen3.8-35B-A3B-Distill-GGUF", &files);
    if let Listing::Ready(offer) = &mut s.listing {
        offer.versions.iter_mut().for_each(|v| v.experts = true);
    }
    let Listing::Ready(offer) = &s.listing else { return };
    let index = offer.versions.iter().position(|v| v.label == "Q4_K_M").unwrap_or(0);
    s.choose_version(index);
}

/// The real sizes of a Qwen4 model: about 11 GB of each version is a table that stays on the disk.
fn versions_table(s: &mut AppState) {
    const NAME: &str = "Qwen4-35B-A3B-Uncensored";
    let sizes = [
        ("AD-Q6_K", 32_380, 21_760),
        ("AD-Q5_K_M", 28_290, 15_360),
        ("AD-Q4_K_M", 24_500, 14_080),
        ("AD-IQ4_XS", 22_630, 12_800),
        ("AD-IQ3_S", 19_570, 11_520),
        ("AD-IQ2_XS", 12_710, 11_520),
        ("AD-IQ2_XXS", 11_620, 11_520),
    ];
    let part = |label: &str, number: u8, megabytes: u64| RepoFile {
        path: format!("{NAME}-{label}-0000{number}-of-00002.gguf"),
        size: megabytes * 1_000_000,
        sha256: None,
    };
    let files: Vec<RepoFile> =
        sizes.iter().flat_map(|(label, model, table)| [part(label, 1, *model), part(label, 2, *table)]).collect();
    offer(s, "AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF", &files);
    if let Listing::Ready(offer) = &mut s.listing {
        for version in &mut offer.versions {
            version.experts = true;
            version.table = version.files[1].size;
        }
    }
    let Listing::Ready(offer) = &s.listing else { return };
    s.choose_version(s.best_of(&offer.versions).unwrap_or(0));
}

/// The same on a card of 8 GB, with a version chosen that needs more free RAM than there is.
fn versions_small_card(s: &mut AppState) {
    versions_table(s);
    s.gpu = Some(Gpu { name: "NVIDIA GeForce RTX 4060 Ti".into(), total_mib: 8188, ..card(OTHER_MIB) });
    s.ram = ram(16_000);
    s.show_all_versions(true);
    let Listing::Ready(offer) = &s.listing else { return };
    let index = offer.versions.iter().position(|v| v.label == "IQ3_S").unwrap_or(0);
    s.choose_version(index);
}

fn settings(s: &mut AppState) {
    idle(s);
    s.show_page(Page::Settings);
}

/// Every setting changed, and newer engines found.
fn settings_limit(s: &mut AppState) {
    settings(s);
    s.prefs.vram_cap_mib = Some(8 << 10);
    s.prefs.safety_mib = 1024;
    s.prefs.auto_update = true;
    s.prefs.auto_engines = [Kind::Llama].into();
    s.prefs.defaults = Defaults { ctx: Some(32_768), images: false, drafter: true, engine: Choice::Auto };
    s.update = Update::Newest;
    s.flyx.name = Some(FLYX.into());
    s.flyx.update = Update::Ready(Newer { tag: "v0.4.4".into(), due: true, unasked: false });
    s.llama.update = Update::Fetching { to: Newer { tag: "b13810".into(), due: true, unasked: false }, percent: 42 };
}

/// A model with a context and a drafter setting of its own.
fn options_own(s: &mut AppState) {
    options(s);
    let model = &mut s.models[0];
    (model.ctx, model.own.ctx) = (Some(32_768), true);
    (model.drafter, model.own.drafter) = (None, true);
}

fn comparing(s: &mut AppState) {
    idle_experts(s);
    s.run = Run::Starting {
        model: s.selected().unwrap_or_default().into(),
        step: Step::ComparingEngines { at: 2, of: 2 },
        progress: None,
        cancel: Cancel::default(),
        without_draft: false,
    };
}

/// The engines were compared with this model, and FLYX won.
fn options_engine(s: &mut AppState) {
    idle_experts(s);
    s.over = Over::Options;
}

/// A limit that the selected model does not fit in, with little RAM left.
fn cannot_start(s: &mut AppState) {
    idle(s);
    s.prefs.vram_cap_mib = Some(6 << 10);
    s.ram = ram(7_000);
}

/// Puts a model of experts, bigger than the card, in the place of the second model and picks it.
fn hold_experts(s: &mut AppState) -> String {
    let name = format!("{EXPERTS}-Q4_K_M");
    s.models[1] = ModelInfo {
        name: name.clone(),
        size_bytes: 21_713_462_944,
        memory_bytes: 21_713_462_944,
        images: None,
        images_bytes: 0,
        found_images: None,
        experts: true,
        family: Some("qwen".into()),
        race: Some((Kind::Flyx, "FLYX (97 tok/s, llama.cpp 39)".into())),
        built_in_drafter: Some(true),
        taken_ram_mib: Some(13_300),
        ram_beside_mib: None,
        ..s.models[1].clone()
    };
    s.flyx.name = Some(FLYX.into());
    s.select(&name);
    name
}

/// A Qwen4 model that the card holds, but for its word table: `AD-IQ2_XXS` on a PC with 64 GB, which runs it on FLYX.
fn idle_table(s: &mut AppState) {
    idle(s);
    hold_experts(s);
    let name = "Qwen4-35B-A3B-Uncensored-AD-IQ2_XXS";
    let model = &mut s.models[1];
    model.name = name.into();
    (model.size_bytes, model.memory_bytes) = ((22_067 << 20), (11_080 << 20));
    model.images = Some("mmproj-Qwen4-35B-A3B-F16.gguf".into());
    model.images_bytes = 861 << 20;
    model.race = Some((Kind::Flyx, "FLYX (151 tok/s, llama.cpp 58)".into()));
    model.last_tps = Some(151.0);
    model.taken_ram_mib = None;
    s.ram = Ram { total_mib: 65_229, free_mib: 57_139 };
    s.select(name);
}

fn idle_experts(s: &mut AppState) {
    idle(s);
    hold_experts(s);
}

fn running_experts(s: &mut AppState) {
    running(s);
    let name = hold_experts(s);
    s.ram = ram(6_900);
    if let Run::Running { model, state, .. } = &mut s.run {
        model.clone_from(&name);
        state.model = name;
        (state.kind, state.engine) = (Kind::Flyx, FLYX.into());
        state.ram_mib = 13_300;
        state.shares_ram = true;
        state.report = None;
    }
}

/// Other programs hold 2.5 GB, and the chosen version fits only without its drafter.
fn versions_busy(s: &mut AppState) {
    offer(s, MUSE_REPO, &repo_files());
    s.gpu = Some(card(2590));
    if let Listing::Ready(offer) = &s.listing
        && let Some(index) = offer.versions.iter().position(|v| v.label == "Q3_K_M")
    {
        s.choose_version(index);
    }
}

/// Pressing Download leads back to the first page.
fn transfer(s: &mut AppState, phase: Phase) {
    versions(s);
    if let Listing::Ready(offer) = &s.listing
        && let Some(version) = offer.version()
    {
        let what = Pending { repo: REPO.into(), version: version.clone() };
        let done = if matches!(phase, Phase::Done(_)) { what.total() } else { gigabytes(38) };
        s.transfer = Some(Transfer::new(what, phase, done));
    }
    s.show_page(Page::Home);
}

fn downloading(s: &mut AppState) {
    transfer(s, Phase::Active(Cancel::default()));
    if let Some(transfer) = &mut s.transfer {
        transfer.speed = Some(48_300_000);
    }
}

fn download_stopped(s: &mut AppState) {
    transfer(s, Phase::Stopped { error: None });
}

fn download_done(s: &mut AppState) {
    transfer(s, Phase::Done(GEMMA.into()));
}

fn download_error(s: &mut AppState) {
    download_loading(s);
    s.link = TextEdit::new("openai-community/gpt2");
    s.listing = Listing::Failed(
        "openai-community/gpt2 has no GGUF model files. Look for a repository of the same model with GGUF in its name."
            .into(),
    );
}

fn download_close(s: &mut AppState) {
    downloading(s);
    s.dialog = Some(Dialog::CloseWhileDownloading);
}
