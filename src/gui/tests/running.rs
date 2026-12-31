//! Starting, stopping, what is read while a model runs, closing, adding and removing.

use super::*;

// ---- starting and stopping

#[test]
fn start_on_an_idle_card_starts_once_even_when_pressed_twice() {
    let (mut s, jobs, _) = app();
    s.press_start("A", false);
    s.press_start("A", false);
    assert_eq!(jobs.starts(), ["A"]);
    assert!(matches!(s.run, Run::Starting { .. }));
}

#[test]
fn a_start_shows_its_steps_and_then_runs() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    s.apply(Msg::Event(Event::Step(Step::FetchingEngine)), now);
    s.apply(Msg::Event(Event::Progress { done: 50, total: 200 }), now);
    assert!(matches!(s.run, Run::Starting { step: Step::FetchingEngine, progress: Some((50, 200)), .. }));
    s.apply(Msg::Event(Event::Step(Step::LoadingModel)), now);
    assert!(matches!(s.run, Run::Starting { step: Step::LoadingModel, progress: None, .. }));
    s.apply(Msg::Started(started("A")), now);
    assert!(matches!(&s.run, Run::Running { model, overflow: None, .. } if model == "A"));
    assert_eq!(s.gpu, Some(card(15146)));
}

#[test]
fn the_engine_is_named_as_soon_as_the_first_start_fetched_it() {
    let (mut s, _, now) = app();
    s.llama.name = None;
    s.press_start("A", false);
    s.apply(Msg::Started(started("A")), now);
    assert_eq!(s.llama.name.as_deref(), Some("b13681"));

    let (mut s, jobs, now) = app();
    s.press_start("A", false);
    jobs.take();
    s.apply(Msg::StartFailed { error: "no".into(), log: String::new() }, now);
    assert!(matches!(jobs.take()[..], [Job::Refresh]));
}

#[test]
fn news_about_opencode_does_not_hide_a_warning() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    s.apply(Msg::Started(Box::new(Started { on_cpu: true, layers: None, ..*started("A") })), now);
    s.apply(Msg::Say("It is in opencode.".into()), now);
    let shown = s.notice.unwrap();
    assert!(shown.contains("graphics driver") && shown.ends_with("It is in opencode."), "{shown}");
}

#[test]
fn a_start_that_left_layers_on_the_cpu_says_so() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    let mut partly = started("A");
    partly.layers = Some((41, 53));
    s.apply(Msg::Started(partly), now);
    assert!(s.notice.as_deref().is_some_and(|n| n.contains("41 of 53")), "{:?}", s.notice);
}

#[test]
fn start_on_another_model_asks_then_stops_then_starts() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("B", false);
    assert!(matches!(&s.dialog, Some(Dialog::Switch { from, to }) if from == "A" && to == "B") && jobs.is_empty());
    s.confirm_switch();
    assert!(s.dialog.is_none() && matches!(jobs.take()[..], [Job::Stop]));
    s.apply(Msg::Stopped(stopped()), now);
    assert_eq!(jobs.starts(), ["B"]);
    assert!(matches!(&s.run, Run::Starting { model, .. } if model == "B"));
}

#[test]
fn a_switch_starts_the_other_model_when_the_first_ended_while_the_question_was_open() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("B", false);
    s.apply(Msg::Reading(Box::new(reading(None, None, None))), now);
    jobs.take();
    s.confirm_switch();
    assert_eq!(jobs.starts(), ["B"]);
}

#[test]
fn a_switch_that_is_dismissed_leaves_the_model_running() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("B", false);
    s.dismiss_dialog();
    assert!(s.dialog.is_none() && jobs.is_empty() && matches!(&s.run, Run::Running { model, .. } if model == "A"));
}

#[test]
fn start_on_the_model_that_already_runs_does_nothing() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("A", false);
    assert!(s.dialog.is_none() && jobs.is_empty());
}

#[test]
fn stop_while_loading_cancels_and_is_not_a_failure() {
    let (mut s, jobs, now) = app();
    s.press_start("A", false);
    let cancel = cancel_of(&s);
    s.press_stop();
    assert!(cancel.is_cancelled());
    assert!(matches!(jobs.take()[..], [Job::Start { .. }, Job::Stop]));
    s.apply(Msg::StartFailed { error: "loading was cancelled".into(), log: String::new() }, now);
    s.apply(Msg::Stopped(stopped()), now);
    assert!(matches!(s.run, Run::Idle) && s.notice.is_some());
}

#[test]
fn a_start_that_finishes_after_stop_was_pressed_does_not_come_back() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    s.press_stop();
    s.apply(Msg::Started(started("A")), now);
    assert!(matches!(s.run, Run::Stopping { .. }));
    s.apply(Msg::Stopped(stopped()), now);
    assert!(matches!(s.run, Run::Idle));
}

