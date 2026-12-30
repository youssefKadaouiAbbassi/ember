//! Finding a model on Hugging Face, choosing one of its versions and downloading it.

use super::{AppState, Job, Next, Over, Page, percent_of};
use crate::events::{Cancel, Event};
use crate::fit::Fit;
use crate::gui::core::ModelInfo;
use crate::hf::{self, Pending, Version};
use rune::TextEdit;
use std::time::{Duration, Instant};

/// What the Add page knows of the model asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Listing {
    Empty,
    /// `engine` is how far the engine is, in percent, when it had to be fetched first.
    Loading {
        repo: String,
        file: Option<String>,
        engine: Option<u64>,
    },
    Ready(Offer),
    Failed(String),
}

impl Listing {
    pub(super) fn progress(&mut self, event: &Event) {
        if let (Listing::Loading { engine, .. }, Event::Progress { done, total }) = (self, event) {
            *engine = Some(percent_of(*done, *total)).filter(|percent| *percent < 100);
        }
    }
}

/// The versions of one model, and what is chosen among them.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub repo: String,
    pub versions: Vec<Version>,
    pub chosen: usize,
    pub images: bool,
    pub drafter: bool,
    /// Versions that are too big are listed too.
    pub all: bool,
}

impl Offer {
    pub fn version(&self) -> Option<&Version> {
        self.versions.get(self.chosen)
    }

    /// The chosen version with only the ticked companions.
    pub(super) fn wanted(&self) -> Option<Pending> {
        let v = self.version()?;
        let version = Version {
            label: v.label.clone(),
            files: v.files.clone(),
            images: v.images.clone().filter(|_| self.images),
            drafter: v.drafter.clone().filter(|_| self.drafter),
            experts: v.experts,
            table: v.table,
        };
        Some(Pending { repo: self.repo.clone(), version })
    }
}

#[derive(Clone, Debug)]
pub enum Phase {
    Active(Cancel),
    /// Cancel was pressed and the download has not ended yet.
    Cancelling,
    /// Cancelled, interrupted or left over from the last time: it can go on from where it is.
    Stopped {
        error: Option<String>,
    },
    /// Registered under this name.
    Done(String),
}

/// The one download, shown under Start.
#[derive(Clone, Debug)]
pub struct Transfer {
    pub what: Pending,
    pub phase: Phase,
    pub done: u64,
    pub total: u64,
    /// Bytes per second over the last few seconds.
    pub speed: Option<u64>,
    /// When each recent progress report arrived, oldest first.
    pub(super) seen: Vec<(Instant, u64)>,
}

impl Transfer {
    pub fn new(what: Pending, phase: Phase, done: u64) -> Transfer {
        Transfer { total: what.total(), what, phase, done, speed: None, seen: Vec::new() }
    }

    pub(super) fn progress(&mut self, done: u64, now: Instant) {
        const WINDOW: Duration = Duration::from_secs(5);
        self.done = done;
        self.seen.retain(|(at, _)| now.saturating_duration_since(*at) <= WINDOW);
        self.seen.push((now, done));
        if let Some((at, before)) = self.seen.first() {
            let millis = u64::try_from(now.saturating_duration_since(*at).as_millis()).unwrap_or(u64::MAX);
            // too short a stretch gives a figure that jumps about
            if millis >= 1000 {
                self.speed = Some(done.saturating_sub(*before) * 1000 / millis);
            }
        }
    }

    pub fn seconds_left(&self) -> Option<u64> {
        let speed = self.speed.filter(|s| *s > 0)?;
        Some(self.total.saturating_sub(self.done).div_ceil(speed))
    }

    /// It is using the network now.
    pub fn is_active(&self) -> bool {
        match self.phase {
            Phase::Active(_) | Phase::Cancelling => true,
            Phase::Stopped { .. } | Phase::Done(_) => false,
        }
    }
}

impl AppState {
    /// Asks once what else there is to download for the model in the picker.
    pub(super) fn look_for_companions(&mut self) {
        let Some(m) = self.picked().filter(|m| m.found_images.is_none() || m.found_drafter.is_none()) else { return };
        let Some(repo) = m.repo.clone().filter(|repo| !self.known.iter().any(|(known, _)| known == repo)) else {
            return;
        };
        self.known.push((repo.clone(), Vec::new()));
        self.send(Job::List { repo });
    }

