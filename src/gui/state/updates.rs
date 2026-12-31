//! Newer versions of ember and of the engines: looking for them, offering and installing them.

use super::{AppState, Job, Listing, Over, Page, Run, percent_of};
use crate::engine::Newer;
use crate::events::Event;
use crate::http::first_line;
use crate::paths::Kind;

/// What is known of a newer version, of ember itself or of an engine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Update<T> {
    #[default]
    Unknown,
    /// "Check for updates" was pressed and the answer is on its way.
    Looking,
    /// There was nothing newer when ember last looked.
    Newest,
    Ready(T),
    Fetching {
        to: T,
        percent: u64,
    },
}

impl<T> Update<T> {
    /// Takes in what a look found. What to say when the look was asked for and found nothing to offer.
    pub(super) fn looked(&mut self, found: Result<Option<T>, String>, what: &str) -> Option<String> {
        // ember also looks by itself; then only a newer version is worth a word
        let asked = matches!(self, Update::Looking);
        let words = match &found {
            _ if matches!(self, Update::Fetching { .. }) => return None,
            Ok(Some(_)) => None,
            Ok(None) => Some(format!("{what} is up to date.")),
            Err(why) => Some(format!("Could not look for updates: {}", first_line(why))),
        };
        match found {
            Ok(Some(newer)) => *self = Update::Ready(newer),
            Ok(None) => *self = Update::Newest,
            Err(_) if asked => *self = Update::Unknown,
            Err(_) => {}
        }
        words.filter(|_| asked)
    }
    pub(super) fn progress(&mut self, event: &Event) {
        if let (Update::Fetching { percent, .. }, Event::Progress { done, total }) = (self, event) {
            *percent = percent_of(*done, *total);
        }
    }
}

impl<T: Clone> Update<T> {
    /// The download failed: it can be tried again.
    pub(super) fn failed(&mut self) {
        if let Update::Fetching { to, .. } = self {
            *self = Update::Ready(to.clone());
        }
    }
}

/// One of the engines, as far as the window knows it.
#[derive(Default)]
pub struct Engine {
    /// The build in use, once there is one.
    pub name: Option<String>,
    pub update: Update<Newer>,
    /// Its last update failed. The next automatic one waits for the next look.
    pub failed: bool,
}

/// The version in an engine's name: `b13805` of `b13805-cuda13.5`, `0.4.3` of `flyx-0.4.3`.
pub fn engine_version(kind: Kind, name: &str) -> &str {
    match kind {
        Kind::Llama => name.split('-').next().unwrap_or(name),
        Kind::Flyx => name.strip_prefix("flyx-").unwrap_or(name),
    }
}

/// The engine and its version, for a person.
pub fn engine_words((kind, name): (Kind, &str)) -> String {
    format!("{} {}", kind.name(), engine_version(kind, name)).trim_end().to_string()
}

impl AppState {
    /// Looks for a newer ember and a newer engine, without a word when there is none.
    pub fn look_for_updates(&self) {
        // a look clears what is left of an update, so never beside one
        if !matches!(self.update, Update::Fetching { .. }) {
            self.send(Job::LookForUpdate);
        }
        self.send(Job::LookForEngine(Kind::Llama));
        self.send(Job::LookForEngine(Kind::Flyx));
    }

    pub fn engine(&self, kind: Kind) -> &Engine {
        match kind {
            Kind::Llama => &self.llama,
            Kind::Flyx => &self.flyx,
        }
    }

    pub(super) fn engine_mut(&mut self, kind: Kind) -> &mut Engine {
        match kind {
            Kind::Llama => &mut self.llama,
            Kind::Flyx => &mut self.flyx,
        }
    }

    /// The setup closes ember, so nothing may be under way that this would cut off. A running
    /// model is not: it goes on, and the new ember finds it.
    pub fn can_update(&self) -> bool {
        let fetching = |kind| matches!(self.engine(kind).update, Update::Fetching { .. });
        let looking = matches!(self.listing, Listing::Loading { .. });
        !self.is_downloading() && !looking && !self.is_busy() && !fetching(Kind::Llama) && !fetching(Kind::Flyx)
    }

