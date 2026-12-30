//! Reads the header of a GGUF file (not the tensors themselves), enough to know what a file is.

use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    /// A string too long to keep (a chat template, for instance).
    LongStr,
    Array(u64),
}

#[derive(Debug, Default, Clone)]
pub struct Meta {
    pub kv: BTreeMap<String, Value>,
    /// Where the word table starts among the tensors' bytes, and where the next tensor does.
    table: Option<(u64, Option<u64>)>,
}

/// A table with a row for every word, or pair of words. The engine leaves it in the file and reads only the
/// rows it needs, so it takes neither GPU memory nor normal RAM. A third to a half of a Qwen4 model.
const TABLE: &str = "per_layer_token_embd.weight";

impl Meta {
    pub fn str(&self, key: &str) -> Option<&str> {
        match self.kv.get(key) {
            Some(Value::Str(s)) => Some(s),
            _ => None,
        }
    }
    fn int(&self, key: &str) -> Option<u64> {
        match self.kv.get(key) {
            Some(Value::Int(i)) => u64::try_from(*i).ok(),
            _ => None,
        }
    }
    pub fn arch(&self) -> &str {
        self.str("general.architecture").unwrap_or("")
    }
    /// The context length the model was trained for.
    pub fn ctx_train(&self) -> Option<u32> {
        self.int(&format!("{}.context_length", self.arch())).map(|n| u32::try_from(n).unwrap_or(u32::MAX))
    }
    /// Size of the vectors the model works with. A drafter only fits a model of the same size.
    pub fn width(&self) -> Option<u64> {
        self.int(&format!("{}.embedding_length", self.arch()))
    }
    /// A mixture of experts: it uses a few of its parts for each word, so the others can wait in normal RAM.
    pub fn has_experts(&self) -> bool {
        self.int(&format!("{}.expert_count", self.arch())).is_some_and(|n| n > 0)
    }
    /// Its last layers guess the words after the next one: a drafter inside the model.
    pub fn has_drafter(&self) -> bool {
        self.int(&format!("{}.nextn_predict_layers", self.arch())).is_some_and(|n| n > 0)
    }
    /// The model comes with a word table, in this file or in another part.
    pub fn has_table(&self) -> bool {
        ["ple.layers", "embedding_length_per_layer_input"]
            .iter()
            .any(|key| self.kv.contains_key(&format!("{}.{key}", self.arch())))
    }
    /// Bytes of the word table in this file of `size` bytes.
    pub fn table_bytes(&self, size: u64) -> u64 {
        self.table.map_or(0, |(from, to)| to.unwrap_or(size).saturating_sub(from).min(size))
    }
    pub fn is_projector(&self) -> bool {
        matches!(self.str("general.type"), Some("mmproj" | "projector")) || self.arch() == "clip"
    }
    pub fn has_chat_template(&self) -> bool {
        self.kv.contains_key("tokenizer.chat_template")
    }
}

const MAX_KEEP: u64 = 4096;
const MAX_STR: u64 = 256 << 20;

fn fixed_size(ty: u32) -> Option<u64> {
    Some(match ty {
        0 | 1 | 7 => 1,
        2 | 3 => 2,
        4..=6 => 4,
        10..=12 => 8,
        _ => return None,
    })
}

struct Reader<R> {
    r: R,
}

