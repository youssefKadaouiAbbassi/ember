//! The views, drawn headless.

use super::*;

#[test]
fn the_title_bar_leaves_room_for_the_buttons_of_the_window() {
    let (mut s, _, now) = app();
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0-alpha.10")))), now);
    // the smallest window, where it is tightest
    let mut rt = window_of(s, MIN_SIZE);
    let at = |rt: &Runtime<AppState>, key| rt.find(key).unwrap().0;
    let (add, name) = (at(&rt, "page:add"), at(&rt, "name"));
    let buttons = 3.0 * rune::Titlebar::CAPTION_BUTTON_WIDTH;
    rt.set_chrome_insets(rune::ChromeInsets::new(0.0, buttons, 48.0));
    rt.invalidate();
    for t in 1..120 {
        rt.frame(f64::from(t) / 60.0);
    }
    assert!((add - at(&rt, "page:add") - buttons).abs() < 1.0);
    assert!((name - at(&rt, "name")).abs() < 1.0, "the name stays in the middle");
    assert!(at(&rt, "update") + 90.0 < at(&rt, "name"), "the update button does not reach the name");
}

#[test]
fn the_context_is_set_in_the_options_and_moves_the_forecast() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::Stopped(stopped()), now);
    assert_eq!(
        s.next_forecast(),
        Some(Forecast {
            mib: 14089,
            estimate: false,
            grows: false,
            ram_mib: 0,
            ram_estimate: false,
            shares_ram: false
        })
    );
    jobs.take();
    let mut rt = window(s);
    rt.click("options");
    rt.frame(1.0 / 60.0);
    // Auto, 8K, 16K, 32K, 64K, 128K: as far as this model goes
    assert!(rt.find("ctx:5").is_some() && rt.find("ctx:6").is_none());
    rt.click("ctx:5");
    assert!(matches!(&jobs.take()[..], [Job::Choose { model, own: Own::Context(Some(131_072)) }] if model == "A"));
    rt.click("ctx:0");
    assert!(matches!(&jobs.take()[..], [Job::Choose { own: Own::Context(Some(AUTO_CTX)), .. }]));
    // twice the context: its 929 MiB once more
    rt.state.models[0].ctx = Some(131_072);
    assert_eq!(
        rt.state.next_forecast(),
        Some(Forecast {
            mib: 14089 + 929,
            estimate: true,
            grows: false,
            ram_mib: 0,
            ram_estimate: false,
            shares_ram: false
        })
    );
    // never measured: Auto fills what is left, and says so until it has run
    let mut fresh = info("C");
    fresh.auto_ctx = None;
    assert!(rt.state.forecast(&fresh).unwrap().grows);
    fresh.ctx = Some(8192);
    assert!(!rt.state.forecast(&fresh).unwrap().grows);
    running(&mut rt.state, "A", now);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Changes count from the next start.");
}

#[test]
fn a_newer_ember_is_offered_and_installs_only_when_pressed() {
    let (s, jobs, now) = app();
    let mut rt = window(s);
    assert!(rt.find("update").is_none());
    rt.state.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(jobs.is_empty());
    rt.click("update");
    assert!(matches!(&jobs.take()[..], [Job::Update(to)] if to.version == "9.0.0"));
    rt.state.press_update();
    assert!(jobs.is_empty(), "once is enough");
    rt.state.apply(Msg::Updating(Event::Progress { done: 43, total: 100 }), now);
    rt.invalidate();
    rt.frame(2.0 / 60.0);
    assert_shows(&rt, "Updating, 43%");
    assert_eq!(rt.state.apply(Msg::UpdateStarted(Ok(())), now), Next::Quit);
}