    /// The version a downloaded model is, with only the companions that are not on the disk yet.
    pub fn not_downloaded(&self, m: &ModelInfo) -> Option<Version> {
        let file = m.file.rsplit(['/', '\\']).next()?;
        let (_, versions) = self.known.iter().find(|(repo, _)| Some(repo) == m.repo.as_ref())?;
        let is_it = |v: &&Version| v.files.iter().any(|f| f.name() == file);
        let mut version = versions.iter().find(is_it).filter(|_| !m.missing)?.clone();
        version.images = version.images.filter(|_| m.found_images.is_none());
        version.drafter = version.drafter.filter(|_| m.found_drafter.is_none());
        Some(version)
    }

    /// Downloads the image projector or the drafter that was left out, and switches it on.
    pub fn fetch_companion(&mut self, model: &str, drafter: bool) {
        let Some(m) = self.models.iter().find(|m| m.name == model) else { return };
        let Some((repo, mut version)) = m.repo.clone().zip(self.not_downloaded(m)) else { return };
        if drafter {
            version.images = None;
        } else {
            version.drafter = None;
        }
        self.over = Over::Nothing;
        let there = version.size();
        self.request_download(Pending { repo, version }, there);
    }

    /// The Add page starts from what the clipboard holds: `clipboard_read` follows.
    pub fn open_add(&mut self) {
        self.over = Over::Nothing;
        // with no versions on the page, the link looked up last counts as new again
        if !matches!(self.listing, Listing::Ready(_)) {
            self.link = TextEdit::new("");
            self.offered = None;
        }
        self.show_page(Page::Add);
    }

    /// What the clipboard held when the Add page was opened, or when the window came back to it.
    /// A model link is looked up at once, unless it is the one looked up last. False: no link.
    pub fn clipboard_read(&mut self, text: &str) -> bool {
        // a bare "owner/name" could be anything: only a real link counts
        let link = text.trim();
        if !link.contains("://") || hf::parse_link(link).is_err() {
            return false;
        }
        if link != self.link.text && self.offered.as_deref() != Some(link) {
            self.link = TextEdit::new(link);
            self.offered = Some(link.to_string());
            self.look_up();
            self.copied = true;
        }
        true
    }

    /// "Change": back to the paste box, for another model.
    pub fn change_model(&mut self) {
        self.listing = Listing::Empty;
        self.copied = false;
    }

    /// Something was pasted into the box. A whole link or name replaces what was there and is looked
    /// up at once; true when it was.
    pub fn paste_link(&mut self, text: &str) -> bool {
        let link = text.trim();
        let whole = hf::parse_link(link).is_ok();
        if whole {
            self.link = TextEdit::new(link);
            self.look_up();
        }
        whole
    }

    /// Asks for the versions of what is in the paste box.
    pub fn look_up(&mut self) {
        // it may fetch an engine first, which the update would cut off
        if self.held_by_update() {
            return;
        }
        self.copied = false;
        match hf::parse_link(&self.link.text) {
            Ok(link) => {
                self.listing = Listing::Loading { repo: link.repo.clone(), file: link.file, engine: None };
                self.send(Job::List { repo: link.repo });
            }
            Err(why) => self.listing = Listing::Failed(why),
        }
    }

    pub(super) fn listed(&mut self, repo: &str, found: Result<Vec<Version>, String>) {
        // without an answer it is asked again the next time
        self.known.retain(|(known, _)| known != repo);
        if let Ok(versions) = &found {
            self.known.push((repo.to_string(), versions.clone()));
        }
        // an answer about a model that is no longer the one asked for
        let Listing::Loading { repo: asked, file, .. } = &self.listing else { return };
        if asked != repo {
            return;
        }
        self.listing = match found {
            Ok(versions) => {
                let linked = file
                    .as_ref()
                    .and_then(|f| versions.iter().position(|v| v.files.iter().any(|part| part.path == *f)));
                // versions come largest first: with nothing that fits, the last one is closest to it
                let chosen = linked.or_else(|| self.best_of(&versions)).unwrap_or(versions.len().saturating_sub(1));
                // the version that is chosen is always among those listed
                let all = versions.get(chosen).and_then(|v| self.fit_of(v)).is_none_or(|fit| !fit.runs_well());
                let drafter = versions.get(chosen).is_none_or(|v| self.takes_drafter(v));
                let images = self.prefs.defaults.images;
                Listing::Ready(Offer { repo: repo.to_string(), versions, chosen, images, drafter, all })
            }
            Err(why) => Listing::Failed(why),
        };
    }

    /// The order the versions are shown in: the best fit, the others that fit, those that run well with
    /// help from normal RAM and those that are too big, each from large to small.
    pub fn version_order(&self, versions: &[Version]) -> Vec<usize> {
        let best = self.best_of(versions);
        let mut order: Vec<usize> = (0..versions.len()).collect();
        // versions come largest first and the sort keeps that
        order.sort_by_key(|&i| match self.fit_of(&versions[i]) {
            _ if best == Some(i) => 0,
            Some(Fit::WithDrafter | Fit::Fits | Fit::Tight) | None => 1,
            Some(Fit::Shared) => 2,
            Some(Fit::TooBig) => 3,
        });
        order
    }

