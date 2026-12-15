use super::Store;
use base64::{engine::general_purpose::STANDARD, Engine};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, LazyLock};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Line {
    id: String,
    stream: String,
    level: String,
    text: String,
}

#[derive(Clone)]
pub(super) struct Output {
    send: Arc<dyn Fn(Line) + Send + Sync>,
    id: String,
    secrets: Arc<Vec<String>>,
}

impl Output {
    pub fn new(app: AppHandle<impl Runtime>, id: String, token: &[u8]) -> Result<Self, ()> {
        #[derive(Deserialize)]
        struct Payload {
            #[serde(alias = "S", alias = "ſ")]
            s: String,
        }
        let bytes = STANDARD.decode(token).map_err(|_| ())?;
        let payload: Payload = serde_json::from_slice(&bytes).map_err(|_| ())?;
        let secrets = vec![
            String::from_utf8(token.to_vec()).map_err(|_| ())?,
            payload.s.trim_end_matches('=').to_owned(),
        ];
        Ok(Self {
            send: Arc::new(move |line| {
                if update(&app.state::<Store>(), Some(line.clone())).is_err() {
                    let _ = app.emit("log-storage-error", ());
                }
                let _ = app.emit("tunnel-log", line);
            }),
            id,
            secrets: Arc::new(secrets),
        })
    }

    pub fn publish(&self, stream: &'static str, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut json = serde_json::from_str::<serde_json::Value>(text).ok();
        let mut words = text.split_whitespace();
        let first = words.next().unwrap_or_default();
        let prefix = if first.contains('T') && first.starts_with(|c: char| c.is_ascii_digit()) {
            words.next().unwrap_or_default()
        } else {
            first
        };
        let level = match json
            .as_ref()
            .and_then(|v| v["level"].as_str())
            .unwrap_or(prefix)
            .trim_matches(['[', ']', ':'])
            .to_ascii_lowercase()
            .as_str()
        {
            "wrn" | "warn" | "warning" => "warning",
            "err" | "error" | "fatal" | "ftl" | "panic" => "error",
            "inf" | "info" | "debug" | "trace" => "info",
            _ if stream == "stderr" => "error",
            _ => "info",
        };
        (self.send)(Line {
            id: self.id.clone(),
            stream: stream.into(),
            level: level.into(),
            text: match json.as_mut() {
                Some(value) => {
                    // serde_json keeps only the last occurrence of a duplicate key.
                    // Never restore the original line if it contains discarded fields.
                    let mut keys = 0;
                    if self.sanitize(value, &mut keys) || JSON_KEY.find_iter(text).count() != keys {
                        value.to_string()
                    } else {
                        text.to_owned()
                    }
                }
                _ => self.mask(text),
            },
        });
    }

    fn sanitize(&self, value: &mut Value, keys: &mut usize) -> bool {
        let mut changed = false;
        match value {
            Value::Object(map) => {
                *keys += map.len();
                for (key, mut item) in std::mem::take(map) {
                    let safe_key = self.mask(&key);
                    changed |= safe_key != key;
                    if SENSITIVE.is_match(&key) {
                        item = Value::String(MASK.into());
                        changed = true;
                    } else {
                        changed |= self.sanitize(&mut item, keys);
                    }
                    map.insert(safe_key, item);
                }
            }
            Value::Array(values) => {
                for v in values {
                    changed |= self.sanitize(v, keys);
                }
            }
            Value::String(s) => {
                let safe = self.mask(s);
                changed = safe != *s;
                *s = safe;
            }
            _ => {}
        }
        changed
    }

    fn mask(&self, text: &str) -> String {
        let mut safe = text.to_string();
        for secret in self.secrets.iter() {
            safe = safe.replace(secret, MASK);
        }
        let safe = USER_INFO.replace_all(&safe, "://[REDACTED]@");
        let safe = HEADER.replace_all(&safe, "${1}[REDACTED]");
        let safe = ASSIGNMENT.replace_all(&safe, "${1}[REDACTED]");
        ENCODED_TOKEN.replace_all(&safe, MASK).into_owned()
    }
}

const MASK: &str = "[REDACTED]";
const FIELD: &str = r"(?:[a-zA-Z0-9_.-]*(?:token|secret|password|passwd|authorization|cookie|credentials?|auth[-_]?key|api[-_]?key|access[-_]?key|private[-_]?key)|s)";
static SENSITIVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("(?i-u)^{FIELD}$")).unwrap());
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i-u)(\b(?:authorization|cookie)\b["']?\s*[:=]\s*|\b(?:bearer|basic)\s+)(?u:[^\r\n]+)"#,
    )
    .unwrap()
});
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
    r#"(?i)((?:\b{FIELD}["']?\s*[:=]\s*|--{FIELD}\s+|cloudflared\s+service\s+install\s+))(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^\s,;&]+)"#
)).unwrap()
});
static ENCODED_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"eyJ[A-Za-z0-9+/_-]{40,}={0,2}").unwrap());