    /// Something newer waits in the settings, ember or an engine.
    pub fn has_update(&self) -> bool {
        let waits = |kind| matches!(self.engine(kind).update, Update::Ready(_));
        matches!(self.update, Update::Ready(_)) || waits(Kind::Llama) || waits(Kind::Flyx)
    }

    /// Installs what may update by itself, one thing after the other, while no model is in use. ember
    /// comes first, but it opens again: not while something is being chosen or typed.
    pub(super) fn update_unasked(&mut self) {
        if !matches!(self.run, Run::Idle | Run::Failed { .. }) || !self.can_update() {
            return;
        }
        let untried = matches!(&self.update, Update::Ready(to) if self.tried.as_ref() != Some(&to.version));
        let undisturbed =
            self.page != Page::Add && self.over == Over::Nothing && self.dialog.is_none() && !self.picker.is_open();
        if self.prefs.auto_update && untried && undisturbed {
            self.press_update();
        }
        if matches!(self.update, Update::Fetching { .. }) {
            return;
        }
        let waits = |kind: &Kind| {
            let engine = self.engine(*kind);
            self.prefs.auto_engines.contains(kind)
                && !engine.failed
                && matches!(&engine.update, Update::Ready(newer) if newer.unasked)
        };
        if let Some(kind) = [Kind::Llama, Kind::Flyx].into_iter().find(waits) {
            self.fetch_engine(kind, true);
        }
    }

    pub fn press_update(&mut self) {
        if let Update::Ready(to) = &self.update
            && self.can_update()
        {
            let to = to.clone();
            self.send(Job::Update(to.clone()));
            self.update = Update::Fetching { to, percent: 0 };
        }
    }

    /// ember is about to be replaced: nothing new may begin. Says so.
    pub(super) fn held_by_update(&mut self) -> bool {
        let held = matches!(self.update, Update::Fetching { .. });
        if held {
            self.notice = Some("ember is updating itself and opens again in a moment.".into());
        }
        held
    }

    pub fn update_engine(&mut self, kind: Kind) {
        if !self.held_by_update() {
            self.fetch_engine(kind, false);
        }
    }

    fn fetch_engine(&mut self, kind: Kind, unasked: bool) {
        let engine = self.engine_mut(kind);
        if let Update::Ready(to) = &engine.update {
            engine.update = Update::Fetching { to: to.clone(), percent: 0 };
            self.send(Job::UpdateEngine { kind, unasked });
        }
    }

    pub(super) fn engine_updated(&mut self, kind: Kind, done: Result<String, String>) {
        let engine = self.engine_mut(kind);
        engine.failed = done.is_err();
        match done {
            Ok(_) => engine.update = Update::Newest,
            Err(_) => engine.update.failed(),
        }
        self.notice = Some(match done {
            Ok(name) if matches!(self.run, Run::Running { .. }) => {
                format!("Updated to {}. It counts from the next start.", engine_words((kind, &name)))
            }
            Ok(name) => format!("Updated to {}.", engine_words((kind, &name))),
            Err(why) => format!("{} could not be updated: {}", kind.name(), first_line(&why)),
        });
    }

    /// "Check for updates".
    pub fn press_look_for_update(&mut self) {
        if matches!(self.update, Update::Unknown | Update::Newest) {
            self.update = Update::Looking;
            self.send(Job::LookForUpdate);
        }
    }

    /// The same for an engine.
    pub fn press_look_for_engine(&mut self, kind: Kind) {
        let update = &mut self.engine_mut(kind).update;
        if matches!(update, Update::Unknown | Update::Newest) {
            *update = Update::Looking;
            self.send(Job::LookForEngine(kind));
        }
    }
}