/// The owner on 2026-12-30: "there should be an auto update button".
#[test]
fn with_automatic_updates_a_newer_ember_installs_itself_when_nobody_is_disturbed() {
    let found = |version: &str| Msg::Looked(Ok(Some(Release::sample(version))));
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.prefs.auto_update = true;
    s.apply(found("9.0.0"), now);
    assert!(jobs.is_empty(), "a model is in use");
    s.run = Run::Idle;
    s.show_page(Page::Add);
    s.apply(Msg::Looked(Err("offline".into())), now);
    assert!(jobs.is_empty(), "a model is being chosen");
    s.show_page(Page::Home);
    s.picker.open();
    s.apply(Msg::Looked(Err("offline".into())), now);
    assert!(jobs.is_empty(), "the list of models is open");
    s.picker.close();
    s.apply(Msg::Looked(Err("offline".into())), now);
    assert!(matches!(&jobs.take()[..], [Job::Update(to)] if to.version == "9.0.0"));
    // one that fails is left to the button, a newer one is not
    s.apply(Msg::UpdateStarted(Err("the disk is full".into())), now);
    s.apply(found("9.0.0"), now);
    assert!(jobs.is_empty() && s.can_update());
    s.apply(found("9.0.1"), now);
    assert!(matches!(&jobs.take()[..], [Job::Update(to)] if to.version == "9.0.1"));
}

#[test]
fn a_version_that_was_installed_and_is_still_offered_is_not_installed_again_unasked() {
    let (mut s, jobs, now) = app();
    let prefs = Prefs { auto_update: true, ..Prefs::default() };
    s.apply(Msg::Snapshot(Box::new(Snapshot { prefs, installed: Some("9.0.0".into()), ..snapshot(None) })), now);
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    assert!(!jobs.take().iter().any(|job| matches!(job, Job::Update(_))));
}

/// The owner on 2026-12-31: "auto updates needs to handle even ember i was asking for one for each".
#[test]
fn each_of_the_three_updates_itself_only_when_its_own_switch_is_on() {
    let (mut s, jobs, now) = app();
    let newer = |kind| Msg::EngineLooked(kind, Ok(Some(Newer { tag: "b2".into(), due: true, unasked: true })));
    s.apply(newer(Kind::Llama), now);
    s.apply(newer(Kind::Flyx), now);
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    assert!(jobs.is_empty(), "all are off");
    s.prefs.auto_engines = [Kind::Flyx].into();
    s.apply(Msg::Looked(Err("offline".into())), now);
    assert!(matches!(&jobs.take()[..], [Job::UpdateEngine { kind: Kind::Flyx, unasked: true }]));
    s.prefs.auto_update = true;
    s.apply(Msg::Looked(Err("offline".into())), now);
    assert!(jobs.is_empty(), "the setup would cut the engine off");
    s.prefs.auto_engines = [Kind::Llama].into();
    s.apply(Msg::EngineUpdated(Kind::Flyx, Ok("flyx-2".into())), now);
    assert!(matches!(&jobs.take()[..], [Job::Update(_)]), "ember before the next engine");
    s.apply(Msg::UpdateStarted(Err("the disk is full".into())), now);
    assert!(matches!(&jobs.take()[..], [Job::UpdateEngine { kind: Kind::Llama, unasked: true }]));
}

