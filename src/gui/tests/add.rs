//! The Add page: finding, choosing and downloading.

use super::*;

#[test]
fn a_pasted_model_lists_its_versions_with_the_best_fit_chosen() {
    let (s, _, _) = listed(REPO);
    assert_eq!(chosen(&s), "IQ3_S");
    let fits: Vec<_> = offered().iter().map(|v| s.fit_of(v).unwrap()).collect();
    assert_eq!(fits, [Fit::TooBig, Fit::Fits, Fit::WithDrafter]);
}

#[test]
fn a_link_to_one_file_chooses_its_version() {
    let (s, _, _) = listed("https://huggingface.co/owner/Muse-GGUF/blob/main/Muse-Q8_0.gguf");
    assert_eq!(chosen(&s), "Q8_0");
}

#[test]
fn an_engine_that_has_to_come_first_shows_how_far_it_is() {
    let (mut s, _, now) = app();
    s.link = rune::TextEdit::new(REPO);
    s.look_up();
    s.show_page(Page::Add);
    let sent = Mutex::new(Vec::new());
    run_job(&FakeCore::default(), Job::List { repo: REPO.into() }, &|msg| sent.lock().unwrap().push(msg));
    s.apply(sent.into_inner().unwrap().remove(0), now);
    assert_shows(&window(s), "Fetching the engine first, to see what fits your card: 43%");
}

#[test]
fn an_answer_about_an_earlier_question_is_ignored() {
    let (mut s, _, now) = app();
    s.link = rune::TextEdit::new("owner/second");
    s.look_up();
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    assert!(matches!(&s.listing, Listing::Loading { repo, .. } if repo == "owner/second"));
    s.apply(Msg::Listed { repo: "owner/second".into(), found: Err("it does not exist".into()) }, now);
    assert_eq!(s.listing, Listing::Failed("it does not exist".into()));
}

#[test]
fn text_that_is_no_model_is_refused_without_a_request() {
    let (mut s, jobs, _) = app();
    s.link = rune::TextEdit::new("https://example.com/a/b");
    s.look_up();
    assert!(matches!(s.listing, Listing::Failed(_)) && jobs.is_empty());
}

#[test]
fn an_unreadable_card_counts_two_gigabytes_for_others_and_judges_nothing() {
    let (mut s, _, _) = app();
    s.gpu = None;
    assert_eq!((s.others_mib(), s.card_free_mib(), s.best_of(&offered())), (2048, None, None));
}

#[test]
fn a_model_link_on_the_clipboard_is_looked_up_at_once_and_nothing_else_is() {
    let (mut s, jobs, now) = app();
    s.open_add();
    for other in ["", "owner/name", "https://example.com/a/b", "a password"] {
        assert!(!s.clipboard_read(other), "{other}");
    }
    assert!(jobs.is_empty());
    let link = " https://huggingface.co/owner/Muse-GGUF\n";
    assert!(s.clipboard_read(link) && s.copied);
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO));
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    s.choose_version(1);
    assert!(s.clipboard_read(link) && jobs.is_empty(), "the versions are there already");
    assert_eq!(chosen(&s), "Q4_K_M");
    s.change_model();
    assert!(s.listing == Listing::Empty && !s.copied);
}

#[test]
fn back_goes_one_step_from_the_versions_to_the_paste_box_and_then_to_the_first_page() {
    let (mut s, _, now) = app();
    s.open_add();
    s.clipboard_read("https://huggingface.co/owner/Muse-GGUF");
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(offered()) }, now);
    let mut rt = window(s);
    rt.click("page:back");
    assert!(rt.state.page == Page::Add && rt.state.listing == Listing::Empty);
    rt.frame(1.0);
    rt.click("page:back");
    assert_eq!(rt.state.page, Page::Home);
}

#[test]
fn a_download_takes_the_ticked_companions_and_only_one_runs() {
    let (mut s, jobs, _) = listed(REPO);
    s.toggle_drafter();
    s.press_download();
    s.press_download();
    let sent = jobs.take();
    let [Job::Download { what, .. }] = &sent[..] else { panic!("{sent:?}") };
    assert!(what.version.images.is_some() && what.version.drafter.is_none());
    assert_eq!(what.version.label, "IQ3_S");
}

