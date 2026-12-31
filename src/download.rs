//! Fetches large files: with several connections at once, checked, and continued where it was left.

use crate::events::Cancel;
use crate::http::{self, human_size};
use anyhow::{Context, Error, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use ureq::ResponseExt;

/// On a line of 1 Gbit/s, six rounds in turn on a file of 5 GB (2026-12-30): one connection got 32 to
/// 88 MB/s, 61 on average; eight got 73 to 101, 88 on average. Sixteen were not faster.
pub const CONNECTIONS: usize = 8;
/// What one request asks for at the most.
const BLOCK: u64 = if cfg!(test) { 64 << 10 } else { 8 << 20 };
/// And at the least, until the speed is known.
const LEAST: u64 = BLOCK / 8;
/// How many blocks may be under way or wait for the one before them. Their size is the most memory a
/// download takes, and the most that has to be fetched again after it was cancelled: two seconds' worth.
const AHEAD: usize = 2 * CONNECTIONS;
/// How long a download may go without a single byte before it counts as interrupted.
const STALLED: Duration = Duration::from_mins(1);
const RESUMES: &str = "what arrived is kept and the next try continues from it";

type Response = ureq::http::Response<ureq::Body>;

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

    /// Takes what `fetch` reports: bytes done and the full size (0 while unknown).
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

/// Where a download is kept until it is complete.
pub fn part_of(dest: &Path) -> PathBuf {
    dest.with_added_extension("part")
}

/// Deletes what has arrived of a download. One that another ember is busy with stays.
pub fn discard(dest: &Path) -> Result<()> {
    let part = part_of(dest);
    let Ok(file) = File::open(&part) else { return Ok(()) };
    if file.try_lock().is_err() {
        bail!("{} is being downloaded by another ember", dest.display());
    }
    std::fs::remove_file(&part).with_context(|| format!("cannot delete {}", part.display()))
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
fn has_sha256(path: &Path, sha256: &str) -> bool {
    let mut hasher = Sha256::new();
    let read = std::fs::File::open(path).map(|mut file| hash_file(&mut file, &mut hasher, &Cancel::default()));
    matches!(read, Ok(Ok(()))) && sha256.eq_ignore_ascii_case(&hex(hasher))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where the file comes from.
struct Source {
    url: String,
    bearer: Option<String>,
    /// Where `url` leads to: an address that is signed and good for a while.
    direct: Mutex<Option<String>>,
}

impl Source {
    /// Asks for the bytes from `from` up to `to`.
    fn ask(&self, from: u64, to: u64) -> Result<Response> {
        let host = |url: &str| ureq::http::Uri::try_from(url).ok().and_then(|uri| uri.host().map(str::to_string));
        let known = lock(&self.direct).clone();
        let url = known.as_ref().unwrap_or(&self.url);
        // the token is for the first address only
        let bearer = self.bearer.as_deref().filter(|_| host(url) == host(&self.url));
        let req = http::agent().get(url).header("Range", format!("bytes={from}-{}", to.saturating_sub(1)));
        let req = req.config().timeout_per_read(Some(STALLED / 2)).build();
        let resp = http::authorized(req, bearer).call().with_context(|| format!("cannot reach {}", self.url))?;
        if known.is_some() && matches!(resp.status().as_u16(), 400..=410) {
            // the signature is too old, unless another connection has a new one by now
            lock(&self.direct).take_if(|now| Some(&*now) == known.as_ref());
            return self.ask(from, to);
        }
        if known.is_none() {
            *lock(&self.direct) = Some(resp.get_uri().to_string());
        }
        Ok(resp)
    }
}

/// What the connections have fetched and the file has not got yet, in the order of the file.
struct Stream {
    /// The size of the file. None when the server only gives it in one piece, which cannot be continued.
    size: Option<u64>,
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    blocks: VecDeque<Block>,
    /// The number of the first of them.
    first: usize,
    /// Where the next block starts.
    next: u64,
    /// Bytes that arrived, those before this download included.
    arrived: u64,
    heard: Instant,
    /// When this download began, and what was there before it.
    began: (Instant, u64),
    /// Why nothing arrives.
    failure: Option<Error>,
    /// Nobody wants any more of it.
    over: bool,
}

impl State {
    /// What one connection fetches in a second.
    fn block(&self) -> u64 {
        let (since, before) = self.began;
        let speed = (self.arrived - before) as f64 / since.elapsed().as_secs_f64().max(0.1);
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a speed")]
        let block = (speed / CONNECTIONS as f64) as u64;
        block.clamp(LEAST, BLOCK)
    }
}

#[derive(Default)]
struct Block {
    data: Vec<u8>,
    complete: bool,
}

impl Stream {
    /// With its first block, from `have` to `next`, under way.
    fn new(have: u64, next: u64, size: Option<u64>) -> Stream {
        let blocks = VecDeque::from([Block::default()]);
        let (heard, failure) = (Instant::now(), None);
        let state = State { blocks, first: 0, next, arrived: have, heard, began: (heard, have), failure, over: false };
        Stream { size, state: Mutex::new(state), changed: Condvar::new() }
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).unwrap_or_else(PoisonError::into_inner)
    }

    /// The next block to fetch: its number, start and end. None when there is no more to do.
    fn claim(&self) -> Option<(usize, u64, u64)> {
        let size = self.size?;
        let mut state = lock(&self.state);
        while state.blocks.len() >= AHEAD && !state.over {
            state = self.wait(state);
        }
        let (start, end) = (state.next, size.min(state.next + state.block()));
        if state.over || start == end {
            return None;
        }
        state.next = end;
        state.blocks.push_back(Block::default());
        Some((state.first + state.blocks.len() - 1, start, end))
    }

    /// Adds to a block, once there is room. False when nobody wants it any more.
    fn put(&self, block: usize, piece: &[u8]) -> bool {
        let mut state = lock(&self.state);
        loop {
            if state.over {
                return false;
            }
            let at = block - state.first;
            // only a file that comes in one piece can fill up: it is written slower than it arrives
            if state.blocks[at].data.len() as u64 <= BLOCK {
                state.blocks[at].data.extend_from_slice(piece);
                state.arrived += piece.len() as u64;
                state.heard = Instant::now();
                state.failure = None;
                self.changed.notify_all();
                return true;
            }
            state = self.wait(state);
        }
    }

    fn complete(&self, block: usize) {
        let mut state = lock(&self.state);
        let at = block - state.first;
        state.blocks[at].complete = true;
        self.changed.notify_all();
    }

    fn give_up(&self) {
        lock(&self.state).over = true;
        self.changed.notify_all();
    }

    /// What the file gets next, and how many bytes arrived in all. Empty after a moment without any, None at
    /// the end.
    fn take(&self) -> Result<Option<(Vec<u8>, u64)>> {
        let mut state = lock(&self.state);
        // without a block it is the end, or a connection is just about to ask for the next one
        let missing = |state: &State| self.size.is_some_and(|size| state.next < size);
        let nothing = |state: &State| state.blocks.front().map_or(missing(state), |b| b.data.is_empty() && !b.complete);
        let ended = |state: &State| state.failure.is_some() && self.size.is_none();
        if nothing(&state) && !ended(&state) {
            let waited = self.changed.wait_timeout(state, Duration::from_millis(200));
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        let more = missing(&state);
        let (data, complete) = match state.blocks.front_mut() {
            Some(block) => (std::mem::take(&mut block.data), block.complete),
            None if more => (Vec::new(), false),
            None => return Ok(None),
        };
        if complete {
            state.blocks.pop_front();
            state.first += 1;
        }
        if data.is_empty() && !complete && (state.heard.elapsed() > STALLED || ended(&state)) {
            let why = state.failure.take();
            return Err(why.map_or_else(|| anyhow!("stalled"), |why| why.context("was interrupted")));
        }
        self.changed.notify_all();
        Ok(Some((data, state.arrived)))
    }

    /// Fetches block after block, beginning with the one `first` is the answer for, if any.
    fn fill(&self, source: &Source, first: Option<(Response, u64, u64)>) {
        let (mut answer, mut claimed) = match first {
            Some((resp, start, end)) => (Some(resp), Some((0, start, end))),
            None => (None, self.claim()),
        };
        while let Some((block, mut at, end)) = claimed {
            while at < end {
                let resp = answer.take().map_or_else(|| self.ask(source, at, end), Ok);
                match resp.and_then(|resp| self.receive(block, &mut at, end, resp)) {
                    Ok(true) if self.size.is_none() => break,
                    Ok(true) => {}
                    Ok(false) => return,
                    Err(why) => {
                        let mut state = lock(&self.state);
                        state.failure = Some(why);
                        if state.over || self.size.is_none() {
                            self.changed.notify_all();
                            return;
                        }
                        drop(state);
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            }
            self.complete(block);
            claimed = self.claim();
        }
    }

    fn ask(&self, source: &Source, from: u64, to: u64) -> Result<Response> {
        let resp = source.ask(from, to)?;
        match resp.status().as_u16() {
            206 if size_in(&resp) == self.size => Ok(resp),
            206 => bail!("the file changed on the server"),
            status => bail!("the server answered HTTP {status}"),
        }
    }

    /// Reads one answer into its block, and moves `at` along. False when nobody wants it any more.
    fn receive(&self, block: usize, at: &mut u64, end: u64, resp: Response) -> Result<bool> {
        let mut body = resp.into_body().into_reader();
        let mut buf = vec![0u8; 256 << 10];
        let before = *at;
        loop {
            // to its very end, or the connection is not used again
            let read = body.read(&mut buf)?;
            let n = usize::try_from(end - *at).unwrap_or(read).min(read);
            if n == 0 {
                break;
            }
            if !self.put(block, &buf[..n]) {
                return Ok(false);
            }
            *at += n as u64;
        }
        if *at == before {
            bail!("the server sent nothing");
        }
        Ok(true)
    }
}

/// Download `url` to `dest`, resuming a partial `.part` file. A file that does not match `sha256`
/// is deleted before it gets its name.
/// `progress` gets the bytes done and the full size (0 while unknown) after every piece; its last
/// call, once the file is in place, has both equal. A cancelled download keeps its `.part` file.
pub fn fetch(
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
    if cancel.is_cancelled() {
        bail!("the download was cancelled");
    }
    // left by a try that ended later on
    if sha256.is_some_and(|sha256| has_sha256(dest, sha256)) {
        return Ok(());
    }
    let part = part_of(dest);
    // the window and a terminal may both fetch it: writing side by side would ruin the file. Its length
    // counts only once it is ours, and it is no longer there when the other one has just finished
    let mut file = File::options().create(true).read(true).write(true).truncate(false).open(&part)?;
    if file.try_lock().is_err() || !part.exists() {
        bail!("{} is already being downloaded by another ember", dest.display());
    }
    let mut have = file.metadata()?.len();
    let source = Source { url: url.into(), bearer: bearer.map(str::to_string), direct: Mutex::new(None) };
    let mut resp = source.ask(have, have + LEAST)?;
    if resp.status().as_u16() == 416 && size_in(&resp) != Some(have) {
        // the partial file is longer than what is there now: start over
        have = 0;
        resp = source.ask(0, LEAST)?;
    }
    let status = resp.status().as_u16();
    let total = match status {
        206 => Some(size_in(&resp).with_context(|| format!("{url} does not say how large it is"))?),
        // nothing is missing
        416 if size_in(&resp) == Some(have) => Some(have),
        200 => {
            have = 0;
            resp.body().content_length()
        }
        401 | 403 => bail!("{url} needs a login (HTTP {status}): set HF_TOKEN to a Hugging Face token"),
        _ => bail!("{url} answered HTTP {status}"),
    };

    let mut hasher = Sha256::new();
    if have > 0 {
        // told first: reading many gigabytes again takes a while
        progress(have, total.unwrap_or(0).max(have + 1));
        hash_file(&mut file, &mut hasher, cancel)?;
        file.seek(SeekFrom::End(0))?;
    } else {
        file.set_len(0)?;
    }

    let name = dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut done = have;
    if status != 416 {
        let size = total.filter(|_| status == 206);
        let end = size.map_or(u64::MAX, |size| size.min(have + LEAST));
        let stream = Arc::new(Stream::new(have, end, size));
        let mut told = have;
        let result = write_all(&stream, source, (resp, have, end), &mut file, &mut |piece, arrived| {
            hasher.update(piece);
            done += piece.len() as u64;
            if arrived > told && total.is_none_or(|t| arrived < t) {
                told = arrived;
                progress(arrived, total.unwrap_or(0));
            }
            if cancel.is_cancelled() { Err(anyhow!("was cancelled")) } else { Ok(()) }
        });
        stream.give_up();
        result.map_err(|why| anyhow!("the download of {name} {why:#}; {RESUMES}"))?;
    }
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

/// Starts the connections and writes what they fetch, in order: what is in the file is always whole up to
/// its end. They run on threads of their own, so that one that goes silent cannot make it deaf to Cancel.
fn write_all(
    stream: &Arc<Stream>,
    source: Source,
    first: (Response, u64, u64),
    file: &mut File,
    after: &mut dyn FnMut(&[u8], u64) -> Result<()>,
) -> Result<()> {
    let blocks = stream.size.map_or(1, |size| (size - first.1).div_ceil(LEAST));
    let connections = usize::try_from(blocks).map_or(CONNECTIONS, |blocks| blocks.min(CONNECTIONS));
    let (source, mut first) = (Arc::new(source), Some(first));
    for _ in 0..connections {
        let (stream, source, first) = (stream.clone(), source.clone(), first.take());
        std::thread::spawn(move || stream.fill(&source, first));
    }
    while let Some((piece, arrived)) = stream.take()? {
        file.write_all(&piece).context("could not be written")?;
        after(&piece, arrived)?;
    }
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
        let dir = std::env::temp_dir().join(format!("ember-download-test-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        dir.join("file.bin")
    }

    #[test]
    fn a_cancelled_download_stops_and_keeps_its_part_file() {
        let (url, dest, cancel) = (serve(), dest("cancel"), Cancel::default());
        let err = fetch(&url, &dest, None, None, &cancel, &|done, _| {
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
        let err = fetch(&url, &dest, None, None, &cancel, &|_, _| cancel.cancel()).unwrap_err();
        assert!(err.to_string().contains("cancelled") && started.elapsed() < Duration::from_secs(5), "{err}");
        drop(release);
    }

    #[test]
    fn progress_ends_at_the_full_size() {
        let (url, dest) = (serve(), dest("progress"));
        let calls = RefCell::new(Vec::new());
        fetch(&url, &dest, None, None, &Cancel::default(), &|done, total| calls.borrow_mut().push((done, total)))
            .unwrap();
        let calls = calls.into_inner();
        assert!(calls.len() >= 2, "more than the final call: {calls:?}");
        assert_eq!(calls.last(), Some(&(196_608, 196_608)));
        assert_eq!(std::fs::metadata(&dest).unwrap().len(), 196_608);
    }

    /// Answers every request with `reply`.
    fn answer(reply: &'static str) -> String {
        answer_by(move |_| reply)
    }

    /// Answers every request by the lines of its head.
    fn answer_by(reply: impl Fn(&[String]) -> &'static str + Send + 'static) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                let head: Vec<String> = lines.take_while(|l| !l.is_empty()).collect();
                let _ = stream.write_all(reply(&head).as_bytes());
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
        fetch(&url, &dest, None, Some(ABC), &Cancel::default(), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
    }

    #[test]
    fn what_another_ember_is_downloading_is_not_discarded() {
        let dest = dest("busy");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        discard(&dest).unwrap();
        let theirs = File::create(part_of(&dest)).unwrap();
        theirs.lock().unwrap();
        assert!(discard(&dest).is_err() && part_of(&dest).exists());
        drop(theirs);
        discard(&dest).unwrap();
        assert!(!part_of(&dest).exists());
    }

    #[test]
    fn a_file_with_the_wrong_checksum_never_gets_its_name() {
        let url = answer("HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabd");
        let dest = dest("damaged");
        let err = fetch(&url, &dest, None, Some(ABC), &Cancel::default(), &|_, _| {}).unwrap_err();
        assert!(err.to_string().contains("damaged"), "{err}");
        assert!(!dest.exists() && !dest.with_extension("bin.part").exists());
    }

    #[test]
    fn a_part_file_that_is_too_long_is_fetched_anew() {
        let url = answer_by(|head| {
            if head.iter().any(|l| l.to_lowercase().contains("bytes=0-")) {
                "HTTP/1.1 206 Part\r\nContent-Range: bytes 0-2/3\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"
            } else {
                "HTTP/1.1 416 Range\r\nContent-Range: bytes */3\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            }
        });
        let dest = dest("too-long");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(dest.with_extension("bin.part"), "abcdef").unwrap();
        fetch(&url, &dest, None, Some(ABC), &Cancel::default(), &|_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
        assert!(has_sha256(&dest, ABC) && !has_sha256(&dest, "0") && !has_sha256(Path::new("/nowhere"), ABC));
    }

    /// A file of many blocks, its parts on request, over connections that stay open. `/file.bin` leads to
    /// `/signed/N`, which is good for `good_for` answers; every seventh answer breaks off in the middle.
    fn serve_in_parts(bytes: Arc<Vec<u8>>, good_for: usize) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.bin", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, bytes, asked) = (stream.unwrap(), bytes.clone(), asked.clone());
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                    loop {
                        let head: Vec<String> = lines.by_ref().take_while(|l| !l.is_empty()).collect();
                        let Some(path) = head.first().and_then(|l| l.split(' ').nth(1)) else { return };
                        let range =
                            head.iter().find_map(|l| l.to_lowercase().strip_prefix("range: bytes=").map(String::from));
                        let (from, to) = range.as_deref().unwrap().split_once('-').unwrap();
                        let (from, to) = (from.parse::<usize>().unwrap(), to.parse::<usize>().unwrap() + 1);
                        let mut all = asked.lock().unwrap();
                        all.push(format!("{path} {from}"));
                        let signed = all.iter().filter(|a| a.starts_with("/signed")).count();
                        drop(all);
                        if path == "/file.bin" {
                            let to = signed / good_for;
                            let head =
                                format!("HTTP/1.1 302 Found\r\nLocation: /signed/{to}\r\nContent-Length: 0\r\n\r\n");
                            stream.write_all(head.as_bytes()).unwrap();
                        } else if path.rsplit('/').next().unwrap().parse::<usize>().unwrap() < (signed - 1) / good_for {
                            stream.write_all(b"HTTP/1.1 403 Expired\r\nContent-Length: 0\r\n\r\n").unwrap();
                        } else {
                            let to = to.min(bytes.len());
                            let (size, len) = (bytes.len(), to - from);
                            let head = format!(
                                "HTTP/1.1 206 Part\r\nContent-Range: bytes {from}-{}/{size}\r\nContent-Length: {len}\r\n\r\n",
                                to - 1
                            );
                            let breaks = signed % 7 == 0;
                            let sent = if breaks { from + len / 2 } else { to };
                            let _ =
                                stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&bytes[from..sent]));
                            if breaks {
                                return;
                            }
                        }
                    }
                });
            }
        });
        (url, log)
    }

    #[test]
    fn a_file_is_not_at_its_end_while_nobody_has_asked_for_the_next_block_yet() {
        let stream = Stream::new(0, 10, Some(20));
        assert!(stream.put(0, &[1; 10]));
        stream.complete(0);
        assert_eq!(stream.take().unwrap(), Some((vec![1; 10], 10)));
        assert_eq!(stream.take().unwrap(), Some((Vec::new(), 10)), "ten bytes are missing");
        let (block, start, end) = stream.claim().unwrap();
        assert_eq!((block, start, end), (1, 10, 20));
        assert!(stream.put(block, &[2; 10]));
        stream.complete(block);
        assert_eq!(stream.take().unwrap(), Some((vec![2; 10], 20)));
        assert_eq!(stream.take().unwrap(), None);
    }

    #[test]
    fn a_slow_line_gets_small_blocks() {
        let stream = Stream::new(100, 200, Some(1 << 40));
        let claimed = |arrived| {
            let mut state = lock(&stream.state);
            (state.began.0, state.arrived) = (Instant::now().checked_sub(Duration::from_secs(10)).unwrap(), arrived);
            drop(state);
            let (_, start, end) = stream.claim().unwrap();
            end - start
        };
        assert_eq!(claimed(100), LEAST);
        let some = claimed(100 + 10 * CONNECTIONS as u64 * 3 * LEAST);
        assert!((2 * LEAST..=3 * LEAST).contains(&some), "{some}");
        assert_eq!(claimed(1 << 39), BLOCK);
    }

    fn sample() -> (Arc<Vec<u8>>, String) {
        // no two blocks are alike
        let bytes: Vec<u8> = (0..500_000u32).flat_map(u32::to_le_bytes).collect();
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        (Arc::new(bytes), hex(hasher))
    }

    #[test]
    fn many_connections_put_a_file_together_in_order_past_breaks_and_old_addresses() {
        let (bytes, sha256) = sample();
        let (url, asked) = serve_in_parts(bytes.clone(), 12);
        let dest = dest("parts");
        let told = RefCell::new(Vec::new());
        fetch(&url, &dest, None, Some(&sha256), &Cancel::default(), &|done, total| {
            told.borrow_mut().push((done, total));
        })
        .unwrap();
        assert!(std::fs::read(&dest).unwrap() == *bytes);
        let told = told.into_inner();
        assert!(told.is_sorted() && told.last() == Some(&(2_000_000, 2_000_000)), "{told:?}");
        let asked = asked.lock().unwrap();
        assert!(asked.iter().any(|a| a.starts_with("/signed/2")), "a new address when the old one expired: {asked:?}");
        let addresses = asked.iter().filter_map(|a| a.strip_prefix("/signed/")?.split(' ').next());
        let addresses = addresses.collect::<std::collections::BTreeSet<_>>().len();
        let looked_up = asked.iter().filter(|a| a.starts_with("/file.bin")).count();
        assert!(looked_up <= addresses * CONNECTIONS, "once for each connection and address: {asked:?}");
    }

    #[test]
    fn a_cancelled_download_in_parts_is_whole_up_to_its_end_and_goes_on_from_there() {
        let (bytes, sha256) = sample();
        let (url, asked) = serve_in_parts(bytes.clone(), 1000);
        let (dest, cancel) = (dest("parts-cancel"), Cancel::default());
        let why = fetch(&url, &dest, None, Some(&sha256), &cancel, &|done, _| {
            if done > 700_000 {
                cancel.cancel();
            }
        })
        .unwrap_err();
        assert!(why.to_string().contains("cancelled"), "{why}");
        let part = std::fs::read(part_of(&dest)).unwrap();
        assert!(!part.is_empty() && part.len() < bytes.len() && bytes.starts_with(&part), "{}", part.len());
        asked.lock().unwrap().clear();
        fetch(&url, &dest, None, Some(&sha256), &Cancel::default(), &|_, _| {}).unwrap();
        assert!(std::fs::read(&dest).unwrap() == *bytes);
        let first = asked.lock().unwrap().iter().find(|a| a.starts_with("/file.bin")).cloned();
        assert_eq!(first, Some(format!("/file.bin {}", part.len())));
    }

    #[test]
    fn a_file_another_ember_is_fetching_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("ember-two-downloads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (dest, part) = (dir.join("file.bin"), dir.join("file.bin.part"));
        std::fs::write(&part, "theirs").unwrap();
        let theirs = std::fs::OpenOptions::new().write(true).open(&part).unwrap();
        theirs.lock().unwrap();
        let why = fetch(&serve(), &dest, None, Some("0"), &Cancel::default(), &|_, _| {}).unwrap_err();
        assert!(why.to_string().contains("another ember"), "{why}");
        drop(theirs);
        assert_eq!(std::fs::read_to_string(&part).unwrap(), "theirs");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