#[test]
fn automatic_updates_of_engines_go_one_after_the_other_and_leave_what_was_chosen_by_hand() {
    let (mut s, jobs, now) = app();
    let found = |kind, unasked| Msg::EngineLooked(kind, Ok(Some(Newer { tag: "b2".into(), due: true, unasked })));
    let fetched = |jobs: &Jobs| match &jobs.take()[..] {
        [] => None,
        [Job::UpdateEngine { kind, unasked: true }] => Some(*kind),
        _ => panic!("something else began"),
    };
    s.apply(found(Kind::Llama, true), now);
    assert_eq!(fetched(&jobs), None, "it is switched off");
    s.prefs.auto_engines = [Kind::Llama, Kind::Flyx].into();
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    assert_eq!(fetched(&jobs), Some(Kind::Llama));
    s.apply(found(Kind::Flyx, true), now);
    assert_eq!(fetched(&jobs), None, "one after the other");
    s.apply(Msg::EngineUpdated(Kind::Llama, Err("offline".into())), now);
    assert_eq!(fetched(&jobs), Some(Kind::Flyx), "and one that failed waits");
    s.apply(Msg::EngineUpdated(Kind::Flyx, Ok("flyx-2".into())), now);
    assert_eq!(fetched(&jobs), None);
    running(&mut s, "A", now);
    s.prefs.auto_engines = [Kind::Llama, Kind::Flyx].into();
    s.apply(found(Kind::Llama, true), now);
    assert_eq!(fetched(&jobs), None, "a model is in use");
    s.run = Run::Idle;
    s.apply(found(Kind::Llama, false), now);
    assert_eq!(fetched(&jobs), None, "it was chosen by hand");
    s.apply(found(Kind::Llama, true), now);
    assert_eq!(fetched(&jobs), Some(Kind::Llama), "the next look tries again");
    s.apply(Msg::EngineUpdated(Kind::Llama, Ok("b2".into())), now);
    assert!(jobs.is_empty() && s.can_update(), "ember itself waits for the press");
}

#[test]
fn nothing_begins_while_ember_updates_itself() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::EngineLooked(Kind::Llama, Ok(Some(Newer { tag: "b2".into(), due: true, unasked: false }))), now);
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    assert!(matches!(&jobs.take()[..], [Job::Update(_)]));
    s.press_restart();
    s.update_engine(Kind::Llama);
    assert!(jobs.is_empty(), "the setup would cut it off");
    assert!(s.notice.as_deref().is_some_and(|n| n.contains("updating itself")));
}

/// The owner on 2026-12-30: "a dot on the gear icon when an update regardless".
#[test]
fn the_gear_has_a_dot_while_anything_newer_waits() {
    let (s, _, now) = app();
    let mut rt = window(s);
    let mut dot = |msg| {
        rt.state.apply(msg, now);
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        rt.find("update-dot").is_some()
    };
    let engine = |kind, newer: Option<&str>| {
        Msg::EngineLooked(kind, Ok(newer.map(|tag| Newer { tag: tag.into(), due: false, unasked: false })))
    };
    assert!(!dot(Msg::Looked(Ok(None))));
    for kind in [Kind::Llama, Kind::Flyx] {
        assert!(dot(engine(kind, Some("b2"))));
        assert!(!dot(engine(kind, None)));
    }
    assert!(dot(Msg::Looked(Ok(Some(Release::sample("9.0.0"))))));
}

#[test]
fn an_update_waits_for_an_engine_that_is_being_fetched() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::EngineLooked(Kind::Flyx, Ok(Some(Newer { tag: "v2".into(), due: true, unasked: false }))), now);
    s.update_engine(Kind::Flyx);
    jobs.take();
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    assert!(jobs.is_empty() && !s.can_update());
}

#[test]
fn a_failed_update_says_why_and_can_be_tried_again() {
    let (mut s, _, now) = app();
    let core = FakeCore::default();
    let sent = Mutex::new(Vec::new());
    run_job(&core, Job::LookForUpdate, &|m| sent.lock().unwrap().push(m));
    for msg in sent.lock().unwrap().drain(..) {
        s.apply(msg, now);
    }
    s.press_update();
    run_job(&core, Job::Update(Release::sample("9.0.0")), &|m| sent.lock().unwrap().push(m));
    for msg in sent.into_inner().unwrap() {
        assert_eq!(s.apply(msg, now), Next::Nothing);
    }
    assert_eq!(s.notice.as_deref(), Some("the disk is full"));
    assert_eq!(s.update, Update::Ready(Release::sample("9.0.0")));
}

#[test]
fn an_update_and_the_search_for_a_model_do_not_cross() {
    let (mut s, jobs, now) = app();
    s.link.text = REPO.into();
    s.look_up();
    jobs.take();
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    assert!(jobs.is_empty(), "the search may be fetching an engine");
    s.listing = Listing::Empty;
    s.press_update();
    assert_eq!(jobs.take().len(), 1);
    s.look_up();
    assert!(jobs.is_empty() && s.notice.is_some());
}

