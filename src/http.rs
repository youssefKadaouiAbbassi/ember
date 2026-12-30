//! Small HTTP helpers shared by the GitHub, Hugging Face and local-server calls.

use crate::events::Cancel;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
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

/// For the engine on this computer, which a proxy cannot reach.
pub fn local_agent(secs: u64) -> ureq::Agent {
    builder().timeout_global(Some(Duration::from_secs(secs))).proxy(None).build().into()
}

/// What the engine on this computer says at `path`. None when it does not answer in 2 s.
pub fn local_json(port: u16, path: &str) -> Option<Value> {
    local_agent(2).get(&format!("http://127.0.0.1:{port}{path}")).call().ok()?.body_mut().read_json().ok()
}

/// For large downloads: no overall limit, only a limit on waiting for the response to start.
fn download_agent() -> ureq::Agent {
    builder().timeout_recv_response(Some(Duration::from_secs(60))).build().into()
}

fn authorized<B>(req: ureq::RequestBuilder<B>, bearer: Option<&str>) -> ureq::RequestBuilder<B> {
    match bearer {
        Some(token) => req.header("Authorization", format!("Bearer {token}")),
        None => req,
    }
}

/// GET a JSON document. `bearer` is sent as an Authorization header when present.
pub fn get_json(url: &str, bearer: Option<&str>) -> Result<Value> {
    get_json_query(url, &[], bearer)
}

/// Like `get_json`, with query parameters that are encoded for the URL.
pub fn get_json_query(url: &str, query: &[(&str, &str)], bearer: Option<&str>) -> Result<Value> {
    match get_json_or_status(url, query, bearer)? {
        Ok(json) => Ok(json),
        Err((status, body)) => {
            bail!("{url} answered HTTP {status}: {}", body.chars().take(300).collect::<String>())
        }
    }
}

/// Like `get_json_query`; an answer other than 200 comes back as its status and text, for callers
/// that give each status its own meaning.
pub fn get_json_or_status(
    url: &str,
    query: &[(&str, &str)],
    bearer: Option<&str>,
) -> Result<std::result::Result<Value, (u16, String)>> {
    let mut req = agent(60).get(url).header("Accept", "application/json");
    for (k, v) in query {
        req = req.query(k, v);
    }
    let mut resp = authorized(req, bearer).call().with_context(|| format!("cannot reach {url}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Ok(Err((status, resp.body_mut().read_to_string().unwrap_or_default())));
    }
    let json = resp
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_json()
        .with_context(|| format!("{url} did not return JSON"))?;
    Ok(Ok(json))
}

/// GET a short text.
pub fn get_text(url: &str) -> Result<String> {
    let mut resp = agent(60).get(url).call().with_context(|| format!("cannot reach {url}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        bail!("{url} answered HTTP {status}");
    }
    Ok(resp.body_mut().read_to_string()?)
}

/// The first `count` bytes of a file.
pub fn first_bytes(url: &str, count: u64, bearer: Option<&str>) -> Result<Vec<u8>> {
    let req = agent(60).get(url).header("Range", format!("bytes=0-{}", count.saturating_sub(1)));
    let req = authorized(req, bearer);
    let resp = req.call().with_context(|| format!("cannot reach {url}"))?;
    let status = resp.status().as_u16();
    if status != 200 && status != 206 {
        bail!("{url} answered HTTP {status}");
    }
    let mut bytes = Vec::new();
    resp.into_body().into_reader().take(count).read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

/// MiB as GB with one decimal, the way GPU memory is shown.
pub fn gb(mib: u64) -> String {
    format!("{:.1}", mib as f64 / 1024.0)
}

/// The size of a file, in the same GB as GPU memory: the two are compared.
pub fn human_size(bytes: u64) -> String {
    let mib = bytes as f64 / f64::from(1 << 20);
    if mib >= 1024.0 { format!("{:.2} GB", mib / 1024.0) } else { format!("{mib:.0} MB") }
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

/// How long a download may go without a single byte before it counts as interrupted.
const STALLED: Duration = Duration::from_mins(1);
const RESUMES: &str = "what arrived is kept and the next try continues from it";

/// Reads on a thread of its own, so a connection that goes silent can neither block the download
/// for good nor make it deaf to Cancel. The channel closes at the end of the body.
fn read_apart(mut reader: impl Read + Send + 'static) -> Receiver<std::io::Result<Vec<u8>>> {
    let (send, pieces) = sync_channel(4);
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let piece = match reader.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => Ok(buf[..n].to_vec()),
                Err(e) => Err(e),
            };
            let last = piece.is_err();
            if send.send(piece).is_err() || last {
                return;
            }
        }
    });
    pieces
}

