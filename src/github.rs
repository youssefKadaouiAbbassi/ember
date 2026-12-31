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
    ask_at(&format!("https://api.github.com/repos/{repo}/releases{what}"), token.as_deref())
}

/// What is asked is public: a token that is no good any more must not stand in the way.
fn ask_at<T: serde::de::DeserializeOwned>(url: &str, token: Option<&str>) -> Result<T> {
    match http::get_json_or_status(url, &[], token)? {
        Ok(answer) => Ok(answer),
        Err((401, _)) if token.is_some() => http::get_json(url, &[], None),
        Err((status, body)) => Err(http::refused(url, status, &body)),
    }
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

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn a_token_that_expired_is_left_out() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                let head: Vec<String> = lines.take_while(|l| !l.is_empty()).collect();
                let known = head.iter().any(|l| l.to_lowercase().starts_with("authorization"));
                let status = if known { "401 Bad credentials" } else { "200 OK" };
                write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 1\r\nConnection: close\r\n\r\n1").unwrap();
            }
        });
        assert_eq!(super::ask_at::<u8>(&url, Some("old")).unwrap(), 1);
    }
}