#[test]
fn an_update_waits_for_a_download_to_end() {
    let (mut s, jobs, now) = listed(REPO);
    s.press_download();
    jobs.take();
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    assert!(jobs.is_empty() && !s.can_update());
}

#[test]
fn the_setup_window_installs_once_and_shows_a_failure() {
    use crate::gui::setup::{Phase, SCENES, Setup};
    let mut rt = Runtime::new(
        Setup::new(),
        |s: &Setup, cx: &mut rune::Cx<Setup>| view::setup::root(s, &view::look::kit(cx.system_dark())),
        (440.0, 400.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.click("desktop");
    assert!(rt.state.desktop && rt.find("install").is_some());
    assert!(rt.state.begin() && !rt.state.begin());
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert!(rt.find("install").is_none(), "nothing to press while it installs");
    for (name, set) in SCENES {
        rt.state = Setup::new();
        set(&mut rt.state);
        rt.invalidate();
        rt.frame(2.0 / 60.0);
        let shown = rt.find("install").is_some();
        assert_eq!(shown, rt.state.phase != Phase::Installing, "{name}");
    }
    assert!(rt.find("failed").is_some());
}

#[test]
fn the_empty_state_offers_add_and_find() {
    let (s, _) = scene("empty");
    let mut rt = window(s);
    assert_shows(&rt, "Drop a model here");
    assert!(rt.find("add-file:page").is_some() && rt.find("options").is_none());
    rt.click("find-model");
    assert_eq!(rt.state.page, Page::Add);
    rt.frame(1.0 / 60.0);
    rt.click("browse:trending");
    let trending = "https://huggingface.co/models?library=gguf&sort=trending&hardware=rtx-4080-super-16gb";
    assert_eq!(rt.take_url_requests(), [trending]);
    rt.click("browse:best-fitting");
    assert_eq!(rt.take_url_requests(), ["https://localaimoa.com/en/models?cat=text&fit=1&mem=16"]);
    // a card nobody could read filters nothing
    rt.state.gpu = None;
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    rt.click("browse:trending-heretic");
    let heretic = "https://huggingface.co/models?library=gguf&sort=trending&search=heretic";
    assert_eq!(rt.take_url_requests(), [heretic]);
}

#[test]
fn the_model_picked_from_the_list_is_the_one_that_starts() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    assert!(rt.find("start:B").is_none());
    rt.click("picker-trigger");
    rt.frame(1.0 / 60.0);
    rt.click("picker-option-B");
    rt.frame(2.0 / 60.0);
    assert!(!rt.state.picker.is_open() && rt.find("start:A").is_none());
    rt.click("start:B");
    assert_eq!(jobs.starts(), ["B"]);
}

#[test]
fn the_switches_change_the_companions_but_not_during_a_start() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    assert!(rt.find("drafter").is_none(), "the options are behind their button");
    rt.click("options");
    rt.frame(1.0 / 60.0);
    rt.click("drafter");
    assert!(matches!(&jobs.take()[..], [Job::Choose { model, own: Own::Drafter(Some(false)) }] if model == "A"));
    let (mut s, jobs) = scene("loading");
    s.toggle_options();
    let mut rt = window(s);
    assert!(is_disabled(&rt, "drafter"));
    rt.click("drafter");
    assert!(jobs.is_empty());
}

#[test]
fn a_running_model_takes_new_options_and_restarts_with_them() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.toggle_options();
    let mut rt = window(s);
    rt.click("drafter");
    assert!(matches!(&jobs.take()[..], [Job::Choose { own: Own::Drafter(Some(false)), .. }]));
    rt.click("restart");
    assert!(matches!(&jobs.take()[..], [Job::Stop]) && rt.state.over == Over::Nothing);
    rt.state.apply(Msg::Stopped(stopped()), now);
    assert_eq!(jobs.starts(), ["A"]);
}

