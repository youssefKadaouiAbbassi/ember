//! Runs one job against the core, off the window's thread, and reports back in messages.
#![cfg_attr(not(test), expect(dead_code, reason = "wired to the window with the views, in the next commit"))]

use super::core::Core;
use super::state::{Job, Msg};
use crate::events::Event;
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Lines of the engine's log shown with a failure.
const LOG_LINES: usize = 12;

/// Every job ends in at least one message, so the window never waits for nothing.
pub fn run_job(core: &dyn Core, job: Job, send: &dyn Fn(Msg)) {
    let failed = |e: anyhow::Error| Msg::Failed(format!("{e:#}"));
    let snapshot = || send(core.snapshot().map_or_else(failed, Msg::Snapshot));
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
        Job::Remove(model) => {
            if let Err(e) = core.remove(&model) {
                send(failed(e));
            }
            snapshot();
        }
        Job::Start { model, without_draft, cancel } => {
            // a download reports after every piece: pass on ten a second, and always the last one
            let last = Cell::new(None::<Instant>);
            let forward = |event: Event| {
                if let Event::Progress { done, total } = event
                    && done < total
                {
                    if last.get().is_some_and(|at| at.elapsed() < Duration::from_millis(100)) {
                        return;
                    }
                    last.set(Some(Instant::now()));
                }
                send(Msg::Event(event));
            };
            match core.start(&model, without_draft, &cancel, &forward) {
                Ok(started) => send(Msg::Started(Box::new(started))),
                Err(e) => send(Msg::StartFailed { error: format!("{e:#}"), log: core.log_tail(LOG_LINES) }),
            }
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
