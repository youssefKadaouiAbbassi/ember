//! The settings page, and what a model follows.

use super::*;

#[test]
fn a_model_follows_the_defaults_until_it_has_a_choice_of_its_own() {
    let home = TempHome::new("defaults");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    RealCore.add(&file).unwrap();
    let shown = || RealCore.snapshot().unwrap().models.remove(0);
    let started = || crate::models::resolve(&mut crate::paths::Config::load().unwrap(), None).unwrap();
    assert!(shown().drafter.is_some() && started().draft.is_some());

    let defaults = Defaults { ctx: Some(4096), images: true, drafter: false, engine: Choice::Llama };
    let prefs = Prefs {
        defaults,
        vram_cap_mib: Some(8192),
        safety_mib: 1024,
        auto_engines: [Kind::Flyx].into(),
        ..Prefs::default()
    };
    RealCore.set_prefs(&prefs).unwrap();
    let prefs = RealCore.snapshot().unwrap().prefs;
    assert_eq!((prefs.vram_cap_mib, prefs.safety_mib, prefs.auto_update), (Some(8192), 1024, false));
    assert_eq!(prefs.auto_engines, [Kind::Flyx].into());
    assert_eq!((shown().ctx, shown().own.ctx, shown().drafter, shown().own.drafter), (Some(4096), false, None, false));
    assert_eq!((started().ctx, started().draft), (Some(4096), None));

    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(Some(true))).unwrap();
    RealCore.choose("Muse-Glimmer-Q4", Own::Context(Some(AUTO_CTX))).unwrap();
    assert!(shown().drafter.is_some() && shown().own.drafter && started().draft.is_some());
    assert_eq!((shown().ctx, shown().own.ctx, started().ctx), (None, true, None));

    // added again, as after a second download: what was chosen stays
    RealCore.add(&file).unwrap();
    assert!(shown().own.ctx && shown().own.drafter);
    RealCore.choose("Muse-Glimmer-Q4", Own::Context(None)).unwrap();
    assert_eq!((shown().ctx, shown().own.ctx), (Some(4096), false));
}

#[test]
fn a_start_that_names_the_drafter_uses_it_although_it_is_off() {
    let home = TempHome::new("named");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    RealCore.add(&file).unwrap();
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(Some(false))).unwrap();
    let off = || crate::models::resolve(&mut crate::paths::Config::load().unwrap(), None).unwrap();
    let plain = crate::run::StartRequest::default();
    assert!(plain.with_what_it_names(off()).draft.is_none());
    let named = crate::run::StartRequest { spec: Some(Spec::Draft), ..plain };
    assert!(named.with_what_it_names(off()).draft.is_some());
}

/// `ember add model.gguf --draft file`, which the start with `--spec draft` recommends.
#[test]
fn a_drafter_that_is_asked_for_is_switched_on() {
    let home = TempHome::new("asked-for");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    let drafter = home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    RealCore.add(&file).unwrap();
    let add = |drafter: Option<PathBuf>| {
        let mut cfg = crate::paths::Config::load().unwrap();
        crate::models::add(&mut cfg, &file, None, None, drafter, None).unwrap().drafter
    };
    assert_eq!(add(Some(drafter.clone())), None, "the default does it");
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(Some(false))).unwrap();
    assert_eq!(add(None), Some(false));
    assert_eq!(add(Some(drafter.clone())), Some(true));
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(None)).unwrap();
    let defaults = Defaults { drafter: false, ..Defaults::default() };
    RealCore.set_prefs(&Prefs { defaults, ..Prefs::default() }).unwrap();
    assert_eq!(add(Some(drafter)), Some(true), "the default is off");
}