#[test]
fn progress_gives_speed_and_time_left() {
    let (mut s, _, now) = listed(REPO);
    s.press_download();
    let total = s.transfer.as_ref().unwrap().total;
    let quarter = total / 4;
    s.apply(Msg::Transfer(Event::Progress { done: 0, total }), now);
    s.apply(Msg::Transfer(Event::Progress { done: quarter, total }), now + Duration::from_secs(4));
    let t = s.transfer.as_ref().unwrap();
    assert_eq!((t.done, t.speed, t.seconds_left()), (quarter, Some(quarter / 4), Some(12)));
}

#[test]
fn a_cancelled_download_resumes_where_it_stopped() {
    let (mut s, jobs, now) = listed(REPO);
    s.press_download();
    let sent = jobs.take();
    let [Job::Download { what, cancel }] = &sent[..] else { panic!("{sent:?}") };
    s.apply(Msg::Transfer(Event::Progress { done: 1000, total: what.total() }), now);
    s.cancel_download();
    assert!(cancel.is_cancelled() && s.is_downloading());
    s.apply(Msg::Downloaded(Err("cancelled".into())), now);
    assert!(matches!(s.transfer.as_ref().unwrap().phase, Phase::Stopped { error: None }));
    let mut snap = snapshot(None);
    snap.pending = Some((what.clone(), 1500));
    s.apply(Msg::Snapshot(Box::new(snap)), now);
    assert_eq!(s.transfer.as_ref().unwrap().done, 1500, "the disk knows better than the last report");
    s.resume_download();
    assert_eq!(s.transfer.as_ref().unwrap().done, 1500);
    assert!(
        matches!(&jobs.take()[..], [Job::Download { what: again, cancel }] if again == what && !cancel.is_cancelled())
    );
}

#[test]
fn a_stopped_download_is_not_dropped_for_another_one() {
    let (mut s, jobs, now) = listed(REPO);
    s.press_download();
    s.cancel_download();
    s.apply(Msg::Downloaded(Err("cancelled".into())), now);
    let first = s.transfer.as_ref().unwrap().what.clone();
    jobs.take();
    let Listing::Ready(offer) = &s.listing else { panic!("the versions are listed") };
    let other = (0..offer.versions.len()).find(|&i| i != offer.chosen).unwrap();
    s.choose_version(other);
    s.press_download();
    assert_eq!(s.transfer.as_ref().unwrap().what, first);
    assert!(jobs.is_empty() && s.notice.is_some());
}

#[test]
fn nothing_new_begins_while_ember_updates_itself() {
    let (mut s, jobs, now) = listed(REPO);
    s.apply(Msg::Looked(Ok(Some(Release::sample("9.0.0")))), now);
    s.press_update();
    jobs.take();
    s.press_start("A", false);
    s.press_download();
    assert!(jobs.is_empty() && matches!(s.run, Run::Idle) && s.notice.is_some());
}

#[test]
fn a_clipboard_link_does_not_replace_what_was_typed_since() {
    let (mut s, _, _) = app();
    s.open_add();
    assert!(s.clipboard_read("https://huggingface.co/owner/name"));
    s.change_model();
    s.link = TextEdit::new("other/model");
    s.clipboard_read("https://huggingface.co/owner/name");
    assert_eq!(s.link.text, "other/model");
}

#[test]
fn a_download_that_breaks_says_why_and_can_be_discarded() {
    let (mut s, jobs, now) = listed(REPO);
    s.press_download();
    jobs.take();
    s.discard_download();
    assert!(s.is_downloading() && jobs.is_empty(), "a running one is not thrown away");
    s.apply(Msg::Downloaded(Err("the disk is full".into())), now);
    assert!(
        matches!(&s.transfer.as_ref().unwrap().phase, Phase::Stopped { error: Some(e) } if e == "the disk is full")
    );
    s.discard_download();
    assert!(s.transfer.is_none() && matches!(&jobs.take()[..], [Job::Discard(_)]));
}