#[test]
fn a_drafter_that_was_left_out_can_be_downloaded_later() {
    let (mut s, jobs, now) = app();
    let m = &mut s.models[0];
    (m.file, m.repo) = ("C:\\ember\\Muse-Q4_K_M.gguf".into(), Some(REPO.into()));
    (m.drafter, m.found_drafter, m.found_images) = (None, None, Some("mmproj-Muse.gguf".into()));
    s.toggle_options();
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO));
    s.apply(Msg::Listed { repo: REPO.into(), found: Err("offline".into()) }, now);
    assert!(s.not_downloaded(&s.models[0]).is_none() && s.notice.is_none());
    s.toggle_options();
    s.toggle_options();
    assert_eq!(jobs.take().len(), 1, "asked again");
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    assert_eq!(s.listing, Listing::Empty, "the Add page is not touched");
    let mut rt = window(s);
    assert!(rt.find("fetch:images").is_none() && rt.find("drafter").is_none());
    rt.click("fetch:drafter");
    let jobs = jobs.take();
    let [Job::Download { what, .. }] = &jobs[..] else { panic!("{jobs:?}") };
    assert_eq!((what.version.label.as_str(), &what.version.images), ("Q4_K_M", &None));
    assert_eq!(what.version.drafter, offered()[1].drafter);
    let transfer = rt.state.transfer.as_ref().unwrap();
    assert_eq!(transfer.done, what.version.size(), "the model itself is there already");
}

#[test]
fn finding_the_best_drafter_holds_the_slot_until_it_is_done() {
    let (mut s, jobs, now) = app();
    s.toggle_options();
    let mut rt = window(s);
    rt.click("find-drafter");
    assert!(matches!(&jobs.take()[..], [Job::FindDrafter { model, .. }] if model == "A"));
    let s = &mut rt.state;
    assert_eq!((s.over, s.is_busy()), (Over::Nothing, true));
    s.press_start("A", false);
    s.find_drafter("A");
    assert!(jobs.is_empty(), "one thing at a time");
    s.apply(Msg::Event(Event::Step(Step::TestingDrafter { at: 2, of: 4 })), now);
    rt.invalidate();
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Testing 2 of 4 on your GPU");
    rt.state.apply(Msg::DrafterFound(Ok("Found a better drafter.".into())), now);
    assert!(matches!(rt.state.run, Run::Idle));
    assert_eq!(rt.state.notice.as_deref(), Some("Found a better drafter."));
}

#[test]
fn stop_ends_the_search_for_a_drafter_and_the_search_reports_it() {
    let (mut s, jobs, _) = app();
    s.find_drafter("A");
    let Some(Job::FindDrafter { model, cancel }) = jobs.take().pop() else { panic!("no search") };
    s.press_stop();
    assert!(cancel.is_cancelled() && matches!(&jobs.take()[..], [Job::Halt]));
    let core = FakeCore::default();
    let sent = Mutex::new(Vec::new());
    run_job(&core, Job::FindDrafter { model, cancel }, &|msg| sent.lock().unwrap().push(msg));
    let sent = sent.into_inner().unwrap();
    assert!(matches!(&sent[..], [Msg::Event(_), Msg::Stopped(_), Msg::Snapshot(_)]), "{sent:?}");
}

#[test]
fn stop_pressed_as_the_search_ends_still_stops() {
    let (mut s, jobs, now) = app();
    s.find_drafter("A");
    s.press_stop();
    jobs.take();
    s.apply(Msg::DrafterFound(Ok("Found a better drafter.".into())), now);
    assert!(matches!(&jobs.take()[..], [Job::Stop]), "or it would say Stopping for good");
    s.apply(Msg::Stopped(stopped()), now);
    assert!(matches!(s.run, Run::Idle));
}