#[test]
fn what_was_switched_off_before_there_were_defaults_stays_off() {
    let home = TempHome::new("old-config");
    let file = home.model("models", "Muse-Glimmer-Q4.gguf");
    home.model("models", "dflash-Muse-Glimmer-Q4_0.gguf");
    home.model("models", "mmproj-Muse-Glimmer-F16.gguf");
    RealCore.add(&file).unwrap();
    // as ember up to 0.2.0-alpha.15 wrote it, with the drafter off
    let path = crate::paths::config_file();
    let mut old: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("settled");
    old["models"][0]["draft"] = serde_json::Value::Null;
    std::fs::write(&path, old.to_string()).unwrap();
    crate::models::settle_old().unwrap();
    let m = RealCore.snapshot().unwrap().models.remove(0);
    assert_eq!((m.drafter, m.own.drafter), (None, true));
    assert!(m.images.is_some() && !m.own.images);
    // once only: a later choice is not undone
    RealCore.choose("Muse-Glimmer-Q4", Own::Drafter(None)).unwrap();
    crate::models::settle_old().unwrap();
    assert!(RealCore.snapshot().unwrap().models[0].drafter.is_some());
}

#[test]
fn the_settings_page_changes_what_counts_for_all_models() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.click("page:settings");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Defaults for all models");
    assert_shows(&rt, env!("CARGO_PKG_VERSION"));
    rt.click("default-drafter");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if !p.defaults.drafter && p.defaults.images));
    rt.click("auto:ember");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.auto_update && p.auto_engines.is_empty()));
    rt.click("auto:llama-server");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.auto_engines == [Kind::Llama].into()));
    rt.frame(1.0 / 60.0);
    rt.click("auto:llama-server");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.auto_update && p.auto_engines.is_empty()));
    rt.click("default-ctx:2");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.defaults.ctx == Some(32_768)));
    rt.click("default-ctx:0");
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.defaults.ctx.is_none()));
    // while the slider moves nothing is written
    rt.state.change_prefs(|p| p.vram_cap_mib = Some(8192), false);
    assert!(jobs.is_empty());
    rt.state.change_prefs(|p| p.vram_cap_mib = Some(8192), true);
    assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.vram_cap_mib == Some(8192)));
    rt.state.prefs.models_dir = std::env::temp_dir();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    rt.click("open-models");
    assert_eq!(rt.take_path_requests().len(), 1);
    rt.click("update-engine:llama-server");
    rt.click("check-update");
    assert!(matches!(&jobs.take()[..], [Job::LookForEngine(Kind::Llama), Job::LookForUpdate]));
}

/// The owner on 2026-12-30: "The engine part still shows update even tho it was just updated".
#[test]
fn an_engine_update_is_offered_only_while_there_is_a_newer_one() {
    let (mut s, jobs, now) = app();
    s.llama.name = Some("b1-cuda".into());
    let mut rt = window(s);
    let show = |rt: &mut Runtime<AppState>, page, msg| {
        rt.state.show_page(page);
        rt.state.apply(msg, now);
        rt.invalidate();
        rt.frame(1.0 / 60.0);
    };
    let newer = |due| Msg::EngineLooked(Kind::Llama, Ok(Some(Newer { tag: "b2".into(), due, unasked: false })));
    // most days there is a newer build: only the settings say so, until the one in use is old
    show(&mut rt, Page::Home, newer(false));
    assert!(rt.find("update-engine").is_none());
    show(&mut rt, Page::Settings, newer(false));
    assert_shows(&rt, "Update to b2");
    show(&mut rt, Page::Home, newer(true));
    rt.click("update-engine");
    assert!(matches!(&jobs.take()[..], [Job::UpdateEngine { kind: Kind::Llama, unasked: false }]));
    rt.state.update_engine(Kind::Llama);
    assert!(jobs.is_empty(), "once is enough");
    show(&mut rt, Page::Home, Msg::FetchingEngine(Kind::Llama, Event::Progress { done: 1, total: 2 }));
    assert_shows(&rt, "Updating llama.cpp, 50%");
    // a look that ends meanwhile changes nothing
    show(&mut rt, Page::Settings, newer(true));
    assert_shows(&rt, "Updating, 50%");
    show(&mut rt, Page::Settings, Msg::EngineUpdated(Kind::Llama, Err("offline".into())));
    assert_shows(&rt, "Update to b2");
    rt.state.llama.name = Some("b2-cuda".into());
    show(&mut rt, Page::Settings, Msg::EngineUpdated(Kind::Llama, Ok("b2-cuda".into())));
    assert_shows(&rt, "b2, the newest");
    assert_shows(&rt, "Check for updates");
}