#[test]
fn a_finished_download_leads_to_the_page_of_its_model() {
    let (mut s, _, now) = listed(REPO);
    s.press_download();
    s.show_page(Page::Home);
    s.apply(Msg::Downloaded(Ok("Muse-IQ3_S".into())), now);
    assert!(matches!(&s.transfer.as_ref().unwrap().phase, Phase::Done(n) if n == "Muse-IQ3_S"));
    assert!(s.close_requested(), "nothing is downloading any more");
    let mut rt = window(s);
    assert_shows(&rt, "Muse is downloaded.");
    rt.click_by_role("button", "Open");
    let s = &rt.state;
    assert!(s.transfer.is_none() && s.page == Page::Home && s.selected() == Some("Muse-IQ3_S"));
}

#[test]
fn download_leads_back_to_the_first_page_and_its_end_leaves_the_picked_model() {
    let (mut s, _, now) = listed(REPO);
    s.press_download();
    assert_eq!(s.page, Page::Home);
    s.apply(Msg::Downloaded(Ok("Muse-IQ3_S".into())), now);
    assert_eq!(s.selected(), Some("A"), "Start does not change under the pointer");
    assert!(s.transfer.is_some(), "a toast offers to open it");
}

#[test]
fn a_download_left_over_from_last_time_is_offered_again() {
    let (mut s, jobs, now) = app();
    let mut snap = snapshot(None);
    snap.pending = Some((Pending { repo: REPO.into(), version: offered().remove(2) }, 77));
    s.apply(Msg::Snapshot(Box::new(snap)), now);
    assert!(matches!(s.transfer.as_ref().unwrap().phase, Phase::Stopped { error: None }));
    s.resume_download();
    assert!(matches!(&jobs.take()[..], [Job::Download { .. }]) && s.transfer.as_ref().unwrap().done == 77);
}

#[test]
fn closing_during_a_download_asks_and_quit_cancels_it() {
    let (mut s, jobs, _) = listed(REPO);
    s.press_download();
    let sent = jobs.take();
    assert!(!s.close_requested());
    assert_eq!(s.dialog, Some(Dialog::CloseWhileDownloading));
    s.dismiss_dialog();
    assert!(s.is_downloading());
    assert!(matches!(s.quit_download(), Next::Quit));
    assert!(matches!(&sent[..], [Job::Download { cancel, .. }] if cancel.is_cancelled()));
}

#[test]
fn removing_a_downloaded_model_asks_about_its_files() {
    for delete in [true, false] {
        let (mut s, jobs, _) = app();
        s.models[1].downloaded = true;
        s.remove("B");
        assert!(jobs.is_empty() && s.dialog == Some(Dialog::Remove { model: "B".into() }));
        s.confirm_remove(delete);
        assert!(
            matches!(&jobs.take()[..], [Job::Remove { model, delete_files }] if model == "B" && *delete_files == delete)
        );
    }
}

#[test]
fn download_jobs_report_progress_the_result_and_a_fresh_list() {
    let core = FakeCore::default();
    let what = Pending { repo: REPO.into(), version: offered().remove(2) };
    let msgs = run(&core, Job::Download { what: what.clone(), cancel: Cancel::default() });
    // the middle report came too soon after the first one
    assert!(
        matches!(&msgs[..], [
        Msg::Transfer(Event::Progress { .. }),
        Msg::Transfer(Event::Progress { done, total }),
        Msg::Downloaded(Ok(name)),
        Msg::Snapshot(_)
    ] if done == total && name == "New"),
        "{msgs:?}"
    );
    assert!(
        matches!(&run(&core, Job::List { repo: REPO.into() })[..], [Msg::FetchingFirst(_), Msg::Listed { found: Ok(v), .. }] if v.len() == 3)
    );
    assert!(
        matches!(&run(&core, Job::List { repo: "a/b".into() })[..], [Msg::FetchingFirst(_), Msg::Listed { found: Err(e), .. }] if e == "a/b does not exist")
    );
    assert!(matches!(run(&core, Job::Discard(what))[..], [Msg::Snapshot(_)]));
}

