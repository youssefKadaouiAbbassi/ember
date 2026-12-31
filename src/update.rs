//! Newer versions of ember itself: found on GitHub, checked against a list of checksums that ember's maker
//! signed, and handed to the setup. The key that signs is not on GitHub, so nobody who takes over the account
//! there can hand out an update. Nothing is looked up or installed unless ember is open and asks.

use crate::events::{Cancel, Event};
use crate::paths::{self, Config};
use crate::{download, github, http, install};
use anyhow::{Context, Result, bail};
use minisign_verify::{PublicKey, Signature};
use semver::Version;

/// What a release calls the package for this system. `scripts/bundle.sh` makes them.
const SETUP: &str = if cfg!(windows) {
    "ember-setup.exe"
} else if cfg!(target_os = "macos") {
    "ember-macos.dmg"
} else {
    "ember-linux.AppImage"
};

/// The checksums of a release's files, as `sha256sum` writes them, and the signature of that list.
/// `scripts/sign-release.sh` makes the signature.
const LIST: &str = "checksums.txt";
const SIGNATURE: &str = "checksums.txt.minisig";
/// The other half of the key that signs.
const KEY: &str = include_str!("../minisign.pub");

/// A published version that is newer than this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    setup: String,
    list: String,
    signature: String,
}

#[cfg(test)]
impl Release {
    pub fn sample(version: &str) -> Release {
        Release { version: version.into(), setup: String::new(), list: String::new(), signature: String::new() }
    }
}

/// The highest published version above `current` that has a setup and is signed.
fn newest(releases: &[github::Release], current: &str) -> Option<Release> {
    let current = Version::parse(current).ok()?;
    let read = |release: &github::Release| {
        let version = Version::parse(release.tag.trim_start_matches('v')).ok()?;
        let url = |name| release.assets.iter().find(|a| a.name == name).map(|a| a.url.clone());
        let (setup, list, signature) = (url(SETUP)?, url(LIST)?, url(SIGNATURE)?);
        let found = Release { version: version.to_string(), setup, list, signature };
        (!release.draft && version > current).then_some((version, found))
    };
    releases.iter().filter_map(read).max_by(|a, b| a.0.cmp(&b.0)).map(|(_, found)| found)
}

/// The checksum of this system's setup in the signed list of `version`. The signature names the version,
/// so the list of an old one cannot be passed off as new.
fn signed_sum(key: &str, version: &str, list: &str, signature: &str) -> Result<String> {
    let key = PublicKey::decode(key).context("ember's own key cannot be read")?;
    let signature = Signature::decode(signature).context("the signature of the update cannot be read")?;
    let signed = key.verify(list.as_bytes(), &signature, false).is_ok();
    if !signed || signature.trusted_comment() != format!("ember {version} {LIST}") {
        bail!("this update is not signed by ember's maker, so it was not installed");
    }
    let sum = list.lines().filter_map(|line| line.split_once("  ")).find(|(_, name)| *name == SETUP);
    Ok(sum.with_context(|| format!("the signed list has no {SETUP}"))?.0.to_string())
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
    let (list, signature) = (http::get_text(&release.list)?, http::get_text(&release.signature)?);
    let sum = signed_sum(KEY, &release.version, &list, &signature)?;
    let setup = folder().join(&release.version).join(SETUP);
    download::fetch(&release.setup, &setup, None, Some(&sum), cancel, &|done, total| {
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

    fn release(tag: &str, draft: bool, files: &[&str]) -> Value {
        let asset = |name: &&str| json!({ "name": name, "browser_download_url": format!("https://x/{tag}/{name}") });
        json!({ "tag_name": tag, "draft": draft, "assets": files.iter().map(asset).collect::<Vec<_>>() })
    }

    #[test]
    fn only_a_list_signed_for_this_version_counts() {
        const TEST_KEY: &str = include_str!("../tests/signed/minisign.pub");
        const LIST: &str = include_str!("../tests/signed/checksums.txt");
        const SIGNATURE: &str = include_str!("../tests/signed/checksums.txt.minisig");
        let sum = signed_sum(TEST_KEY, "9.0.0", LIST, SIGNATURE).unwrap();
        assert!(sum.starts_with("ba7816bf") && sum.len() == 64, "{sum}");
        let refused = |key: &str, version: &str, list: &str, signature: &str| {
            let why = signed_sum(key, version, list, signature).unwrap_err().to_string();
            assert!(why.contains("not signed by ember's maker"), "{why}");
        };
        refused(TEST_KEY, "9.0.1", LIST, SIGNATURE);
        refused(TEST_KEY, "9.0.0", &LIST.replace("ba78", "ba79"), SIGNATURE);
        refused(TEST_KEY, "9.0.1", LIST, &SIGNATURE.replace("ember 9.0.0", "ember 9.0.1"));
        // signed, but by somebody else than ember's maker
        refused(KEY, "9.0.0", LIST, SIGNATURE);
        assert!(signed_sum(TEST_KEY, "9.0.0", LIST, "").is_err());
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
        let release = Release { list: "http://127.0.0.1:9/checksums.txt".into(), ..Release::sample("9.0.0") };
        let failed = apply(&release, &Cancel::default(), &|_| {}).is_err();
        let noted = Config::load().unwrap().installed;
        paths::test_home::set(None);
        std::fs::remove_dir_all(&home).ok();
        assert!(failed && noted.is_none(), "{noted:?}");
    }

    #[test]
    fn the_highest_newer_version_that_is_signed_is_offered() {
        let whole = [SETUP, "ember.exe", LIST, SIGNATURE];
        let all = json!([
            release("v0.2.0-alpha.9", false, &whole),
            release("v0.2.0-alpha.10", false, &whole),
            release("v0.3.0", true, &whole),
            release("v0.4.0", false, &[SETUP, "ember.exe", LIST]),
            release("v0.5.0", false, &[LIST, SIGNATURE]),
            { "tag_name": "nightly", "assets": [] },
        ]);
        let all: Vec<github::Release> = serde_json::from_value(all).unwrap();
        let found = newest(&all, "0.2.0-alpha.3").unwrap();
        assert_eq!(found.version, "0.2.0-alpha.10");
        assert_eq!(found.setup, format!("https://x/v0.2.0-alpha.10/{SETUP}"));
        assert!(found.list.ends_with(LIST) && found.signature.ends_with(SIGNATURE));
        assert_eq!(newest(&all, "0.2.0-alpha.10"), None);
        assert_eq!(newest(&all, "0.2.0"), None, "a preview is older than its final version");
        assert_eq!(newest(&[], "0.1.0"), None);
    }
}