#[test]
fn ember_looks_for_updates_every_few_hours_but_not_while_it_updates_itself() {
    let (mut s, jobs, now) = app();
    let hours = |n| Some(now + Duration::from_hours(n));
    assert!(look_due(None, now) && !look_due(Some(now), hours(5).unwrap()));
    assert!(look_due(Some(now), hours(6).unwrap()));
    s.look_for_updates();
    assert!(matches!(
        &jobs.take()[..],
        [Job::LookForUpdate, Job::LookForEngine(Kind::Llama), Job::LookForEngine(Kind::Flyx)]
    ));
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    jobs.take();
    s.look_for_updates();
    assert!(matches!(&jobs.take()[..], [Job::LookForEngine(_), Job::LookForEngine(_)]));
}

#[test]
fn only_a_look_that_was_asked_for_says_that_there_is_nothing_newer() {
    let (mut s, _, now) = app();
    s.apply(Msg::Looked(Err("offline".into())), now);
    s.apply(Msg::Looked(Ok(None)), now);
    assert_eq!(s.notice, None, "ember looked by itself");
    s.press_look_for_update();
    s.apply(Msg::Looked(Ok(None)), now);
    assert_eq!(s.notice.as_deref(), Some("ember is up to date."));
}

#[test]
fn a_model_with_no_room_cannot_be_started_and_the_window_says_why() {
    let (mut s, jobs, _) = app();
    let mut rt = window({
        // plenty of normal RAM, which an ordinary model cannot make use of
        s.ram.free_mib = 64_000;
        s.prefs.vram_cap_mib = Some(4 << 10);
        s
    });
    assert_shows(&rt, "Cannot start");
    assert!(is_disabled(&rt, "start:A"));
    rt.click("start:A");
    assert_eq!(jobs.starts(), Vec::<String>::new());
    assert_shows(&rt, "more than it may take");
    // also while another one runs, which is no reason for a grey button
    running(&mut rt.state, "B", Instant::now());
    rt.state.select("A");
    rt.state.prefs.vram_cap_mib = Some(4 << 10);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(is_disabled(&rt, "start:A"));
    assert_shows(&rt, "Cannot start");
    rt.state.run = Run::Idle;
    rt.state.gpu = Some(card(1057));
    // without the limit there is room
    rt.state.prefs.vram_cap_mib = None;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(!is_disabled(&rt, "start:A"));
}

/// The owner on 2026-12-30: "I can still start even when I don't have enough vram".
#[test]
fn a_chosen_context_that_needs_more_than_is_free_cannot_be_started() {
    let (mut s, _, _) = app();
    let m = |ctx| ModelInfo { ctx, measured_mib: None, auto_ctx: None, ..info("A") };
    s.taken = vec![Taken { model: "A".into(), drafter: true, ctx: 65_536, mib: 14_800, context_mib: 1_000 }];
    assert_eq!(s.cannot_start(&m(Some(32_768))), None);
    let why = s.cannot_start(&m(Some(262_144))).unwrap();
    assert!(why.contains("256K and the drafter do not fit") && why.contains("GB are missing"), "{why}");
    // what its own engine arguments make of it is not for ember to say
    assert_eq!(s.cannot_start(&ModelInfo { extra_args: vec!["--no-mmap".into()], ..m(Some(262_144)) }), None);
    // Auto gives way by itself, so nothing is said to be missing
    s.gpu = Some(card(2_500));
    s.taken[0].mib = 15_000;
    assert_eq!(s.cannot_start(&m(None)), None);
    let free = s.card_free_mib().unwrap();
    assert!(s.forecast(&m(None)).unwrap().mib < free);
}

#[test]
fn a_drafter_inside_a_model_has_its_switch_too() {
    let (mut s, jobs, _) = app();
    (s.models[0].drafter, s.models[0].found_drafter) = (None, None);
    s.models[0].built_in_drafter = Some(true);
    s.toggle_options();
    let mut rt = window(s);
    assert_shows(&rt, "Makes answers faster, comes inside this model");
    rt.click("drafter");
    assert!(matches!(&jobs.take()[..], [Job::Choose { own: Own::Drafter(Some(false)), .. }]));
}