impl<R: Read + Seek> Reader<R> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut b = [0u8; N];
        self.r.read_exact(&mut b).context("file ends inside the GGUF header")?;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.bytes()?))
    }
    fn skip(&mut self, n: u64) -> Result<()> {
        self.r.seek_relative(i64::try_from(n).context("GGUF header is corrupt")?)?;
        Ok(())
    }
    /// Reads a string, or skips it and returns None when it is longer than `MAX_KEEP`.
    fn string(&mut self) -> Result<Option<String>> {
        let len = self.u64()?;
        if len > MAX_STR {
            bail!("GGUF header is corrupt (string of {len} bytes)");
        }
        if len > MAX_KEEP {
            self.skip(len)?;
            return Ok(None);
        }
        let mut buf = vec![0u8; usize::try_from(len).context("GGUF string is too long")?];
        self.r.read_exact(&mut buf).context("file ends inside the GGUF header")?;
        Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
    }
    /// Finds the word table in the list of tensors that follows the metadata.
    fn table(&mut self, tensors: u64) -> Result<Option<(u64, Option<u64>)>> {
        let (mut from, mut starts) = (None, Vec::new());
        for _ in 0..tensors {
            let name = self.string()?;
            let dimensions = self.u32()?;
            // their sizes, then the tensor's type
            self.skip(u64::from(dimensions) * 8 + 4)?;
            let start = self.u64()?;
            starts.push(start);
            if name.as_deref() == Some(TABLE) {
                from = Some(start);
            }
        }
        Ok(from.map(|from| (from, starts.into_iter().filter(|start| *start > from).min())))
    }
    fn value(&mut self, ty: u32) -> Result<Value> {
        Ok(match ty {
            0 => Value::Int(i64::from(self.bytes::<1>()?[0])),
            1 => Value::Int(i64::from(self.bytes::<1>()?[0].cast_signed())),
            2 => Value::Int(i64::from(u16::from_le_bytes(self.bytes()?))),
            3 => Value::Int(i64::from(i16::from_le_bytes(self.bytes()?))),
            4 => Value::Int(i64::from(self.u32()?)),
            5 => Value::Int(i64::from(i32::from_le_bytes(self.bytes()?))),
            6 => Value::Float(f64::from(f32::from_le_bytes(self.bytes()?))),
            7 => Value::Bool(self.bytes::<1>()?[0] != 0),
            8 => self.string()?.map_or(Value::LongStr, Value::Str),
            9 => {
                let elem = self.u32()?;
                let count = self.u64()?;
                if let Some(size) = fixed_size(elem) {
                    self.skip(count.checked_mul(size).context("GGUF header is corrupt")?)?;
                } else if elem == 8 {
                    for _ in 0..count {
                        let len = self.u64()?;
                        if len > MAX_STR {
                            bail!("GGUF header is corrupt (string of {len} bytes)");
                        }
                        self.skip(len)?;
                    }
                } else {
                    bail!("GGUF header uses an array of type {elem}, which ember cannot read");
                }
                Value::Array(count)
            }
            10 => Value::Int(self.u64()?.cast_signed()),
            11 => Value::Int(i64::from_le_bytes(self.bytes()?)),
            12 => Value::Float(f64::from_le_bytes(self.bytes()?)),
            other => bail!("GGUF header uses value type {other}, which ember cannot read"),
        })
    }
}

pub fn parse<R: Read + Seek>(r: R) -> Result<Meta> {
    let mut meta = Meta::default();
    parse_into(r, &mut meta)?;
    Ok(meta)
}

/// What the first bytes of a file say, when the rest of it is not there.
pub fn parse_start(bytes: &[u8]) -> Meta {
    let mut meta = Meta::default();
    // it ends in the middle of the header: what came before that counts
    parse_into(std::io::Cursor::new(bytes), &mut meta).ok();
    meta
}

fn parse_into<R: Read + Seek>(r: R, meta: &mut Meta) -> Result<()> {
    let mut rd = Reader { r };
    if &rd.bytes::<4>()? != b"GGUF" {
        bail!("not a GGUF file");
    }
    let version = rd.u32()?;
    if !(2..=3).contains(&version) {
        bail!("GGUF version {version} is not supported");
    }
    let tensors = rd.u64()?;
    let count = rd.u64()?;
    if count > 1_000_000 {
        bail!("GGUF header is corrupt ({count} metadata entries)");
    }
    for _ in 0..count {
        let key = rd.string()?.context("GGUF header is corrupt (oversized key)")?;
        let ty = rd.u32()?;
        let value = rd.value(ty)?;
        meta.kv.insert(key, value);
    }
    // the metadata counts without it
    meta.table = rd.table(tensors).ok().flatten();
    Ok(())
}