#[test]
fn removing_with_its_files_keeps_what_another_model_uses_and_what_ember_did_not_download() {
    let home = TempHome::new("delete");
    let first = home.model("models/owner--Muse", "Muse-Q4.gguf");
    let second = home.model("models/owner--Muse", "Muse-Q8.gguf");
    let shared = home.model("models/owner--Muse", "mmproj-Muse-F16.gguf");
    let own = home.model("elsewhere", "Mine.gguf");
    for path in [&first, &second, &own] {
        RealCore.add(path).unwrap();
    }
    crate::paths::Config::update(|c| c.models.iter_mut().for_each(|m| m.repo = Some(REPO.into()))).unwrap();
    RealCore.remove("Muse-Q4", true).unwrap();
    assert!(!first.exists() && second.exists() && shared.exists());
    RealCore.remove("Muse-Q8", true).unwrap();
    assert!(!second.exists() && !shared.exists() && !home.0.join("models/owner--Muse").exists());
    RealCore.remove("Mine", true).unwrap();
    assert!(own.exists());
}

#[test]
fn the_download_page_lists_marks_ticks_and_downloads() {
    let (s, jobs, _) = listed(REPO);
    let mut rt = window(s);
    for wanted in ["owner/Muse-GGUF", "Best fit", "leaves", "no drafter", "All 3", "13.5 GB to download"] {
        assert_shows(&rt, wanted);
    }
    assert!(rt.find("version:Q8_0").is_none(), "too big, so only under All");
    rt.click("show:all");
    rt.frame(0.5 / 60.0);
    assert_shows(&rt, "too big");
    assert!(rect(&rt, "version:IQ3_S")[1] < rect(&rt, "version:Q8_0")[1], "the best fit comes first");
    rt.click("with:images");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "12.5 GB to download");
    rt.click("download-start");
    assert!(matches!(&jobs.take()[..], [Job::Download { what, .. }] if what.version.images.is_none()));
}

#[test]
fn a_model_of_experts_bigger_than_the_card_is_offered_and_explained() {
    let mut rt = window_of(scene("versions-experts").0, MIN_SIZE);
    assert_shows(&rt, "good, uses RAM");
    assert!(rt.find("version:Q8_0").is_none(), "more than this PC has: only under All");
    rt.click("version:Q4_K_M");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Bigger than your GPU, but made for this: it should still be fast.");
    assert_shows(&rt, "of normal RAM.");
    let bars = ["version-bar", "version-ram-bar"].map(|key| rect(&rt, key));
    assert_eq!((bars[0][0], bars[0][2], bars[0][3]), (bars[1][0], bars[1][2], bars[1][3]), "one look for both");
    // the same sizes of a model that is not made of experts
    let Listing::Ready(offer) = &mut rt.state.listing else { panic!("versions are listed") };
    offer.versions.iter_mut().for_each(|v| v.experts = false);
    offer.all = true;
    rt.invalidate();
    rt.frame(2.0 / 60.0);
    assert_shows(&rt, "Too big for the memory that is free right now.");
}

#[test]
#[cfg(all(target_arch = "x86_64", not(target_os = "macos")))]
fn a_version_says_where_its_word_table_goes() {
    let mut s = scene("versions-table").0;
    s.ram = Ram { total_mib: 65_229, free_mib: 57_139 };
    s.prefs.defaults.engine = Choice::Auto;
    let mut rt = window(s);
    rt.click("version:IQ2_XXS");
    rt.frame(1.0 / 60.0);
    let share = |rt: &Runtime<AppState>| {
        let Listing::Ready(offer) = &rt.state.listing else { panic!("versions are listed") };
        rt.state.version_ram(offer.version().unwrap(), false)
    };
    let (mib, in_ram) = share(&rt);
    assert_eq!(in_ram, !cfg!(windows), "on Windows FLYX reads it from the disk");
    assert!(mib > 9000 && (mib > 19_000) == in_ram, "{mib}");
    if in_ram {
        assert_shows(&rt, "of it goes to your normal RAM.");
    }
    rt.state.prefs.defaults.engine = Choice::Llama;
    rt.invalidate();
    rt.frame(2.0 / 60.0);
    assert_shows(&rt, "of it stays on your disk and takes no memory.");
    assert_eq!(share(&rt), (0, false));
}

