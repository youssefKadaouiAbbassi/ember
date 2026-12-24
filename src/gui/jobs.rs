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

/// Every job the window waits for ends in at least one message.
pub fn run_job(core: &dyn Core, job: Job, send: &dyn Fn(Msg)) {
    let failed = |e: anyhow::Error| Msg::Failed(format!("{e:#}"));
    let snapshot = || send(core.snapshot().map_or_else(failed, |s| Msg::Snapshot(Box::new(s))));
    match job {
        Job::Refresh => snapshot(),
        Job::Tick => send(Msg::Reading(core.reading())),
        Job::Log => send(Msg::Log(core.log_tail(LOG_LINES))),
        Job::Add(path) => send(Msg::Added(core.add(&path).map_err(|e| format!("{e:#}")))),
        Job::SetCompanions { model, images, drafter } => {
            if let Err(e) = core.set_companions(&model, images, drafter) {
                send(failed(e));
            }
            snapshot();
        }
        Job::SetContext { model, ctx } => {
            if let Err(e) = core.set_context(&model, ctx) {
                send(failed(e));
            }
            snapshot();
        }
        Job::Remove { model, delete_files } => {
            if let Err(e) = core.remove(&model, delete_files) {
                send(failed(e));
            }
            snapshot();
        }
        Job::Start { model, without_draft, cancel } => {
            let forward = paced(|event| send(Msg::Event(event)));
            match core.start(&model, without_draft, &cancel, &forward) {
                Ok(started) => {
                    let running = started.state.clone();
                    send(Msg::Started(Box::new(started)));
                    match core.link_opencode(&running) {
                        Ok(None) => {}
                        Ok(Some(words)) => send(Msg::Say(words)),
                        Err(e) => send(Msg::Say(format!("opencode could not be set up: {e:#}"))),
                    }
                }
                Err(e) => send(Msg::StartFailed { error: format!("{e:#}"), log: core.log_tail(LOG_LINES) }),
            }
        }
        Job::List { repo } => {
            let found = core.versions(&repo).map_err(|e| format!("{e:#}"));
            send(Msg::Listed { repo, found });
        }
        Job::Download { what, cancel } => {
            let forward = paced(|event| send(Msg::Transfer(event)));
            let done = core.download(&what, &cancel, &forward).map_err(|e| format!("{e:#}"));
            send(Msg::Downloaded(done));
            snapshot();
        }
        Job::Discard(what) => {
            if let Err(e) = core.discard(&what) {
                send(failed(e));
            }
            snapshot();
        }
        // offline, or GitHub is busy: the next opening asks again
        Job::LookForUpdate => {
            if let Ok(Some(newer)) = core.newer() {
                send(Msg::Newer(newer));
            }
        }
        Job::Update(to) => {
            let forward = paced(|event| send(Msg::Updating(event)));
            send(Msg::UpdateStarted(core.update(&to, &forward).map_err(|e| format!("{e:#}"))));
        }
        Job::Stop => match core.stop() {
            Ok(stopped) => send(Msg::Stopped(stopped)),
            Err(e) => {
                send(failed(e));
                snapshot();
            }
        },
    }
}