/// Hashes what is already on disk, so that the final checksum covers the whole file.
fn hash_file(file: &mut std::fs::File, hasher: &mut Sha256, cancel: &Cancel) -> Result<()> {
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        hasher.update(&buf[..n]);
        if cancel.is_cancelled() {
            bail!("the download was cancelled; {RESUMES}");
        }
    }
}

/// The full size in `bytes 0-9/SIZE`, or in `bytes */SIZE` when there is nothing from there on.
fn size_in(resp: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    resp.headers().get("content-range")?.to_str().ok()?.rsplit('/').next()?.parse().ok()
}

fn hex(hasher: Sha256) -> String {
    hasher.finalize().iter().fold(String::new(), |mut hex, byte| {
        // writing to a String cannot fail
        write!(hex, "{byte:02x}").ok();
        hex
    })
}

/// Whether the file is there with this checksum.
pub fn has_sha256(path: &Path, sha256: &str) -> bool {
    let mut hasher = Sha256::new();
    let read = std::fs::File::open(path).map(|mut file| hash_file(&mut file, &mut hasher, &Cancel::default()));
    matches!(read, Ok(Ok(()))) && sha256.eq_ignore_ascii_case(&hex(hasher))
}

/// Download `url` to `dest`, resuming a partial `.part` file. A file that does not match `sha256`
/// is deleted before it gets its name.
/// `progress` gets the bytes done and the full size (0 while unknown) after every piece; its last
/// call, once the file is in place, has both equal. A cancelled download keeps its `.part` file.
pub fn download(
    url: &str,
    dest: &Path,
    bearer: Option<&str>,
    sha256: Option<&str>,
    cancel: &Cancel,
    progress: &dyn Fn(u64, u64),
) -> Result<()> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = std::path::PathBuf::from(part);
    if cancel.is_cancelled() {
        bail!("the download was cancelled");
    }
    // the window and a terminal may both fetch it: writing side by side would ruin the file. Its length
    // counts only once it is ours, and it is no longer there when the other one has just finished
    let mut file = std::fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(&part)?;
    if file.try_lock().is_err() || !part.exists() {
        bail!("{} is already being downloaded by another ember", dest.display());
    }
    let mut have = file.metadata()?.len();
    let ask = |from: u64| {
        let req = authorized(download_agent().get(url), bearer);
        let req = if from > 0 { req.header("Range", format!("bytes={from}-")) } else { req };
        req.call().with_context(|| format!("cannot reach {url}"))
    };
    let mut resp = ask(have)?;
    if resp.status().as_u16() == 416 && size_in(&resp) != Some(have) {
        // the partial file is longer than what is there now: start over
        have = 0;
        resp = ask(0)?;
    }
    let status = resp.status().as_u16();
    let complete = status == 416 && have > 0;
    match status {
        206 => {}
        416 if complete => {}
        200 => have = 0,
        401 | 403 => {
            bail!("{url} needs a login (HTTP {status}): set HF_TOKEN to a Hugging Face token")
        }
        _ => bail!("{url} answered HTTP {status}"),
    }
    let total = if complete { Some(have) } else { resp.body().content_length().map(|n| n + have) };

    let mut hasher = Sha256::new();
    if have > 0 {
        // told first: reading many gigabytes again takes a while
        progress(have, total.unwrap_or(0).max(have + 1));
        hash_file(&mut file, &mut hasher, cancel)?;
        file.seek(std::io::SeekFrom::End(0))?;
    } else {
        file.set_len(0)?;
    }

    let name = dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let body: Box<dyn Read + Send> =
        if complete { Box::new(std::io::empty()) } else { Box::new(resp.into_body().into_reader()) };
    let pieces = read_apart(body);
    let mut done = have;
    let mut heard = Instant::now();
    loop {
        let piece = match pieces.recv_timeout(Duration::from_millis(200)) {
            Ok(piece) => piece.with_context(|| format!("the download of {name} was interrupted; {RESUMES}"))?,
            Err(RecvTimeoutError::Timeout) if heard.elapsed() > STALLED => {
                bail!("the download of {name} stalled; {RESUMES}")
            }
            Err(RecvTimeoutError::Timeout) => Vec::new(),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if !piece.is_empty() {
            heard = Instant::now();
            file.write_all(&piece).with_context(|| format!("cannot write {}", part.display()))?;
            hasher.update(&piece);
            done += piece.len() as u64;
            if total.is_none_or(|t| done < t) {
                progress(done, total.unwrap_or(0));
            }
        }
        if cancel.is_cancelled() {
            file.flush()?;
            bail!("the download of {name} was cancelled; {RESUMES}");
        }
    }
    file.flush()?;
    if let Some(t) = total
        && done != t
    {
        bail!("the download of {name} stopped at {done} of {t} bytes; {RESUMES}");
    }
    if sha256.is_some_and(|want| !want.eq_ignore_ascii_case(&hex(hasher))) {
        std::fs::remove_file(&part).ok();
        bail!("{name} arrived damaged (checksum mismatch); it was deleted, download it again");
    }
    // still ours while it gets its name: another ember must not continue it now
    std::fs::rename(&part, dest).with_context(|| format!("cannot write {}", dest.display()))?;
    drop(file);
    progress(done, done);
    Ok(())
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
        let err = download(&url, &dest, None, None, &cancel, &|done, _| {
            if done > 0 {
                cancel.cancel();
            }
        })
        .unwrap_err();
        assert!(err.to_string().contains("cancelled"), "{err}");
        assert!(dest.with_extension("bin.part").exists() && !dest.exists());
    }

    #[test]
    fn a_silent_connection_still_hears_cancel() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
        let (release, wait) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc");
            wait.recv().ok();
        });
        let (dest, cancel) = (dest("silent"), Cancel::default());
        let started = Instant::now();
        let err = download(&url, &dest, None, None, &cancel, &|_, _| cancel.cancel()).unwrap_err();
        assert!(err.to_string().contains("cancelled") && started.elapsed() < Duration::from_secs(5), "{err}");
        drop(release);
    }

    #[test]
    fn progress_ends_at_the_full_size() {
        let (url, dest) = (serve(), dest("progress"));
        let calls = RefCell::new(Vec::new());
        download(&url, &dest, None, None, &Cancel::default(), &|done, total| calls.borrow_mut().push((done, total)))
            .unwrap();
        let calls = calls.into_inner();
        assert!(calls.len() >= 2, "more than the final call: {calls:?}");
        assert_eq!(calls.last(), Some(&(196_608, 196_608)));
        assert_eq!(std::fs::metadata(&dest).unwrap().len(), 196_608);
    }

    /// Answers every request with `reply`.
    fn answer(reply: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut head = BufReader::new(stream.try_clone().unwrap()).lines();
                while head.next().is_some_and(|line| line.is_ok_and(|l| !l.is_empty())) {}
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        url
    }

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn a_part_file_that_is_complete_is_kept_not_fetched_again() {
        let url =
            answer("HTTP/1.1 416 Range\r\nContent-Range: bytes */3\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let dest = dest("complete");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(dest.with_extension("bin.part"), "abc").unwrap();
        download(&url, &dest, None, Some(ABC), &Cancel::default(), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
    }

    #[test]
    fn a_file_with_the_wrong_checksum_never_gets_its_name() {
        let url = answer("HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabd");
        let dest = dest("damaged");
        let err = download(&url, &dest, None, Some(ABC), &Cancel::default(), &|_, _| {}).unwrap_err();
        assert!(err.to_string().contains("damaged"), "{err}");
        assert!(!dest.exists() && !dest.with_extension("bin.part").exists());
    }

    #[test]
    fn a_part_file_that_is_too_long_is_fetched_anew() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let head = BufReader::new(stream.try_clone().unwrap()).lines().map_while(std::io::Result::ok);
                let asks_for_the_rest =
                    head.take_while(|l| !l.is_empty()).any(|l| l.to_lowercase().starts_with("range:"));
                let reply = if asks_for_the_rest {
                    "HTTP/1.1 416 Range\r\nContent-Range: bytes */3\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        let dest = dest("too-long");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(dest.with_extension("bin.part"), "abcdef").unwrap();
        download(&url, &dest, None, Some(ABC), &Cancel::default(), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
        assert!(has_sha256(&dest, ABC) && !has_sha256(&dest, "0") && !has_sha256(Path::new("/nowhere"), ABC));
    }

    #[test]
    fn a_file_another_ember_is_fetching_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("ember-two-downloads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (dest, part) = (dir.join("file.bin"), dir.join("file.bin.part"));
        std::fs::write(&part, "theirs").unwrap();
        let theirs = std::fs::OpenOptions::new().write(true).open(&part).unwrap();
        theirs.lock().unwrap();
        let why = download(&serve(), &dest, None, Some("0"), &Cancel::default(), &|_, _| {}).unwrap_err();
        assert!(why.to_string().contains("another ember"), "{why}");
        drop(theirs);
        assert_eq!(std::fs::read_to_string(&part).unwrap(), "theirs");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