#[test]
fn a_stop_from_a_terminal_ends_a_start_and_the_window_says_so() {
    let (mut s, jobs, now) = app();
    s.press_start("A", false);
    let Some(Job::Start { model, without_draft, cancel }) = jobs.take().pop() else { panic!("no start") };
    cancel.stop_from_elsewhere();
    let core = FakeCore::default();
    *core.start.lock().unwrap() = Some(Err("it was stopped".into()));
    let sent = Mutex::new(Vec::new());
    run_job(&core, Job::Start { model, without_draft, cancel }, &|msg| sent.lock().unwrap().push(msg));
    for msg in sent.into_inner().unwrap() {
        s.apply(msg, now);
    }
    assert!(matches!(&s.run, Run::Failed { error, .. } if error == "it was stopped"), "{:?}", s.run);
}

#[test]
fn closing_the_window_gives_up_the_search_for_a_drafter() {
    let (mut s, jobs, now) = app();
    s.find_drafter("A");
    jobs.take();
    assert!(!s.close_requested(), "it closes once the engine is gone");
    assert!(s.dialog.is_none() && matches!(&jobs.take()[..], [Job::Halt]));
    assert_eq!(s.apply(Msg::Stopped(stopped()), now), Next::Quit);
}

#[test]
fn a_running_model_has_to_stop_before_drafters_are_measured() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    jobs.take();
    s.find_drafter("A");
    assert!(jobs.is_empty() && matches!(s.run, Run::Running { .. }));
}

#[test]
fn remove_is_among_the_options_of_the_model_and_closes_them() {
    let (mut s, jobs, _) = app();
    s.toggle_options();
    let mut rt = window(s);
    rt.click("remove:A");
    assert!(matches!(&jobs.take()[..], [Job::Remove { model, delete_files: false }] if model == "A"));
    assert_eq!(rt.state.over, Over::Nothing);
}

#[test]
fn a_running_model_shows_speed_context_and_address() {
    let (s, _) = scene("running");
    let rt = window(s);
    assert_shows(&rt, "Running for 12 min");
    assert_shows(&rt, "40.3");
    assert_shows(&rt, "3,120 of 65,536");
    assert_shows(&rt, "http://127.0.0.1:9931/v1");
}

#[test]
fn copy_puts_the_address_on_the_clipboard() {
    let (s, _) = scene("running");
    let mut rt = window(s);
    rt.click("copy-url");
    let copied = rt.take_copy_request().expect("something was copied");
    assert_eq!(copied.content().text(), "http://127.0.0.1:9931/v1");
}

#[test]
fn the_strip_blocks_are_as_wide_as_their_share() {
    let (mut s, _, now) = app();
    let mut snap = snapshot(Some("A"));
    snap.gpu = Some(card(15146));
    if let Some(state) = &mut snap.running {
        state.report = None;
    }
    s.apply(Msg::Snapshot(Box::new(snap)), now);
    // other 1057, model 14089, free 1234 of 16380
    let rt = window(s);
    let share = rect(&rt, "seg:model")[2] / rect(&rt, "strip")[2];
    assert!((share - 14089.0 / 16380.0).abs() < 0.01, "{share}");
    assert_shows(&rt, "1.2 GB free");
    assert_shows(&rt, "of 16.0 GB");
}

#[test]
fn the_memory_band_names_every_part_of_a_running_model() {
    let (s, _) = scene("running");
    let rt = window(s);
    for label in ["Other programs", "Model", "9.2 GB", "Context", "Drafter", "Working memory", "1.3 GB free"] {
        assert_shows(&rt, label);
    }
    assert_shows(&rt, "Nothing overflowed");
    assert!(rt.find("seg:forecast").is_none(), "what runs is measured, not foretold");
}

