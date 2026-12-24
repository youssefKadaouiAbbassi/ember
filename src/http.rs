//! Small HTTP helpers shared by the GitHub, Hugging Face and local-server calls.

use crate::events::Cancel;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::fmt::Write as _;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

fn builder() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent("ember")
        .timeout_connect(Some(Duration::from_secs(20)))
        .tls_config(
            TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build(),
        )
}

/// For API calls: the whole exchange must finish within `secs`.
pub fn agent(secs: u64) -> ureq::Agent {
    builder().timeout_global(Some(Duration::from_secs(secs))).build().into()
}

/// For large downloads: no overall limit, only a limit on waiting for the response to start.
fn download_agent() -> ureq::Agent {
    builder().timeout_recv_response(Some(Duration::from_secs(60))).build().into()
}

/// GET a JSON document. `bearer` is sent as an Authorization header when present.
pub fn get_json(url: &str, bearer: Option<&str>) -> Result<Value> {
    get_json_query(url, &[], bearer)
}

/// Like `get_json`, with query parameters that are encoded for the URL.
pub fn get_json_query(url: &str, query: &[(&str, &str)], bearer: Option<&str>) -> Result<Value> {
    let mut req = agent(60).get(url).header("Accept", "application/json");
    for (k, v) in query {
        req = req.query(k, v);
    }
    if let Some(t) = bearer {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    let mut resp = req.call().with_context(|| format!("cannot reach {url}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        bail!("{url} answered HTTP {status}: {}", body.chars().take(300).collect::<String>());
    }
    resp.body_mut().with_config().limit(64 << 20).read_json().with_context(|| format!("{url} did not return JSON"))
}

pub fn human_size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1.0 { format!("{gb:.2} GB") } else { format!("{:.0} MB", bytes as f64 / 1e6) }
}

/// Prints one download's progress line on the terminal, at most twice a second.
pub struct Meter {
    name: String,
    start: Instant,
    last: Instant,
    first: Option<u64>,
}

impl Meter {
    pub fn new(name: impl Into<String>) -> Meter {
        Meter { name: name.into(), start: Instant::now(), last: Instant::now(), first: None }
    }

    /// Takes what `download` reports: bytes done and the full size (0 while unknown).
    pub fn tick(&mut self, done: u64, total: u64) {
        let name = &self.name;
        let first = *self.first.get_or_insert(done);
        if total > 0 && done >= total {
            note!("\r  {name}: done, {}{}", human_size(done), " ".repeat(40));
            return;
        }
        if self.last.elapsed() <= Duration::from_millis(500) {
            return;
        }
        self.last = Instant::now();
        let speed = done.saturating_sub(first) as f64 / 1e6 / self.start.elapsed().as_secs_f64().max(0.001);
        if total > 0 {
            note_part!(
                "\r  {name}: {:>5.1}%  {} / {}  {speed:.0} MB/s   ",
                done as f64 * 100.0 / total as f64,
                human_size(done),
                human_size(total)
            );
        } else {
            note_part!("\r  {name}: {}  {speed:.0} MB/s   ", human_size(done));
        }
    }
}

/// Download `url` to `dest`, resuming a partial `.part` file. Returns the SHA-256 of the whole file.
/// `progress` gets the bytes done and the full size (0 while unknown) after every piece; its last
/// call, once the file is in place, has both equal. A cancelled download keeps its `.part` file.
pub fn download(
    url: &str,
    dest: &Path,
    bearer: Option<&str>,
    cancel: &Cancel,
    progress: &dyn Fn(u64, u64),
) -> Result<String> {
    use sha2::{Digest, Sha256};
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = std::path::PathBuf::from(part);
    let mut have = std::fs::metadata(&part).map_or(0, |m| m.len());

    let mut req = download_agent().get(url);
    if let Some(t) = bearer {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let resp = req.call().with_context(|| format!("cannot reach {url}"))?;
    let status = resp.status().as_u16();
    match status {
        206 => {}
        200 => have = 0,
        // the partial file is already complete, or no longer matches: start over
        416 => {
            std::fs::remove_file(&part).ok();
            return download(url, dest, bearer, cancel, progress);
        }
        401 | 403 => {
            bail!("{url} needs a login (HTTP {status}): set HF_TOKEN to a Hugging Face token")
        }
        _ => bail!("{url} answered HTTP {status}"),
    }
    let total = resp.body().content_length().map(|n| n + have);

    let mut hasher = Sha256::new();
    let mut file = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part)?;
    if have > 0 {
        // hash what is already on disk so the final checksum covers the whole file
        let mut existing = std::fs::File::open(&part)?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = existing.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        file.seek(std::io::SeekFrom::End(0))?;
    } else {
        file.set_len(0)?;
    }

    let name = dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut reader = resp.into_body().into_reader();
    let mut buf = vec![0u8; 1 << 20];
    let mut done = have;
    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("download of {name} was interrupted; run the same command again to resume"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        done += n as u64;
        if total.is_none_or(|t| done < t) {
            progress(done, total.unwrap_or(0));
        }
        if cancel.is_cancelled() {
            file.flush()?;
            bail!("download of {name} was cancelled; what arrived is kept and the next try continues from it");
        }
    }
    file.flush()?;
    drop(file);
    if let Some(t) = total
        && done != t
    {
        bail!("download of {name} stopped at {done} of {t} bytes; run the same command again to resume");
    }
    std::fs::rename(&part, dest).with_context(|| format!("cannot write {}", dest.display()))?;
    progress(done, done);
    let mut hex = String::new();
    for byte in hasher.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io::{BufRead, BufReader};

    const CHUNK: usize = 64 << 10;

    /// Serves one request: three chunks of 64 KiB, a pause between them, with Content-Length.
    fn serve() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", 3 * CHUNK);
            let _ = stream.write_all(head.as_bytes());
            for _ in 0..3 {
                if stream.write_all(&vec![7u8; CHUNK]).and_then(|()| stream.flush()).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
        url
    }

    fn dest(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ember-http-test-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        dir.join("file.bin")
    }

    #[test]
    fn a_cancelled_download_stops_and_keeps_its_part_file() {
        let (url, dest, cancel) = (serve(), dest("cancel"), Cancel::default());
        let err = download(&url, &dest, None, &cancel, &|done, _| {
            if done > 0 {
                cancel.cancel();
            }
        })
        .unwrap_err();
        assert!(err.to_string().contains("cancelled"), "{err}");
        assert!(dest.with_extension("bin.part").exists() && !dest.exists());
    }

    #[test]
    fn progress_ends_at_the_full_size() {
        let (url, dest) = (serve(), dest("progress"));
        let calls = RefCell::new(Vec::new());
        download(&url, &dest, None, &Cancel::default(), &|done, total| calls.borrow_mut().push((done, total))).unwrap();
        let calls = calls.into_inner();
        assert!(calls.len() >= 2, "more than the final call: {calls:?}");
        assert_eq!(calls.last(), Some(&(196_608, 196_608)));
        assert_eq!(std::fs::metadata(&dest).unwrap().len(), 196_608);
    }
}
