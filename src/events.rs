//! What a long core operation reports while it runs, and how it is told to stop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    FetchingEngine,
    LoadingModel,
    /// Which of how many engines is being timed, from 1.
    ComparingEngines {
        at: usize,
        of: usize,
    },
    Ready,
    FindingDrafters,
    FetchingDrafters,
    /// Which of how many is being measured, from 1.
    TestingDrafter {
        at: usize,
        of: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Step(Step),
    /// The file the `Progress` events that follow are about.
    File(String),
    /// Bytes of the current download; `total` is 0 while the size is unknown.
    Progress {
        done: u64,
        total: u64,
    },
    /// A line for the person to read.
    Note(String),
}

/// Shared between whoever asked for an operation and the operation itself.
#[derive(Clone, Default, Debug)]
pub struct Cancel(Arc<Flags>);

#[derive(Default, Debug)]
struct Flags {
    cancel: AtomicBool,
    skip: AtomicBool,
}

impl Cancel {
    pub fn cancel(&self) {
        self.0.cancel.store(true, Ordering::Relaxed);
    }
    /// Ends only the part of the operation that can be left out.
    pub fn skip(&self) {
        self.0.skip.store(true, Ordering::Relaxed);
    }
    /// What is under way has to end now.
    pub fn is_cancelled(&self) -> bool {
        self.0.cancel.load(Ordering::Relaxed) || self.0.skip.load(Ordering::Relaxed)
    }
    /// It ended because of `skip`, and the operation goes on from here.
    pub fn take_skip(&self) -> bool {
        self.0.skip.swap(false, Ordering::Relaxed) && !self.0.cancel.load(Ordering::Relaxed)
    }
}