#[test]
fn a_download_starts_from_the_defaults() {
    let (mut s, _, now) = app();
    s.prefs.defaults = Defaults { ctx: None, images: false, drafter: false, engine: Choice::Auto };
    s.show_page(Page::Add);
    s.link = rune::TextEdit::new(REPO);
    s.look_up();
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    let Listing::Ready(offer) = &s.listing else { panic!("versions are listed") };
    assert!(!offer.images && !offer.drafter);
    s.choose_version(2);
    let Listing::Ready(offer) = &s.listing else { panic!("versions are listed") };
    assert!(!offer.drafter, "it fits, and drafters are off");
}

#[test]
fn a_running_model_is_not_stopped_for_a_start_that_would_be_refused() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.ram.free_mib = 2_000;
    s.prefs.vram_cap_mib = Some(4 << 10);
    s.press_restart();
    assert!(jobs.is_empty() && matches!(s.run, Run::Running { .. }));
    let why = s.notice.unwrap();
    assert!(why.contains("keeps running") && why.contains("and your GPU has 4.0 GB for it"), "{why}");
}

#[test]
fn a_context_that_is_the_most_a_model_can_have_is_among_those_offered() {
    let mut m = info("A");
    m.max_ctx = Some(40_960);
    assert_eq!(AppState::contexts(&m), [8192, 16_384, 32_768, 40_960]);
    m.max_ctx = Some(1 << 20);
    assert_eq!(AppState::contexts(&m).last(), Some(&262_144));
}

/// FLYX runs on NVIDIA cards only, so not on a Mac.
#[cfg(all(target_arch = "x86_64", not(target_os = "macos")))]
mod second_engine {
    use super::*;

    fn with_driver(driver: &str) -> Gpu {
        Gpu { driver: driver.into(), ..card(1057) }
    }

    #[test]
    fn the_engine_is_chosen_for_all_models_and_for_one() {
        let (mut s, jobs, _) = app();
        s.gpu = Some(with_driver("591.44"));
        s.show_page(Page::Settings);
        let mut rt = window(s);
        rt.click("default-engine:2");
        assert!(matches!(&jobs.take()[..], [Job::SetPrefs(p)] if p.defaults.engine == Choice::Flyx));
        rt.state.show_page(Page::Home);
        rt.state.over = Over::Options;
        rt.state.models[0].race = Some((Kind::Flyx, "FLYX, 97 tok/s".into()));
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        rt.click("engine:1");
        assert!(matches!(&jobs.take()[..], [Job::Choose { own: Own::Engine(Some(Choice::Llama)), .. }]));
        assert_shows(&rt, "Auto uses FLYX, 97 tok/s.");
        rt.click("compare-again");
        assert!(matches!(&jobs.take()[..], [Job::CompareAgain(model)] if model == "A"));
    }

    #[test]
    fn a_pc_that_cannot_run_flyx_shows_no_choice() {
        let (mut s, _, _) = app();
        s.gpu = Some(with_driver("572.16"));
        s.show_page(Page::Settings);
        let rt = window(s);
        assert!(rt.find("default-engine:0").is_none() && rt.find("update-engine:flyx").is_none());
    }

    /// The owner on 2026-12-30: "I don't see a place to update flix".
    #[test]
    fn a_newer_flyx_is_offered_by_itself_and_in_the_settings() {
        let (mut s, jobs, now) = app();
        s.gpu = Some(with_driver("591.44"));
        s.flyx.name = Some("flyx-0.4.3".into());
        let found = Some(Newer { tag: "v0.4.4".into(), due: true, unasked: false });
        s.apply(Msg::EngineLooked(Kind::Flyx, Ok(found)), now);
        let mut rt = window(s);
        assert_shows(&rt, "Update FLYX");
        rt.state.show_page(Page::Settings);
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        assert_shows(&rt, "0.4.3");
        rt.click("update-engine:flyx");
        assert!(matches!(&jobs.take()[..], [Job::UpdateEngine { kind: Kind::Flyx, unasked: false }]));
        rt.state.apply(Msg::EngineUpdated(Kind::Flyx, Ok("flyx-0.4.4".into())), now);
        assert_eq!(rt.state.notice.as_deref(), Some("Updated to FLYX 0.4.4."));
        assert_eq!(rt.state.llama.update, Update::Unknown);
    }

