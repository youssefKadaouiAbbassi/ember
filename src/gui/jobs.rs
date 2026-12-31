//! Runs one job against the core, off the window's thread, and reports back in messages.

use super::core::Core;
use super::state::{Job, Msg};
use crate::events::Event;
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Lines of the engine's log shown with a failure.
const LOG_LINES: usize = 12;

/// A download reports after every piece: this passes on five a second, and always the last one.
fn paced(send: impl Fn(Event)) -> impl Fn(Event) {
    let last = Cell::new(None::<Instant>);
    move |event| {
        if let Event::Progress { done, total } = event
            && done < total
        {
            if last.get().is_some_and(|at| at.elapsed() < Duration::from_millis(200)) {
                return;
            }
            last.set(Some(Instant::now()));
        }
        send(event);
    }
}

/// Every job the window waits for ends in at least one message. It does not wait for a start that
/// was cancelled: the stop that cancelled it reports.
pub fn run_job(core: &dyn Core, job: Job, send: &dyn Fn(Msg)) {
    let failed = |e: anyhow::Error| Msg::Failed(format!("{e:#}"));
    let snapshot = || send(core.snapshot().map_or_else(failed, |s| Msg::Snapshot(Box::new(s))));
    // what a change left behind is read again, also when it failed
    let changed = |done: anyhow::Result<()>| {
        if let Err(e) = done {
            send(failed(e));
        }
        snapshot();
    };
    let stop = || match core.stop() {
        Ok(stopped) => send(Msg::Stopped(stopped)),
        Err(e) => {
            send(Msg::StopFailed(format!("{e:#}")));
            snapshot();
        }
    };
    match job {
        Job::Refresh => snapshot(),
        Job::Tick => send(Msg::Reading(Box::new(core.reading()))),
        Job::Watch => send(if core.is_running() { Msg::StillRunning } else { Msg::Reading(Box::new(core.reading())) }),
        Job::Log => send(Msg::Log(core.log_tail(LOG_LINES))),
        Job::Add(path) => send(Msg::Added(core.add(&path).map_err(|e| format!("{e:#}")))),
        Job::Choose { model, own } => changed(core.choose(&model, own)),
        Job::SetPrefs(prefs) => changed(core.set_prefs(&prefs)),
        Job::CompareAgain(model) => changed(core.compare_again(&model)),
        Job::LookForEngine(kind) => {
            send(Msg::EngineLooked(kind, core.newer_engine(kind).map_err(|e| format!("{e:#}"))));
        }
        Job::UpdateEngine { kind, unasked } => {
            let forward = paced(|event| send(Msg::FetchingEngine(kind, event)));
            send(Msg::EngineUpdated(kind, core.update_engine(kind, unasked, &forward).map_err(|e| format!("{e:#}"))));
            snapshot();
        }
        Job::RememberSpeed { model, tps } => {
            // only a note for later: not worth a word when it cannot be written
            core.remember_speed(&model, tps).ok();
        }
        Job::Remove { model, delete_files } => changed(core.remove(&model, delete_files)),
        Job::Start { model, without_draft, cancel } => {
            let forward = paced(|event| send(Msg::Event(event)));
            match core.start(&model, without_draft, &cancel, &forward) {
                // another start may be under way by now, and must not take this for its own end
                _ if cancel.cancelled_here() => snapshot(),
                Ok(started) => {
                    let running = started.state.clone();
                    send(Msg::Started(Box::new(started)));
                    match core.link_opencode(&running) {
                        Ok(None) => {}
                        Ok(Some(words)) => send(Msg::Say(words)),
                        Err(e) => send(Msg::Say(format!("opencode could not be set up: {e:#}"))),
                    }
                    // how the engines did with it is new
                    snapshot();
                }
                Err(e) => send(Msg::StartFailed { error: format!("{e:#}"), log: core.log_tail(LOG_LINES) }),
            }
        }
        Job::FindDrafter { model, cancel } => {
            let forward = paced(|event| send(Msg::Event(event)));
            let done = core.find_drafter(&model, &cancel, &forward).map_err(|e| format!("{e:#}"));
            if cancel.cancelled_here() {
                // its downloads are deleted by now, so the window may close
                stop();
            } else {
                send(Msg::DrafterFound(done));
            }
            snapshot();
        }
        Job::List { repo } => {
            if core.fetch_engine_to_see_gpu(&paced(|event| send(Msg::FetchingFirst(event)))) {
                snapshot();
            }
            let found = core.versions(&repo).map_err(|e| format!("{e:#}"));
            send(Msg::Listed { repo, found });
        }
        Job::Download { what, cancel } => {
            let forward = paced(|event| send(Msg::Transfer(event)));
            let done = core.download(&what, &cancel, &forward).map_err(|e| format!("{e:#}"));
            send(Msg::Downloaded(done));
            snapshot();
        }
        Job::Discard(what) => changed(core.discard(&what)),
        Job::LookForUpdate => send(Msg::Looked(core.newer().map_err(|e| format!("{e:#}")))),
        Job::Update(to) => {
            let forward = paced(|event| send(Msg::Updating(event)));
            send(Msg::UpdateStarted(core.update(&to, &forward).map_err(|e| format!("{e:#}"))));
        }
        Job::Halt => {
            // should it live on, the stop at the end of the search says why
            core.stop().ok();
        }
        Job::Stop => stop(),
    }
}