#[test]
fn a_failed_start_keeps_the_error_and_the_log_and_offers_no_drafter_retry_only_when_it_was_on() {
    let (mut s, _, now) = app();
    s.press_start("A", false);
    s.apply(Msg::StartFailed { error: "the engine stopped while loading\nmore".into(), log: "CUDA error".into() }, now);
    let Run::Failed { model, error, log, had_draft } = &s.run else { panic!("{:?}", s.run) };
    assert_eq!(
        (model.as_str(), error.as_str(), log.as_str(), *had_draft),
        ("A", "the engine stopped while loading", "CUDA error", true)
    );

    s.press_start("A", true);
    s.apply(Msg::StartFailed { error: "again".into(), log: String::new() }, now);
    assert!(matches!(s.run, Run::Failed { had_draft: false, .. }));
}

#[test]
fn an_engine_found_running_at_startup_is_shown_running_and_can_be_stopped() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::Snapshot(Box::new(snapshot(Some("A")))), now);
    assert!(matches!(s.run, Run::Running { .. }));
    s.press_stop();
    assert!(matches!(jobs.take()[..], [Job::Stop]));
    assert!(matches!(s.run, Run::Stopping { .. }));
}

#[test]
fn an_engine_that_disappears_becomes_failed_with_the_log() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::Reading(Box::new(reading(None, None, None))), now);
    assert!(matches!(&s.run, Run::Failed { model, had_draft: true, .. } if model == "A"));
    assert!(matches!(jobs.take()[..], [Job::Log]));
    s.apply(Msg::Log("out of memory".into()), now);
    assert!(matches!(&s.run, Run::Failed { log, .. } if log == "out of memory"));
}

#[test]
fn a_missing_file_cannot_be_started() {
    let (mut s, jobs, now) = app();
    let mut snap = snapshot(None);
    snap.models[0].missing = true;
    s.apply(Msg::Snapshot(Box::new(snap)), now);
    s.press_start("A", false);
    assert!(jobs.is_empty() && matches!(s.run, Run::Idle));
    assert!(s.notice.as_deref().is_some_and(|n| n.contains("missing")));
}

#[test]
fn stopping_reports_the_memory_given_back() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.press_stop();
    assert!(matches!(s.apply(Msg::Stopped(stopped()), now), Next::Nothing));
    assert_eq!(s.notice.as_deref(), Some("Stopped. 13.8 GB of GPU memory is free again."));
    assert_eq!(s.gpu, Some(card(1063)));
}

#[test]
fn stopping_without_a_memory_reading_still_says_stopped() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.press_stop();
    s.apply(Msg::Stopped(Stopped { killed: vec![42], before: None, after: None }), now);
    assert_eq!(s.notice.as_deref(), Some("Stopped."));
}

// ---- live figures

#[test]
fn readings_give_context_use_and_speed() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    let live = |decoded| Some(Live { ctx: 65536, used: 3000 + decoded, decoded, busy: true, host_mib: 0 });
    s.apply(Msg::Reading(Box::new(reading(Some("A"), live(0), None))), now);
    s.apply(Msg::Reading(Box::new(reading(Some("A"), live(80), None))), now + Duration::from_secs(2));
    let Run::Running { live: Some(l), tps, .. } = &s.run else { panic!("{:?}", s.run) };
    assert_eq!((l.used, *tps), (3080, Some(40.0)));
}

#[test]
fn an_answer_that_fell_between_two_readings_still_shows_its_speed() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    let idle = Live { ctx: 65536, used: 197, decoded: 0, busy: false, host_mib: 0 };
    let mut late = reading(Some("A"), Some(idle), None);
    late.answered_tps = Some(39.5);
    s.apply(Msg::Reading(Box::new(late)), now);
    assert!(matches!(s.run, Run::Running { tps: Some(t), .. } if (t - 39.5).abs() < 0.01), "{:?}", s.run);
}

#[test]
fn the_part_of_a_model_that_belongs_in_normal_ram_is_not_an_overflow() {
    let (mut s, _, now) = app();
    // Qwen4 on FLYX: its word table is where the card can reach it, which Windows counts like an overflow
    let state = State { host_mib: 11_400, chat_host_mib: 270, ..engine("A") };
    let read = |shared, chat| {
        let live = Live { ctx: 65536, used: 3000, decoded: 0, busy: false, host_mib: chat };
        Msg::Reading(Box::new(Reading { running: Some(state.clone()), ..reading(None, Some(live), Some(shared)) }))
    };
    s.apply(read(11_400, 270), now);
    assert!(matches!(s.run, Run::Running { overflow: Some(0), .. }));
    s.apply(read(14_900, 3_800), now);
    assert!(matches!(s.run, Run::Running { overflow: Some(0), .. }), "a long chat");
    s.apply(read(16_900, 3_800), now);
    assert!(matches!(s.run, Run::Running { overflow: Some(1970), .. }), "a game took the card");
}

