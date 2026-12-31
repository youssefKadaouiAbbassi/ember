//! Small HTTP helpers shared by the GitHub, Hugging Face and local-server calls.

use crate::download::CONNECTIONS;
use anyhow::{Context, Result, anyhow, bail};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::io::Read;
use std::sync::LazyLock;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig};

fn builder() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent("ember")
        .timeout_connect(Some(Duration::from_secs(20)))
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
}

/// For everything on the internet. Its connections stay open for the next request: making one anew
/// takes longer than most answers.
pub fn agent() -> &'static ureq::Agent {
    static AGENT: LazyLock<ureq::Agent> =
        LazyLock::new(|| builder().max_idle_connections_per_host(CONNECTIONS).build().into());
    &AGENT
}

/// A question that must be answered in full within a minute.
fn ask(url: &str, bearer: Option<&str>) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    let within_a_minute = agent().get(url).config().timeout_global(Some(Duration::from_mins(1))).build();
    authorized(within_a_minute, bearer)
}

/// For the engine on this computer, which a proxy cannot reach.
pub fn local_agent(secs: u64) -> ureq::Agent {
    builder().timeout_global(Some(Duration::from_secs(secs))).proxy(None).build().into()
}

/// What the engine on this computer says at `path`. None when it does not answer in 2 s.
pub fn local_json(port: u16, path: &str) -> Option<Value> {
    local_agent(2).get(&format!("http://127.0.0.1:{port}{path}")).call().ok()?.body_mut().read_json().ok()
}

pub fn authorized<B>(req: ureq::RequestBuilder<B>, bearer: Option<&str>) -> ureq::RequestBuilder<B> {
    match bearer {
        Some(token) => req.header("Authorization", format!("Bearer {token}")),
        None => req,
    }
}

/// GET a JSON document. `query` is encoded for the URL, `bearer` is sent as an Authorization header.
pub fn get_json<T: DeserializeOwned>(url: &str, query: &[(&str, &str)], bearer: Option<&str>) -> Result<T> {
    get_json_or_status(url, query, bearer)?.map_err(|(status, body)| refused(url, status, &body))
}

pub fn refused(url: &str, status: u16, body: &str) -> anyhow::Error {
    anyhow!("{url} answered HTTP {status}: {}", body.chars().take(300).collect::<String>())
}

/// Like `get_json`; an answer other than 200 comes back as its status and text, for callers
/// that give each status its own meaning.
pub fn get_json_or_status<T: DeserializeOwned>(
    url: &str,
    query: &[(&str, &str)],
    bearer: Option<&str>,
) -> Result<std::result::Result<T, (u16, String)>> {
    let mut req = ask(url, bearer).header("Accept", "application/json");
    for (k, v) in query {
        req = req.query(k, v);
    }
    let mut resp = req.call().with_context(|| format!("cannot reach {url}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Ok(Err((status, resp.body_mut().read_to_string().unwrap_or_default())));
    }
    let json = resp
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_json()
        .with_context(|| format!("{url} gave an answer that ember does not understand"))?;
    Ok(Ok(json))
}

/// Sends a question whose answer has to be there, whole or in part.
fn answered(url: &str, req: ureq::RequestBuilder<ureq::typestate::WithoutBody>) -> Result<ureq::Body> {
    let resp = req.call().with_context(|| format!("cannot reach {url}"))?;
    let status = resp.status().as_u16();
    if status != 200 && status != 206 {
        bail!("{url} answered HTTP {status}");
    }
    Ok(resp.into_body())
}

/// GET a short text.
pub fn get_text(url: &str) -> Result<String> {
    Ok(answered(url, ask(url, None))?.read_to_string()?)
}

/// The first `count` bytes of a file.
pub fn first_bytes(url: &str, count: u64, bearer: Option<&str>) -> Result<Vec<u8>> {
    let req = ask(url, bearer).header("Range", format!("bytes=0-{}", count.saturating_sub(1)));
    let mut bytes = Vec::new();
    answered(url, req)?.into_reader().take(count).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Asks everything at the same time and gives the answers in the order of the questions.
pub fn at_once<Q: Sync, A: Send>(questions: &[Q], ask: impl Fn(&Q) -> Result<A> + Sync) -> Result<Vec<A>> {
    std::thread::scope(|scope| {
        let asked: Vec<_> = questions.iter().map(|q| scope.spawn(|| ask(q))).collect();
        asked.into_iter().map(|a| a.join().unwrap_or_else(|_| bail!("a question to the internet failed"))).collect()
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn a_page_that_says_not_found_is_no_answer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/nightly-tag.txt", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
            lines.take_while(|l| !l.is_empty()).for_each(drop);
            let _ = stream.write_all(b"HTTP/1.1 404 Gone\r\nContent-Length: 5\r\nConnection: close\r\n\r\nb1234");
        });
        assert!(get_text(&url).unwrap_err().to_string().contains("404"));
    }

    #[test]
    fn a_file_is_as_large_in_the_terminal_as_in_the_window() {
        assert_eq!(human_size(13_682_000_000), "12.74 GB");
    }
}