#[test]
fn the_main_screen_says_what_to_expect_of_a_model() {
    let mut rt = window_of(scene("idle-experts").0, MIN_SIZE);
    assert_shows(&rt, "of normal RAM. It should still be fast");
    let mut says = |words: &str, change: &dyn Fn(&mut AppState)| {
        change(&mut rt.state);
        rt.invalidate();
        rt.frame(1.0 / 60.0);
        assert_shows(&rt, words);
    };
    says("Last time: 4 tok/s, slow. A smaller version will be faster.", &|s| s.models[1].last_tps = Some(4.0));
    says("Close other programs or pick a smaller version.", &|s| {
        s.models[1].last_tps = None;
        s.ram.free_mib = 6 << 10;
    });
    says("Normal RAM is no help: this kind of model would be very slow there.", &|s| {
        s.models[1].experts = false;
        s.ram.free_mib = 20 << 10;
    });
}

#[test]
fn the_speed_of_an_answer_is_kept_and_said_in_words() {
    let (mut s, jobs, now) = app();
    s.apply(Msg::Snapshot(Box::new(snapshot(Some("A")))), now);
    jobs.take();
    let answered = |tps| Msg::Reading(Box::new(Reading { answered_tps: Some(tps), ..reading(Some("A"), None, None) }));
    s.apply(answered(50.0), now);
    assert!(matches!(&jobs.take()[..], [Job::RememberSpeed { model, tps: 50.0 }] if model == "A"));
    s.apply(answered(52.0), now);
    assert!(jobs.take().is_empty(), "about the same");
    s.apply(answered(14.0), now);
    assert_eq!(jobs.take().len(), 1);
    // B was started from the command line: its speed is not A's
    let mut other = reading(Some("B"), None, None);
    other.answered_tps = Some(90.0);
    other.running.as_mut().unwrap().pid += 1;
    s.apply(Msg::Reading(Box::new(other)), now);
    assert!(!jobs.take().iter().any(|job| matches!(job, Job::RememberSpeed { .. })));
    assert_eq!(s.models[0].last_tps, Some(14.0));
    assert_eq!([24.6, 14.0, 7.4].map(Pace::of), [Pace::Fast, Pace::Usable, Pace::Slow]);
}

#[test]
fn versions_that_fit_come_first_and_too_big_ones_last() {
    let (s, _) = scene("versions-drafter");
    let Listing::Ready(offer) = &s.listing else { panic!("versions are listed") };
    let order: Vec<&str> =
        s.version_order(&offer.versions).into_iter().map(|i| offer.versions[i].label.as_str()).collect();
    assert_eq!(order, ["IQ3_S", "IQ4_XS", "Q3_K_M", "IQ3_XXS", "IQ2_M", "Q8_0", "Q6_K", "Q4_K_M"]);
}

/// The owner's PC on 2026-12-24: 2.5 GB held by other programs, and 20 versions to choose from.
fn versions_beside_busy_programs() -> AppState {
    let (mut s, _, now) = app();
    s.show_page(Page::Add);
    s.gpu = Some(Gpu { name: "RTX 4080 SUPER".into(), total_mib: 16380, used_mib: 2590, driver: "591.44".into() });
    s.link = rune::TextEdit::new(REPO);
    s.look_up();
    let sizes = [("Q4_K_M", 16_180), ("Q3_K_M", 13_005), ("IQ3_S", 11_944), ("IQ3_XXS", 10_650)];
    let small = (0..16).map(|i| (format!("IQ2_{i}"), 9_400 - i * 100));
    let versions = sizes.map(|(label, mib)| (label.to_string(), mib)).into_iter().chain(small);
    let versions = versions.map(|(label, mib)| Version {
        files: vec![file(&format!("Muse-{label}.gguf"), mib)],
        label,
        images: Some(file("mmproj-Muse.gguf", 3671)),
        drafter: Some(file("dflash-Muse.gguf", 1501)),
        experts: false,
        table: 0,
    });
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(versions.collect()) }, now);
    s
}

#[test]
fn a_version_that_only_fits_alone_is_chosen_without_its_drafter() {
    let mut rt = window(versions_beside_busy_programs());
    assert_eq!(chosen(&rt.state), "IQ3_XXS");
    rt.click("version:Q3_K_M");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Leaves 0.3 GB free of 16.0 GB.");
    assert_shows(&rt, "Without the drafter: there is no safe room for both.");
    rt.click("with:drafter");
    rt.frame(2.0 / 60.0);
    assert_shows(&rt, "That is 1.7 GB more than your card has free. It fits without the drafter.");
    rt.click("version:IQ3_XXS");
    rt.frame(3.0 / 60.0);
    let Listing::Ready(offer) = &rt.state.listing else { panic!("versions are listed") };
    assert!(offer.drafter, "back on where it fits");
}