#[test]
fn overflow_is_flagged_from_a_reading() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, Some(900)))), now);
    assert!(matches!(s.run, Run::Running { overflow: Some(1..), .. }));
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, Some(100)))), now);
    assert!(matches!(s.run, Run::Running { overflow: Some(0), .. }));
}

#[test]
fn an_engine_started_elsewhere_shows_up_on_the_next_reading() {
    let (mut s, _, now) = app();
    s.apply(Msg::Reading(Box::new(reading(Some("B"), None, None))), now);
    assert!(matches!(&s.run, Run::Running { model, .. } if model == "B"));
}

#[test]
fn a_model_swapped_from_the_command_line_shows_as_the_new_one() {
    let (mut s, _, now) = app();
    let mut loading = reading(Some("A"), None, None);
    if let Some(engine) = &mut loading.running {
        (engine.own_mib, engine.report) = (None, None);
    }
    s.apply(Msg::Reading(Box::new(loading)), now);
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, None))), now);
    assert!(matches!(&s.run, Run::Running { state, .. } if state.own_mib == Some(14089)), "it has loaded since");
    let mut other = reading(Some("B"), None, None);
    if let Some(engine) = &mut other.running {
        engine.pid = 43;
    }
    s.apply(Msg::Reading(Box::new(other)), now);
    assert_eq!(s.active_model(), Some("B"));
}

#[test]
fn a_reading_from_before_the_stop_does_not_bring_the_model_back() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.tick();
    s.press_stop();
    s.apply(Msg::Stopped(stopped()), now);
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, None))), now);
    assert!(matches!(s.run, Run::Idle));
    s.tick();
    s.apply(Msg::Reading(Box::new(reading(Some("A"), None, None))), now);
    assert_eq!(s.active_model(), Some("A"), "the next one counts again");
}

#[test]
fn readings_are_not_asked_for_faster_than_they_come_back() {
    let (mut s, jobs, now) = app();
    s.tick();
    s.tick();
    assert!(matches!(jobs.take()[..], [Job::Tick]));
    s.apply(Msg::Reading(Box::new(reading(None, None, None))), now);
    s.tick();
    assert!(matches!(jobs.take()[..], [Job::Tick]));
}

#[test]
fn a_stop_that_fails_does_not_leave_the_row_stuck() {
    let (mut s, _, now) = app();
    running(&mut s, "A", now);
    s.press_stop();
    s.apply(Msg::StopFailed("cannot stop the engine".into()), now);
    assert!(matches!(s.run, Run::Idle) && s.notice.as_deref() == Some("cannot stop the engine"));
    // the snapshot the job sends next shows what is really there
    s.apply(Msg::Snapshot(Box::new(snapshot(Some("A")))), now);
    assert!(matches!(s.run, Run::Running { .. }));
}

#[test]
fn something_else_that_fails_during_a_stop_does_not_undo_what_follows_it() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.press_start("B", false);
    s.confirm_switch();
    jobs.take();
    s.apply(Msg::Failed("the config file cannot be written".into()), now);
    assert!(matches!(s.run, Run::Stopping { .. }) && s.notice.is_some());
    s.apply(Msg::Stopped(stopped()), now);
    assert_eq!(jobs.starts(), ["B"]);
}

// ---- the memory strip

#[test]
fn the_strip_splits_the_running_engine_and_is_plain_when_idle() {
    let (mut s, _, now) = app();
    let parts = |s: &AppState| s.strip().map(|v| v.iter().map(|x| x.part).collect::<Vec<_>>());
    assert_eq!(parts(&s), Some(vec![Part::Other, Part::Free]));
    running(&mut s, "A", now);
    assert_eq!(
        parts(&s),
        Some(vec![Part::Other, Part::Model, Part::Context, Part::Drafter, Part::Working, Part::Free])
    );
}

#[test]
fn no_gpu_reading_means_no_strip_and_start_still_works() {
    let (mut s, jobs, now) = app();
    let mut snap = snapshot(None);
    snap.gpu = None;
    s.apply(Msg::Snapshot(Box::new(snap)), now);
    assert!(s.strip().is_none());
    s.press_start("A", false);
    assert_eq!(jobs.starts(), ["A"]);
}

// ---- closing

#[test]
fn closing_with_nothing_running_closes_at_once() {
    let (mut s, _, _) = app();
    assert!(s.close_requested());
}