static USER_INFO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"://[^/\s?#@]+@").unwrap());
static JSON_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(?:[^"\\]|\\.)*"\s*:"#).unwrap());

const WEEK: u64 = 7 * 24 * 60 * 60;
const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Event {
    timestamp: u64,
    #[serde(flatten)]
    line: Line,
}

#[derive(Default)]
pub(crate) struct History {
    rows: std::collections::VecDeque<(Event, usize)>,
    bytes: usize,
}

impl History {
    fn load(path: &std::path::Path) -> io::Result<Self> {
        let mut history = Self::default();
        let data = match fs::read_to_string(path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(history),
            Err(e) => return Err(e),
        };
        for row in data.split_inclusive('\n') {
            history
                .rows
                .push_back((serde_json::from_str(row)?, row.len()));
        }
        history.bytes = data.len();
        Ok(history)
    }

    fn save(&mut self, store: &Store, line: Option<Line>) -> io::Result<()> {
        let now = (store.log_time)();
        let path = store.dir.join("history.jsonl");
        let mut bytes = Vec::new();
        if let Some(line) = line {
            let event = Event {
                timestamp: now,
                line,
            };
            serde_json::to_writer(&mut bytes, &event)?;
            bytes.push(b'\n');
            self.bytes += bytes.len();
            self.rows.push_back((event, bytes.len()));
        }
        let before = self.bytes;
        // A wall clock adjustment can leave expired records out of order.
        self.rows.retain(|(event, size)| {
            if now.saturating_sub(event.timestamp) >= WEEK {
                self.bytes -= size;
                return false;
            }
            true
        });
        while self.bytes > MAX_BYTES {
            self.bytes -= self.rows.pop_front().unwrap().1;
        }
        if before != self.bytes {
            let mut file = tempfile::NamedTempFile::new_in(&store.dir)?;
            let mut writer = io::BufWriter::new(&mut file);
            for (event, _) in &self.rows {
                serde_json::to_writer(&mut writer, event)?;
                writer.write_all(b"\n")?;
            }
            writer.flush()?;
            drop(writer);
            file.persist(path)?;
        } else if !bytes.is_empty() {
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(path)?
                .write_all(&bytes)?;
        }
        Ok(())
    }
}

fn update(store: &Store, line: Option<Line>) -> io::Result<Vec<Event>> {
    let mut cache = store.history.lock().unwrap();
    let mut history = match cache.take() {
        Some(h) => h,
        None => History::load(&store.dir.join("history.jsonl"))?,
    };
    let read = line.is_none();
    history.save(store, line)?;
    let result = if read {
        history
            .rows
            .iter()
            .map(|(event, _)| event.clone())
            .collect()
    } else {
        vec![]
    };
    *cache = Some(history);
    Ok(result)
}

#[tauri::command]
pub(crate) fn log_history(store: State<'_, Store>) -> Result<Vec<Event>, &'static str> {
    update(&store, None).map_err(|_| "storage")
}

type Clipboard = dyn Fn(&[u8]) -> io::Result<()> + Send + Sync;
pub(crate) struct Destinations {
    pub downloads: Option<std::path::PathBuf>,
    pub clipboard: Box<Clipboard>,
}

pub(crate) fn copy_text(data: &[u8]) -> io::Result<()> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/pbcopy")
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .spawn()?;
    let result = child.stdin.take().unwrap().write_all(data);
    if !child.wait()?.success() {
        return Err(io::Error::other("clipboard"));
    }
    result
}

#[tauri::command]
pub(crate) fn share_logs(
    store: State<'_, Store>,
    targets: State<'_, Destinations>,
    destination: String,
    id: String,
    level: String,
) -> Result<Option<String>, &'static str> {
    let mut data = Vec::new();
    for event in log_history(store)? {
        if (!id.is_empty() && event.line.id != id)
            || (!level.is_empty() && event.line.level != level)
        {
            continue;
        }
        serde_json::to_writer(&mut data, &event).map_err(|_| "storage")?;
        data.push(b'\n');
    }
    if data.is_empty() {
        return Err("empty");
    }
    match destination.as_str() {
        "copy" => {
            (targets.clipboard)(&data).map_err(|_| "clipboard")?;
            Ok(None)
        }
        "export" => {
            let mut file = tempfile::Builder::new()
                .prefix("cloudflared-")
                .suffix(".jsonl")
                .tempfile_in(targets.downloads.as_ref().ok_or("storage")?)
                .map_err(|_| "storage")?;
            file.write_all(&data).map_err(|_| "storage")?;
            let (_, path) = file.keep().map_err(|_| "storage")?;
            Ok(Some(
                path.file_name().unwrap().to_string_lossy().into_owned(),
            ))
        }
        _ => Err("destination"),
    }
}

#[tauri::command]
pub(crate) fn clear_logs(store: State<'_, Store>) -> Result<(), &'static str> {
    let mut cache = store.history.lock().unwrap();
    match fs::remove_file(store.dir.join("history.jsonl")) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err("storage"),
    }
    *cache = None;
    Ok(())
}