/// A card of 8 GB: the small versions of a model of experts run with normal RAM, and one that is
/// too big says how much RAM it is about.
#[test]
fn a_small_card_offers_what_runs_with_ram_and_says_how_much_is_missing() {
    let rt = window(scene("versions-small-card").0);
    let Listing::Ready(offer) = &rt.state.listing else { panic!("versions are listed") };
    let room = rt.state.room().unwrap();
    let fits = |label: &str| crate::fit::of(offer.versions.iter().find(|v| v.label == label).unwrap(), &room);
    assert_eq!((fits("IQ2_XXS"), fits("IQ2_XS"), fits("IQ3_S")), (Fit::Shared, Fit::Shared, Fit::TooBig));
    let best = rt.state.best_of(&offer.versions).map(|i| offer.versions[i].label.as_str());
    assert_eq!(best, Some("IQ2_XS"), "the largest that runs well");
    let wanted = "of free normal RAM, and you have 15.6 GB. Close other programs or pick a smaller version.";
    assert!(
        rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.ends_with(wanted))),
        "the reason is not shown"
    );
}

/// The owner's PC, later the same day: a little less room, and `Q2_K` was called the best fit.
#[test]
fn the_best_fit_is_not_a_much_smaller_version_for_the_sake_of_the_drafter() {
    let mut s = versions_beside_busy_programs();
    let mut offered = match &s.listing {
        Listing::Ready(offer) => offer.versions.clone(),
        other => panic!("no versions: {other:?}"),
    };
    offered[4].files[0].size = 10_240 << 20;
    s.gpu.as_mut().unwrap().used_mib = 2830;
    let best = s.best_of(&offered).unwrap();
    assert_eq!((offered[best].label.as_str(), s.takes_drafter(&offered[best])), ("IQ3_S", false));
    assert!(s.takes_drafter(&offered[4]), "a smaller one has room for it");
}

#[test]
fn the_versions_switch_shows_its_words_whole_with_twenty_versions() {
    let rt = window_of(versions_beside_busy_programs(), MIN_SIZE);
    for words in ["Runs well", "All 20"] {
        let cut = rt.elements().iter().filter(|e| e.text.as_deref() == Some(words)).any(|e| e.text_cut);
        assert_shows(&rt, words);
        assert!(!cut, "{words}");
    }
}

#[test]
fn the_choice_stays_in_reach_in_the_smallest_window() {
    let (s, _) = scene("versions-drafter");
    let mut rt = window_of(s, MIN_SIZE);
    for key in ["with:images", "with:drafter", "version-bar", "leaves", "download-start", "change-model"] {
        assert!(inside_the_smallest_window(rect(&rt, key)), "{key}");
    }
    assert_shows(&rt, "16.7 GB to download");
    assert_shows(&rt, "Leaves 1.0 GB free of 16.0 GB.");
    rt.click("with:drafter");
    rt.frame(1.0 / 60.0);
    assert_shows(&rt, "Leaves 2.9 GB free of 16.0 GB.");
}

#[test]
fn hiding_the_versions_that_are_too_big_never_hides_the_chosen_one() {
    let (mut s, _, _) = listed("https://huggingface.co/owner/Muse-GGUF/blob/main/Muse-Q8_0.gguf");
    assert!(matches!(&s.listing, Listing::Ready(offer) if offer.all), "the linked file is too big");
    s.show_all_versions(false);
    assert_eq!(chosen(&s), "IQ3_S");
    s.show_all_versions(true);
    assert_eq!(chosen(&s), "IQ3_S");
}

#[test]
fn a_second_download_waits_for_the_first() {
    let (mut s, _) = scene("downloading");
    s.show_page(Page::Add);
    let rt = window(s);
    assert!(is_disabled(&rt, "download-start"));
    assert_shows(&rt, "Another download is running");
}