#[test]
fn a_model_that_never_ran_shows_an_estimate_and_then_what_it_took() {
    let (s, _, now) = app();
    let mut rt = window(s);
    // 12.5 and 1.5 billion bytes, and 512 MiB of working memory for each
    let mib = (12_500_000_000_u64 >> 20) + (1_500_000_000 >> 20) + 1024;
    assert_eq!(
        rt.state.next_forecast(),
        Some(Forecast { mib, estimate: true, grows: false, ram_mib: 0, ram_estimate: false, shares_ram: false })
    );
    assert_shows(&rt, "(estimate)");
    let share = rect(&rt, "seg:forecast")[2] / rect(&rt, "strip")[2];
    assert!((share - mib as f32 / 16380.0).abs() < 0.01, "{share}");

    running(&mut rt.state, "A", now);
    assert_eq!(rt.state.next_forecast(), None);
    rt.state.press_stop();
    rt.state.apply(Msg::Stopped(stopped()), now);
    assert_eq!(
        rt.state.next_forecast(),
        Some(Forecast {
            mib: 14089,
            estimate: false,
            grows: false,
            ram_mib: 0,
            ram_estimate: false,
            shares_ram: false
        })
    );
    // without its drafter it takes something else, which is not known yet
    rt.state.models[0].drafter = None;
    assert!(rt.state.next_forecast().is_some_and(|f| f.estimate));
}

#[test]
fn a_model_that_needs_more_than_is_free_says_so_and_stays_inside_the_bar() {
    let (mut s, _, _) = app();
    s.gpu = Some(card(9000));
    let rt = window(s);
    assert_shows(&rt, "GB more than is free");
    let (block, strip) = (rect(&rt, "seg:forecast"), rect(&rt, "strip"));
    assert!(block[0] + block[2] <= strip[0] + strip[2] + 0.5);
}

#[test]
fn start_on_another_model_asks_before_it_stops_the_running_one() {
    let (s, jobs) = scene("other-running");
    let mut rt = window(s);
    assert_shows(&rt, "Only one model runs at a time.");
    rt.click("start:gemma-3-4b-it-Q4_K_M");
    assert!(jobs.is_empty());
    assert!(matches!(rt.state.dialog, Some(Dialog::Switch { .. })));
}

#[test]
fn without_a_gpu_reading_the_strip_says_so_and_start_stays_enabled() {
    let (mut s, jobs, _) = app();
    s.gpu = None;
    let mut rt = window(s);
    assert_shows(&rt, "GPU memory cannot be read yet");
    assert!(!is_disabled(&rt, "start:A"));
    rt.click("start:A");
    assert_eq!(jobs.starts(), ["A"]);
}

#[test]
fn a_missing_file_says_so_and_cannot_be_started() {
    let (s, jobs) = scene("missing");
    let missing = s.models.iter().find(|m| m.missing).expect("the scene has a missing file").name.clone();
    let mut rt = window(s);
    assert_shows(&rt, "File missing");
    let start = format!("start:{missing}");
    assert!(is_disabled(&rt, &start));
    rt.click(&start);
    assert!(jobs.is_empty());
}

#[test]
fn a_dropped_gguf_becomes_an_add_job_and_other_files_do_not() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.drop_files(vec![PathBuf::from("/m/notes.txt")], Some((450.0, 300.0)));
    rt.frame(1.0 / 60.0);
    assert!(jobs.is_empty());
    rt.drop_files(vec![PathBuf::from("/m/Zoé/My Models/x.GGUF")], Some((450.0, 300.0)));
    rt.frame(1.0 / 60.0);
    assert!(matches!(&jobs.take()[..], [Job::Add(p)] if p == Path::new("/m/Zoé/My Models/x.GGUF")));
}

#[test]
fn the_file_dialog_answer_becomes_an_add_job() {
    let (mut s, jobs, _) = app();
    s.open_add();
    let mut rt = window(s);
    rt.click("add-file");
    let (_, options) = rt.file_dialog().expect("the file dialog is open");
    assert_eq!(options.filters, [("GGUF model".to_string(), vec!["gguf".to_string()])]);
    rt.resolve_file_dialog(Some("/m/new.gguf".into())).unwrap();
    rt.frame(1.0 / 60.0);
    assert!(matches!(&jobs.take()[..], [Job::Add(p)] if p == Path::new("/m/new.gguf")));
}