    #[test]
    fn the_shown_engine_is_the_one_the_model_runs_on() {
        let (mut s, _, _) = app();
        s.gpu = Some(with_driver("591.44"));
        s.flyx.name = Some("flyx-0.4.3".into());
        assert_eq!(s.shown_engine(), Some((Kind::Llama, "b13681")));
        s.models[0].race = Some((Kind::Flyx, String::new()));
        assert_eq!(s.shown_engine(), Some((Kind::Flyx, "flyx-0.4.3")));
        s.models[0].engine = Choice::Llama;
        assert_eq!(s.shown_engine(), Some((Kind::Llama, "b13681")));
    }
}

#[test]
fn a_model_is_not_called_too_big_while_another_one_loads() {
    let (mut s, _, _) = app();
    s.press_start("B", false);
    s.select("A");
    // what B has taken so far looks like another program's
    if let Some(gpu) = &mut s.gpu {
        gpu.used_mib = gpu.total_mib - 500;
    }
    let mut rt = window(s);
    assert!(!texts(&rt).iter().any(|t| t.contains("Cannot start")));
    assert_shows(&rt, "Only one model runs at a time");
    rt.state.run = Run::Idle;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Cannot start");
}

#[test]
fn a_comparison_can_be_skipped_and_the_start_goes_on() {
    let (mut s, jobs, now) = app();
    s.press_start("A", false);
    let Some(Job::Start { cancel, .. }) = jobs.take().pop() else { panic!("no start") };
    s.skip_comparison();
    assert!(!cancel.is_cancelled(), "nothing is compared yet");
    s.apply(Msg::Event(Event::Step(Step::ComparingEngines { at: 2, of: 2 })), now);
    assert_eq!(s.shown_engine().map(|(kind, _)| kind), Some(Kind::Llama), "the one being timed");
    s.apply(Msg::Event(Event::Step(Step::ComparingEngines { at: 1, of: 2 })), now);
    assert_eq!(s.shown_engine().map(|(kind, _)| kind), Some(Kind::Flyx));
    let mut rt = window(s);
    assert_shows(&rt, "In use");
    rt.click("skip-comparison");
    assert!(cancel.take_skip() && !cancel.is_cancelled());
    assert!(matches!(rt.state.run, Run::Starting { .. }));
}

