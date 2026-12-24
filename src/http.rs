//! Small HTTP helpers shared by the GitHub, Hugging Face and local-server calls.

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

/// Download `url` to `dest`, resuming a partial `.part` file. Returns the SHA-256 of the whole file.
pub fn download(url: &str, dest: &Path, bearer: Option<&str>) -> Result<String> {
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
            return download(url, dest, bearer);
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
    let (start, mut last, mut done) = (Instant::now(), Instant::now(), have);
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
        if last.elapsed() > Duration::from_millis(500) {
            last = Instant::now();
            let speed = (done - have) as f64 / 1e6 / start.elapsed().as_secs_f64().max(0.001);
            if let Some(t) = total {
                note_part!(
                    "\r  {name}: {:>5.1}%  {} / {}  {speed:.0} MB/s   ",
                    done as f64 * 100.0 / t as f64,
                    human_size(done),
                    human_size(t)
                );
            } else {
                note_part!("\r  {name}: {}  {speed:.0} MB/s   ", human_size(done));
            }
        }
    }
    file.flush()?;
    drop(file);
    note!("\r  {name}: done, {}{}", human_size(done), " ".repeat(40));
    if let Some(t) = total
        && done != t
    {
        bail!("download of {name} stopped at {done} of {t} bytes; run the same command again to resume");
    }
    std::fs::rename(&part, dest).with_context(|| format!("cannot write {}", dest.display()))?;
    let mut hex = String::new();
    for byte in hasher.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}
