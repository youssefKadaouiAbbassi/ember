//! What a long core operation reports while it runs, and how it is told to stop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    FetchingEngine,
    LoadingModel,
    Ready,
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
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    #[cfg_attr(not(test), expect(dead_code, reason = "the window is the first caller; it arrives with gui::state"))]
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
