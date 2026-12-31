//! The jobs against a fake core.

use super::*;

#[test]
fn a_start_job_forwards_events_then_the_result() {
    let core = FakeCore::default();
    *core.start.lock().unwrap() = Some(Ok(started("A")));
    let msgs = run(&core, Job::Start { model: "A".into(), without_draft: true, cancel: Cancel::default() });
    assert!(matches!(
        &msgs[..],
        [
            Msg::Event(Event::Step(Step::LoadingModel)),
            Msg::Event(Event::Step(Step::Ready)),
            Msg::Started(_),
            Msg::Say(_),
            Msg::Snapshot(_)
        ]
    ));
    assert_eq!(*core.calls.lock().unwrap(), ["start A true", "link A", "snapshot"]);
}

#[test]
fn a_failed_start_job_carries_the_log_tail() {
    let core = FakeCore::default();
    *core.start.lock().unwrap() = Some(Err("the engine stopped while loading".into()));
    let msgs = run(&core, Job::Start { model: "A".into(), without_draft: false, cancel: Cancel::default() });
    assert!(matches!(msgs.last(), Some(Msg::StartFailed { error, log })
        if error == "the engine stopped while loading" && log == "last lines"));
}

#[test]
fn a_cancelled_start_is_not_taken_for_the_end_of_the_next_one() {
    let core = FakeCore::default();
    *core.start.lock().unwrap() = Some(Err("starting was cancelled".into()));
    let cancel = Cancel::default();
    cancel.cancel();
    let msgs = run(&core, Job::Start { model: "A".into(), without_draft: false, cancel });
    assert!(!msgs.iter().any(|m| matches!(m, Msg::StartFailed { .. } | Msg::Started(_))));
}

#[test]
fn in_the_tray_only_the_engine_is_looked_for() {
    let core = FakeCore::default();
    assert!(matches!(run(&core, Job::Watch)[..], [Msg::Reading(_)]), "gone: the window needs to know");
    *core.start.lock().unwrap() = Some(Ok(started("A")));
    assert!(matches!(run(&core, Job::Watch)[..], [Msg::StillRunning]));
    assert_eq!(*core.calls.lock().unwrap(), ["reading"]);
}

#[test]
fn every_other_job_ends_in_a_message() {
    let core = FakeCore::default();
    assert!(matches!(run(&core, Job::Refresh)[..], [Msg::Snapshot(_)]));
    assert!(matches!(run(&core, Job::Tick)[..], [Msg::Reading(_)]));
    assert!(matches!(run(&core, Job::Stop)[..], [Msg::Stopped(_)]));
    assert!(matches!(&run(&core, Job::Log)[..], [Msg::Log(l)] if l == "last lines"));
    assert!(matches!(&run(&core, Job::Add("/x.gguf".into()))[..], [Msg::Added(Err(e))] if e == "not a chat model"));
    assert!(matches!(run(&core, Job::Remove { model: "A".into(), delete_files: true })[..], [Msg::Snapshot(_)]));
    let choice = Job::Choose { model: "A".into(), own: Own::Drafter(None) };
    assert!(matches!(run(&core, choice)[..], [Msg::Snapshot(_)]));
    let prefs = Prefs { vram_cap_mib: Some(8192), ..Prefs::default() };
    assert!(matches!(run(&core, Job::SetPrefs(prefs))[..], [Msg::Snapshot(_)]));
    let fetched = run(&core, Job::UpdateEngine { kind: Kind::Llama, unasked: false });
    assert!(
        matches!(&fetched[..], [Msg::FetchingEngine(..), Msg::EngineUpdated(_, Ok(_)), Msg::Snapshot(_)]),
        "{fetched:?}"
    );
    assert_eq!(
        core.calls.lock().unwrap()[3..],
        [
            "add /x.gguf",
            "remove A true",
            "snapshot",
            "choose A Drafter(None)",
            "snapshot",
            "prefs Some(8192)",
            "snapshot",
            "snapshot"
        ]
    );
}
