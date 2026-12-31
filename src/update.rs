//! Newer versions of ember itself: found on GitHub, checked against GitHub's own checksum and
//! handed to the setup. Nothing is looked up or installed unless ember is open and asks.

use crate::events::{Cancel, Event};
use crate::paths::{self, Config};
use crate::{download, github, install};
use anyhow::{Context, Result};
use semver::Version;

/// What a release calls the package for this system. `scripts/bundle.sh` makes them.
const SETUP: &str = if cfg!(windows) {
    "ember-setup.exe"
} else if cfg!(target_os = "macos") {
    "ember-macos.dmg"
} else {
    "ember-linux.AppImage"
};

/// A published version that is newer than this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

#[cfg(test)]
impl Release {
    pub fn sample(version: &str) -> Release {
        Release { version: version.into(), url: String::new(), sha256: String::new() }
    }
}

/// The highest published version above `current` that has a setup with a checksum.
fn newest(releases: &[github::Release], current: &str) -> Option<Release> {
    let current = Version::parse(current).ok()?;
    let read = |release: &github::Release| {
        let version = Version::parse(release.tag.trim_start_matches('v')).ok()?;
        let setup = release.assets.iter().find(|a| a.name == SETUP)?;
        (!release.draft && version > current).then_some((version, setup.url.clone(), setup.sha256()?.to_string()))
    };
    let (version, url, sha256) = releases.iter().filter_map(read).max_by(|a, b| a.0.cmp(&b.0))?;
    Some(Release { version: version.to_string(), url, sha256 })
}

fn folder() -> std::path::PathBuf {
    paths::home().join("update")
}

/// Deletes what earlier updates left behind. A version newer than this ember stays: a terminal may be
/// downloading it right now, or it is continued later.
fn clear(current: &str) {
    let newer = |name: &std::ffi::OsStr| {
        let version = |text: &str| Version::parse(text).ok();
        name.to_str().and_then(version).zip(version(current)).is_some_and(|(there, here)| there > here)
    };
    for entry in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        if !newer(&entry.file_name()) {
            let path = entry.path();
            if std::fs::remove_dir_all(&path).is_err() {
                std::fs::remove_file(&path).ok();
            }
        }
    }
}

/// Asks GitHub for a version newer than this one.
pub fn check() -> Result<Option<Release>> {
    clear(env!("CARGO_PKG_VERSION"));
    let repo = env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com/");
    Ok(newest(&github::releases(repo)?, env!("CARGO_PKG_VERSION")))
}

/// Downloads the setup of `release` and starts it. It replaces ember and opens the new one, so
/// this ember has to end right after.
pub fn apply(release: &Release, cancel: &Cancel, on: &dyn Fn(Event)) -> Result<()> {
    let setup = folder().join(&release.version).join(SETUP);
    download::fetch(&release.url, &setup, None, Some(&release.sha256), cancel, &|done, total| {
        on(Event::Progress { done, total });
    })?;
    // noted before, because the setup closes this ember: a version whose setup does not work is not
    // installed again and again. One that was not even downloaded is tried again
    let before = Config::load()?.installed;
    Config::update(|c| c.installed = Some(release.version.clone()))?;
    let done = install::replace_with(&setup).context("the update could not be started");
    if done.is_err() {
        Config::update(|c| c.installed = before)?;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn release(tag: &str, draft: bool, digest: Option<&str>) -> Value {
        json!({ "tag_name": tag, "draft": draft, "assets": [
            { "name": "ember.exe", "digest": "sha256:no", "browser_download_url": "no" },
            { "name": SETUP, "digest": digest, "browser_download_url": format!("https://x/{tag}") },
        ]})
    }

    #[test]
    fn looking_for_an_update_leaves_a_newer_one_that_is_arriving() {
        let home = std::env::temp_dir().join(format!("ember-update-{}", std::process::id()));
        paths::test_home::set(Some(home.clone()));
        for version in ["0.2.0-alpha.9", "0.2.0-alpha.10", "0.2.0-alpha.11"] {
            std::fs::create_dir_all(folder().join(version)).unwrap();
        }
        std::fs::write(folder().join(SETUP), "of an ember up to 0.2.0-alpha.20").unwrap();
        clear("0.2.0-alpha.10");
        let left: Vec<_> = std::fs::read_dir(folder()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["0.2.0-alpha.11"]);
        paths::test_home::set(None);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn an_update_that_did_not_arrive_is_tried_again() {
        let home = std::env::temp_dir().join(format!("ember-update-lost-{}", std::process::id()));
        paths::test_home::set(Some(home.clone()));
        // nobody listens there
        let release = Release { url: "http://127.0.0.1:9/ember-setup.exe".into(), ..Release::sample("9.0.0") };
        let failed = apply(&release, &Cancel::default(), &|_| {}).is_err();
        let noted = Config::load().unwrap().installed;
        paths::test_home::set(None);
        std::fs::remove_dir_all(&home).ok();
        assert!(failed && noted.is_none(), "{noted:?}");
    }

    #[test]
    fn the_highest_newer_version_with_a_checked_setup_is_offered() {
        let all = json!([
            release("v0.2.0-alpha.9", false, Some("sha256:nine")),
            release("v0.2.0-alpha.10", false, Some("sha256:ten")),
            release("v0.3.0", true, Some("sha256:draft")),
            release("v0.4.0", false, None),
            { "tag_name": "nightly", "assets": [] },
        ]);
        let all: Vec<github::Release> = serde_json::from_value(all).unwrap();
        let found = newest(&all, "0.2.0-alpha.3").unwrap();
        assert_eq!((found.version.as_str(), found.sha256.as_str()), ("0.2.0-alpha.10", "ten"));
        assert_eq!(found.url, "https://x/v0.2.0-alpha.10");
        assert_eq!(newest(&all, "0.2.0-alpha.10"), None);
        assert_eq!(newest(&all, "0.2.0"), None, "a preview is older than its final version");
        assert_eq!(newest(&[], "0.1.0"), None);
    }
}