#[test]
fn closing_while_running_asks_and_the_two_answers_differ() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    assert!(!s.close_requested());
    assert!(matches!(s.dialog, Some(Dialog::CloseWhileRunning)));
    assert!(matches!(s.close_choice(true), Next::HideToTray) && s.in_tray && jobs.is_empty());

    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    assert!(!s.close_requested());
    assert!(matches!(s.close_choice(false), Next::Nothing));
    assert!(matches!(jobs.take()[..], [Job::Stop]));
    assert!(matches!(s.apply(Msg::Stopped(stopped()), now), Next::Quit));
}

#[test]
fn closing_while_loading_asks_too_and_quitting_cancels_the_load() {
    let (mut s, _, _) = app();
    s.press_start("A", false);
    let cancel = cancel_of(&s);
    assert!(!s.close_requested());
    s.close_choice(false);
    assert!(cancel.is_cancelled() && matches!(s.run, Run::Stopping { .. }));
}

#[test]
fn tray_stop_stops_then_quits() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.close_requested();
    s.close_choice(true);
    assert!(matches!(s.tray_stop(), Next::Nothing));
    assert!(matches!(jobs.take()[..], [Job::Stop]));
    assert!(matches!(s.apply(Msg::Stopped(stopped()), now), Next::Quit));
}

#[test]
fn tray_stop_with_nothing_left_running_quits_at_once() {
    let (mut s, _, _) = app();
    assert!(matches!(s.tray_stop(), Next::Quit));
}

// ---- adding and removing

#[test]
fn adding_a_projector_shows_the_core_message() {
    let (mut s, jobs, now) = app();
    s.add(PathBuf::from("/m/mmproj-x.gguf"));
    assert!(matches!(&jobs.take()[..], [Job::Add(p)] if p == Path::new("/m/mmproj-x.gguf")));
    s.apply(Msg::Added(Err("/m/mmproj-x.gguf is an image projector".into())), now);
    assert_eq!(s.notice.as_deref(), Some("/m/mmproj-x.gguf is an image projector"));
}

#[test]
fn a_model_that_was_added_is_announced_and_the_list_reloads() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::Added(Ok("C".into())), now);
    assert_eq!(s.notice.as_deref(), Some("Added C."));
    assert!(matches!(jobs.take()[..], [Job::Refresh]));
}

#[test]
fn the_running_model_cannot_be_removed_and_a_missing_one_can() {
    let (mut s, jobs, now) = app();
    running(&mut s, "A", now);
    s.remove("A");
    assert!(jobs.is_empty() && s.notice.is_some());
    s.remove("B");
    assert!(matches!(&jobs.take()[..], [Job::Remove { model, delete_files: false }] if model == "B"));
    assert_eq!(s.notice.as_deref(), Some("Removed. The file stays on disk."));
}

#[test]
fn the_running_model_is_shown_first_and_else_the_first_one() {
    let (s, _, _) = app();
    assert_eq!(s.selected(), Some("A"));
    let mut s = AppState::new(Jobs::default().sink());
    assert_eq!(s.selected(), None);
    let now = Instant::now();
    s.apply(Msg::Snapshot(Box::new(snapshot(Some("B")))), now);
    assert_eq!(s.selected(), Some("B"));
    // stopping it does not jump to another page
    s.press_stop();
    s.apply(Msg::Stopped(stopped()), now);
    s.apply(Msg::Snapshot(Box::new(snapshot(None))), now);
    assert_eq!(s.selected(), Some("B"));
}

#[test]
fn a_selection_stays_until_its_model_is_gone() {
    let (mut s, _, now) = app();
    s.show_page(Page::Add);
    s.select("B");
    assert_eq!((s.selected(), s.page), (Some("B"), Page::Home));
    running(&mut s, "A", now);
    s.apply(Msg::Snapshot(Box::new(snapshot(None))), now);
    assert_eq!(s.selected(), Some("B"));
    let mut without = snapshot(None);
    without.models.retain(|m| m.name != "B");
    s.apply(Msg::Snapshot(Box::new(without)), now);
    assert_eq!(s.selected(), Some("A"));
}

#[test]
fn an_added_model_is_shown() {
    let (mut s, _, now) = app();
    s.show_page(Page::Add);
    s.apply(Msg::Added(Ok("B".into())), now);
    assert_eq!((s.selected(), s.page), (Some("B"), Page::Home));
}

#[test]
fn a_notice_can_be_dismissed_and_the_list_reloaded() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::Failed("the config file is not valid".into()), now);
    assert!(s.notice.is_some());
    s.dismiss_notice();
    assert!(s.notice.is_none());
    s.refresh();
    assert!(matches!(jobs.take()[..], [Job::Refresh]));
}