/// What a file is. It has to be read past every word the model knows, so the answer is kept until the file
/// changes.
pub fn read(path: &Path) -> Result<Arc<Meta>> {
    type Known = HashMap<PathBuf, ((u64, Option<SystemTime>), Arc<Meta>)>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let is = file.metadata().map(|m| (m.len(), m.modified().ok()))?;
    if let Some((_, meta)) = known().get(path).filter(|(was, _)| *was == is) {
        return Ok(meta.clone());
    }
    let meta = parse(BufReader::with_capacity(1 << 16, file));
    let meta = Arc::new(meta.with_context(|| format!("cannot read {}", path.display()))?);
    known().insert(path.into(), (is, meta.clone()));
    Ok(meta)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Cursor;

    fn s(out: &mut Vec<u8>, v: &str) {
        out.extend((v.len() as u64).to_le_bytes());
        out.extend(v.as_bytes());
    }

    /// A small but structurally complete GGUF header.
    pub fn sample(arch: &str, ctx: u32) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(b"GGUF");
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(6u64.to_le_bytes());
        s(&mut b, "general.architecture");
        b.extend(8u32.to_le_bytes());
        s(&mut b, arch);
        // a string array, as the tokenizer vocabulary is stored
        s(&mut b, "tokenizer.ggml.tokens");
        b.extend(9u32.to_le_bytes());
        b.extend(8u32.to_le_bytes());
        b.extend(3u64.to_le_bytes());
        for t in ["a", "bc", ""] {
            s(&mut b, t);
        }
        // a fixed-size array
        s(&mut b, "tokenizer.ggml.scores");
        b.extend(9u32.to_le_bytes());
        b.extend(6u32.to_le_bytes());
        b.extend(3u64.to_le_bytes());
        b.extend([0u8; 12]);
        // a long string that must be skipped, not kept
        s(&mut b, "tokenizer.chat_template");
        b.extend(8u32.to_le_bytes());
        s(&mut b, &"x".repeat(5000));
        s(&mut b, &format!("{arch}.context_length"));
        b.extend(4u32.to_le_bytes());
        b.extend(ctx.to_le_bytes());
        s(&mut b, "general.alignment");
        b.extend(10u32.to_le_bytes());
        b.extend(32u64.to_le_bytes());
        b
    }

    #[test]
    fn a_file_is_read_again_only_when_it_changed() {
        let path = std::env::temp_dir().join(format!("ember-gguf-known-{}.gguf", std::process::id()));
        std::fs::write(&path, sample("qwen4", 4096)).unwrap();
        let first = read(&path).unwrap();
        assert!(Arc::ptr_eq(&first, &read(&path).unwrap()));
        std::fs::write(&path, sample("muse-glimmer", 8192)).unwrap();
        assert_eq!(read(&path).unwrap().ctx_train(), Some(8192));
        std::fs::remove_file(&path).unwrap();
        assert!(read(&path).is_err());
    }

    #[test]
    fn reads_values_after_arrays_and_long_strings() {
        let m = parse(Cursor::new(sample("muse-glimmer", 1_048_576))).unwrap();
        assert_eq!(m.arch(), "muse-glimmer");
        assert_eq!(m.ctx_train(), Some(1_048_576));
        assert!(m.has_chat_template());
        assert_eq!(m.kv["tokenizer.ggml.tokens"], Value::Array(3));
        assert_eq!(m.kv["general.alignment"], Value::Int(32));
        assert!(!m.is_projector());
    }

    /// The second part of a split Qwen4 model: hardly any metadata, and the word table between two tensors.
    pub fn sample_with_table(after: Option<u64>) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(b"GGUF");
        b.extend(3u32.to_le_bytes());
        b.extend(if after.is_some() { 3u64 } else { 2 }.to_le_bytes());
        b.extend(1u64.to_le_bytes());
        s(&mut b, "split.no");
        b.extend(2u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        let tensors = [("blk.0.weight", 0), (TABLE, 100)].into_iter().chain(after.map(|at| ("output.weight", at)));
        for (name, at) in tensors {
            s(&mut b, name);
            b.extend(2u32.to_le_bytes());
            b.extend([0u8; 16]);
            b.extend(20u32.to_le_bytes());
            b.extend(u64::to_le_bytes(at));
        }
        b
    }

    #[test]
    fn the_word_table_is_found_and_measured() {
        let table = |bytes: Vec<u8>| parse(Cursor::new(bytes)).unwrap().table_bytes(1000);
        assert_eq!(table(sample_with_table(Some(700))), 600);
        assert_eq!(table(sample_with_table(None)), 900, "the last tensor goes on to the end");
        assert_eq!(table(sample("muse-glimmer", 4096)), 0);
        let mut meta = parse(Cursor::new(sample("qwen4exp", 4096))).unwrap();
        assert!(!meta.has_table());
        meta.kv.insert("qwen4exp.ple.layers".into(), Value::Array(1));
        assert!(meta.has_table());
    }

    #[test]
    fn rejects_other_files_and_truncated_headers() {
        assert!(parse(Cursor::new(b"PK\x03\x04 not a model".to_vec())).is_err());
        let mut cut = sample("llama", 4096);
        cut.truncate(cut.len() - 5);
        assert_eq!(parse_start(&cut).ctx_train(), Some(4096), "what came before the cut");
        assert!(parse(Cursor::new(cut)).is_err());
    }
}