    /// A version comes with its drafter when the card holds both, or when the card cannot be read;
    /// not when drafters are off for all models.
    pub fn takes_drafter(&self, version: &Version) -> bool {
        self.prefs.defaults.drafter && self.fit_of(version).is_none_or(|fit| fit == Fit::WithDrafter)
    }

    pub fn choose_version(&mut self, index: usize) {
        let Listing::Ready(offer) = &self.listing else { return };
        let Some(drafter) = offer.versions.get(index).map(|v| self.takes_drafter(v)) else { return };
        if let Listing::Ready(offer) = &mut self.listing {
            // pressing the chosen one again keeps what was switched by hand
            if offer.chosen != index {
                offer.drafter = drafter;
            }
            offer.chosen = index;
        }
    }

    /// "Runs well" or "All". A chosen version that is no longer listed gives way to the best one.
    pub fn show_all_versions(&mut self, all: bool) {
        let Listing::Ready(offer) = &self.listing else { return };
        let hidden = !all && offer.version().and_then(|v| self.fit_of(v)).is_some_and(|fit| !fit.runs_well());
        let first = self.version_order(&offer.versions).first().copied();
        let chosen = first.filter(|_| hidden).unwrap_or(offer.chosen);
        self.choose_version(chosen);
        if let Listing::Ready(offer) = &mut self.listing {
            offer.all = all;
        }
    }

    pub fn toggle_images(&mut self) {
        if let Listing::Ready(offer) = &mut self.listing {
            offer.images = !offer.images;
        }
    }

    pub fn toggle_drafter(&mut self) {
        if let Listing::Ready(offer) = &mut self.listing {
            offer.drafter = !offer.drafter;
        }
    }

    pub fn is_downloading(&self) -> bool {
        self.transfer.as_ref().is_some_and(Transfer::is_active)
    }

    pub(super) fn begin_download(&mut self, what: Pending, done: u64) {
        let cancel = Cancel::default();
        self.transfer = Some(Transfer::new(what.clone(), Phase::Active(cancel.clone()), done));
        self.send(Job::Download { what, cancel });
    }

    /// Download on the chosen version. One download at a time.
    pub fn press_download(&mut self) {
        if let Listing::Ready(offer) = &self.listing
            && let Some(what) = offer.wanted()
        {
            self.request_download(what, 0);
        }
    }

    /// Starts a download of which `there` bytes are on the disk already.
    pub(super) fn request_download(&mut self, what: Pending, there: u64) {
        if self.is_downloading() || self.held_by_update() {
            return;
        }
        // it would leave the partial files of the stopped one behind, with no button for them
        match self.transfer.as_ref().map(|t| (t.what == what, t.done, &t.phase)) {
            Some((false, _, Phase::Stopped { .. })) => {
                self.notice = Some("Another download was stopped halfway. Resume or discard it first.".into());
            }
            Some((true, done, _)) => self.begin_download(what, done),
            _ => self.begin_download(what, there),
        }
        // it goes on under Start, where the model will be
        self.show_page(Page::Home);
    }

    pub fn cancel_download(&mut self) {
        if let Some(transfer) = &mut self.transfer
            && let Phase::Active(cancel) = &transfer.phase
        {
            cancel.cancel();
            transfer.phase = Phase::Cancelling;
        }
    }

    pub fn resume_download(&mut self) {
        if self.held_by_update() {
            return;
        }
        if let Some(transfer) = &self.transfer
            && matches!(transfer.phase, Phase::Stopped { .. })
        {
            self.begin_download(transfer.what.clone(), transfer.done);
        }
    }

    /// Gives up a stopped download and its partial files.
    pub fn discard_download(&mut self) {
        if let Some(transfer) = self.transfer.take_if(|t| matches!(t.phase, Phase::Stopped { .. })) {
            self.send(Job::Discard(transfer.what));
        }
    }

    /// The finished download has been seen.
    pub fn dismiss_download(&mut self) {
        self.transfer.take_if(|t| matches!(t.phase, Phase::Done(_)));
    }

    /// Picks the model that was just downloaded.
    pub fn show_downloaded(&mut self) {
        if let Some(Transfer { phase: Phase::Done(name), .. }) = &self.transfer {
            let name = name.clone();
            self.dismiss_download();
            self.select(&name);
        }
    }

    /// "Quit" to the question about the running download.
    pub fn quit_download(&mut self) -> Next {
        self.dialog = None;
        self.cancel_download();
        Next::Quit
    }
}