#[test]
fn normal_ram_has_the_same_bar_as_the_card_for_every_model() {
    let shows = |rt: &Runtime<AppState>, key: &str| rt.find(key).is_some();
    let show = |name| window(scene(name).0);
    let mut rt = show("idle-experts");
    assert!(shows(&rt, "ram:forecast"));
    assert_shows(&rt, "Qwen3.8-35B-A3B would leave");
    let experts = rt.state.selected().unwrap().to_string();
    assert_eq!(rt.state.next_forecast().map(|f| f.ram_mib), Some(13_300), "what it took on FLYX before");
    rt.state.models[1].taken_ram_mib = None;
    let first = rt.state.next_forecast().unwrap();
    assert!(first.ram_estimate && first.ram_mib < 13_300, "only the least is known before it ran");
    rt.click(&format!("start:{experts}"));
    assert!(shows(&rt, "ram-strip") && !shows(&rt, "ram:forecast"), "it stays while the model is loaded");

    let mut rt = show("idle-experts");
    rt.state.ram.free_mib = 6_000;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Cannot start");
    assert!(shows(&rt, "ram:forecast"), "it says that normal RAM is missing, so it shows it");

    let rt = show("running-experts");
    let share = rect(&rt, "ram:model")[2] / rect(&rt, "ram-strip")[2];
    assert!((share - 13_300.0 / 32_600.0).abs() < 0.01, "{share}");

    // the owner on 2026-12-31: "still don't see ram usage when i choose the ram model", "we need to have harmonized stuff"
    let mut rt = show("idle");
    let (card, ram) = (rect(&rt, "strip"), rect(&rt, "ram-strip"));
    assert_eq!((card[0], card[2], card[3]), (ram[0], ram[2], ram[3]), "one look for both");
    let planned = |rt: &Runtime<AppState>| rt.state.ram_strip().map(|ram| (ram.planned, ram.estimate));
    let chosen = rt.state.models.iter().position(|m| Some(m.name.as_str()) == rt.state.selected()).unwrap();
    assert_eq!(planned(&rt), Some((3671, true)), "the image projector is kept in normal RAM");
    assert!(shows(&rt, "ram:forecast"));
    rt.state.models[chosen].ram_beside_mib = Some(900);
    assert_eq!(planned(&rt), Some((900, false)), "what the engine really took counts");
    rt.state.models[chosen].ram_beside_mib = Some(0);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(!shows(&rt, "ram:forecast"));
    assert_shows(&rt, "fits on the GPU");
    let mut rt = show("running");
    assert!(shows(&rt, "ram-strip"));
    let Run::Running { state, .. } = &rt.state.run else { panic!("it runs") };
    let running = state.model.clone();
    rt.state.models = scene("idle-experts").0.models;
    rt.state.select(&experts);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert_ne!(running, experts);
    assert_shows(&rt, "This one uses about 13.0 GB of normal RAM.");
    rt.state.ram = Ram::default();
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(!shows(&rt, "ram-strip"), "a Mac has one memory for both");
}

/// The owner on 2026-12-31, of `AD-IQ2_XXS` with "0.8 GB" of RAM: "this is wrong this model takes a lot of ram to work".
#[test]
#[cfg(all(target_arch = "x86_64", not(target_os = "macos")))]
fn what_flyx_keeps_in_normal_ram_is_counted_though_the_card_holds_the_model() {
    let (mut s, _) = scene("idle-table");
    let planned = |s: &AppState| s.ram_strip().map(|ram| (ram.planned, ram.estimate)).unwrap();
    // a second copy of the experts; the word table too, but not on Windows
    let (copies, images) = (1024 + 11_080 - 2200, 861);
    let all = copies + if cfg!(windows) { 0 } else { 22_067 - 11_080 };
    assert_eq!(planned(&s), (all, true));
    s.models[1].race = None;
    assert_eq!(planned(&s).0, all, "not compared yet: FLYX is the faster one with such a model");
    s.models[1].engine = Choice::Llama;
    assert_eq!(planned(&s).0, images, "llama.cpp keeps only the images' part there");
    s.models[1].engine = Choice::Flyx;
    s.models[1].ram_beside_mib = Some(12_400);
    assert_eq!(planned(&s), (12_400, false), "what it really took");
    s.ram.free_mib = 14_000;
    assert_eq!(planned(&s), (copies, true), "there is no room for that now");
    s.ram.free_mib = 9_000;
    assert_eq!(planned(&s), (1024, true), "nor for the copies");
}

/// The owner on 2026-12-31: "the llama cpp version packaged in our thing is always outdated, we want our thing to always
/// ship latest".
#[test]
fn both_engines_are_kept_at_the_newest_build_unless_that_is_switched_off() {
    let _home = TempHome::new("newest");
    let auto = || RealCore.snapshot().unwrap().prefs.auto_engines;
    let both = [Kind::Llama, Kind::Flyx].into();
    assert_eq!(auto(), both);
    // alpha.22 and alpha.23 wrote that nobody had asked for it
    let old = r#"{ "auto_update": false, "auto_engines": [] }"#;
    std::fs::write(crate::paths::home().join("config.json"), old).unwrap();
    assert_eq!(auto(), both);
    let prefs = RealCore.snapshot().unwrap().prefs;
    RealCore.set_prefs(&Prefs { auto_engines: [Kind::Flyx].into(), ..prefs }).unwrap();
    assert_eq!(auto(), [Kind::Flyx].into(), "somebody switched it off");
}
