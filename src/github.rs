//! The releases of a repository on GitHub.

use crate::http;
use anyhow::Result;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    #[serde(rename = "tag_name")]
    pub tag: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// One file of a release.
#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    /// GitHub's own checksum of it; releases from before 2025 have none.
    digest: Option<String>,
}

impl Asset {
    pub fn sha256(&self) -> Option<&str> {
        self.digest.as_deref()?.strip_prefix("sha256:")
    }
}

/// `what` is a path below the repository's releases, or a query.
fn ask<T: serde::de::DeserializeOwned>(repo: &str, what: &str) -> Result<T> {
    let token = std::env::var("GITHUB_TOKEN").or_else(|_| std::env::var("GH_TOKEN")).ok();
    http::get_json(&format!("https://api.github.com/repos/{repo}/releases{what}"), &[], token.as_deref())
}

/// The last twenty, newest first.
pub fn releases(repo: &str) -> Result<Vec<Release>> {
    ask(repo, "?per_page=20")
}

/// The one GitHub calls the latest.
pub fn latest(repo: &str) -> Result<Release> {
    ask(repo, "/latest")
}

pub fn tagged(repo: &str, tag: &str) -> Result<Release> {
    ask(repo, &format!("/tags/{tag}"))
}