#[test]
fn the_close_question_buttons_reach_the_state() {
    let (s, _) = scene("close");
    let mut rt = window(s);
    assert_shows(&rt, "A model is running");
    rt.click("dialog:close:keep");
    assert!(rt.state.in_tray && rt.state.dialog.is_none());

    let (s, jobs) = scene("close");
    let mut rt = window(s);
    rt.click("dialog:close:stop");
    assert!(matches!(jobs.take()[..], [Job::Stop]));
}

#[test]
fn the_switch_question_stops_the_running_model() {
    let (s, jobs) = scene("switch");
    let mut rt = window(s);
    rt.click("dialog:switch:ok");
    assert!(matches!(jobs.take()[..], [Job::Stop]) && rt.state.dialog.is_none());
}

#[test]
fn a_failed_model_offers_both_ways_to_start_again() {
    let (s, jobs) = scene("failed");
    let mut rt = window(s);
    assert_shows(&rt, "The engine stopped: ");
    rt.click("retry-no-draft");
    assert!(matches!(&jobs.take()[..], [Job::Start { without_draft: true, .. }]));
    let (s, jobs) = scene("failed");
    let mut rt = window(s);
    rt.click("retry");
    assert!(matches!(&jobs.take()[..], [Job::Start { without_draft: false, .. }]));
}

#[test]
fn the_overflow_banner_stops_the_model() {
    let (s, jobs) = scene("overflow");
    let mut rt = window(s);
    assert_shows(&rt, "0.6 GB of the model overflowed into system RAM. It will be slow and the PC may stutter.");
    rt.click("overflow:stop");
    assert!(matches!(jobs.take()[..], [Job::Stop]));
}

#[test]
fn a_running_model_fits_the_smallest_window() {
    let (s, _) = scene("running");
    let rt = window_of(s, MIN_SIZE);
    let first = ["status", "stop", "speed", "context", "address", "copy-url", "strip", "engine"];
    for (i, key) in first.iter().enumerate() {
        assert!(inside_the_smallest_window(rect(&rt, key)), "{key} leaves the window");
        for other in &first[i + 1..] {
            assert!(!overlap(rect(&rt, key), rect(&rt, other)), "{key} is over {other}");
        }
    }
    let cut: Vec<String> = rt.elements().into_iter().filter(|e| e.text_cut).filter_map(|e| e.text).collect();
    assert!(cut.is_empty(), "{cut:?}");
    // the version stands beside the name, not in it
    assert!(!texts(&rt).iter().any(|t| t == "Muse-Glimmer-1.5-30B-Uncensored-IQ3_S"));
    assert_shows(&rt, "IQ3_S");
}

#[test]
fn a_download_fits_the_smallest_window_beside_start() {
    let (s, _) = scene("downloading");
    let rt = window_of(s, MIN_SIZE);
    let keys = [&format!("start:{}", rt.state.selected().unwrap()), "transfer", "strip"];
    for (i, key) in keys.iter().enumerate() {
        assert!(inside_the_smallest_window(rect(&rt, key)), "{key}");
        for other in &keys[i + 1..] {
            assert!(!overlap(rect(&rt, key), rect(&rt, other)), "{key} is over {other}");
        }
    }
}

#[test]
fn every_scene_draws_in_both_themes_and_sizes() {
    for (name, _) in scenes::ALL {
        for dark in [true, false] {
            for size in [SIZE, MIN_SIZE] {
                let (s, _) = scene(name);
                let mut rt = Runtime::new(s, view::root, size, Env::new(dark, 1.0));
                rt.frame(0.0);
                assert!(["strip", "add", "settings"].iter().any(|key| rt.find(key).is_some()), "{name}");
            }
        }
    }
    assert_eq!(scenes::ALL.len(), 41);
}

#[test]
fn a_tick_is_due_every_two_seconds_only() {
    let last = Instant::now();
    assert!(tick_due(None, last));
    assert!(!tick_due(Some(last), last + Duration::from_millis(1900)));
    assert!(tick_due(Some(last), last + Duration::from_secs(2)));
}