#[test]
fn a_notice_never_covers_a_button() {
    let start = "start:Muse-Glimmer-1.5-30B-Uncensored-IQ3_S";
    let screens: [(&str, &[&str]); 3] = [
        ("versions-drafter", &["download-start", "with:images"]),
        ("downloading", &[start, "transfer:cancel"]),
        ("running", &["stop", "copy-url"]),
    ];
    for size in [SIZE, MIN_SIZE] {
        for (name, keys) in screens {
            let (mut s, _) = scene(name);
            s.say("Stopped. 13.8 GB of GPU memory is free again.".into());
            let rt = window_of(s, size);
            for key in keys {
                assert!(!overlap(rect(&rt, "notice"), rect(&rt, key)), "{name}: {key}");
            }
        }
    }
}

#[test]
fn pasting_a_name_asks_for_its_versions_at_once_and_other_text_waits() {
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.click("page:add");
    rt.frame(1.0 / 60.0);
    rt.frame(2.0 / 60.0);
    rt.paste("owner/");
    rt.frame(3.0 / 60.0);
    assert_eq!(rt.state.link.text, "owner/");
    assert!(jobs.is_empty() && rt.state.listing == Listing::Empty);
    rt.paste(" owner/Muse-GGUF\n");
    rt.frame(4.0 / 60.0);
    assert_eq!(rt.state.link.text, "owner/Muse-GGUF");
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO), "{:?}", rt.state.listing);
}

#[test]
fn the_download_shows_under_start_and_cancels() {
    let (s, _) = scene("downloading");
    let mut rt = window(s);
    assert_shows(&rt, "Q8_0 · 3.8 of 12.4 GB · 48.3 MB/s · 4 min left");
    rt.click("transfer:cancel");
    assert!(matches!(rt.state.transfer.as_ref().unwrap().phase, Phase::Cancelling));
}

#[test]
fn small_files_are_shown_in_megabytes() {
    let mut small = offered();
    small.truncate(1);
    small[0].files[0].size = 84 << 20;
    let (mut s, _, now) = app();
    s.show_page(Page::Add);
    s.link = rune::TextEdit::new(REPO);
    s.look_up();
    s.apply(Msg::Listed { repo: REPO.into(), found: Ok(small) }, now);
    assert_shows(&window(s), "84 MB");
}

#[test]
fn a_model_that_cannot_be_listed_says_why() {
    let (s, _) = scene("download-error");
    assert_shows(&window(s), "has no GGUF model files");
}

/// Answers the window's one question about the clipboard. Focus changes and answers arrive with
/// the next frame, at `now` and after it.
#[track_caller]
fn hold_on_the_clipboard(rt: &mut Runtime<AppState>, text: &str, now: f64) {
    rt.frame(now);
    let asked = rt.take_clipboard_read_requests();
    let [request] = &asked[..] else { panic!("{} questions about the clipboard", asked.len()) };
    assert!(rt.complete_clipboard_read(request.id, rune::ClipboardContent::from(text.to_string())));
    rt.frame(now + 0.1);
}

fn leave_and_come_back(rt: &mut Runtime<AppState>, now: f64) {
    rt.window_focus(false);
    rt.frame(now);
    rt.window_focus(true);
}

#[test]
fn a_link_copied_in_the_browser_is_picked_up_when_the_window_comes_back() {
    let link = "https://huggingface.co/owner/Muse-GGUF";
    let (s, jobs, _) = app();
    let mut rt = window(s);
    rt.click("page:add");
    hold_on_the_clipboard(&mut rt, "a password", 1.0);
    assert!(jobs.is_empty() && rt.state.listing == Listing::Empty);
    leave_and_come_back(&mut rt, 2.0);
    hold_on_the_clipboard(&mut rt, link, 3.0);
    assert!(matches!(&jobs.take()[..], [Job::List { repo }] if repo == REPO));
    // "Change", and back with the same link still copied: it is not looked up again by itself
    rt.state.change_model();
    leave_and_come_back(&mut rt, 4.0);
    hold_on_the_clipboard(&mut rt, link, 5.0);
    assert!(jobs.is_empty());
    // but "Add a model" pressed anew starts from the clipboard
    rt.state.show_page(Page::Home);
    rt.frame(6.0);
    rt.click("page:add");
    hold_on_the_clipboard(&mut rt, link, 7.0);
    assert_eq!(jobs.take().len(), 1);
}
