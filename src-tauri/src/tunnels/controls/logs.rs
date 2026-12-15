use base64::{engine::general_purpose::STANDARD, Engine};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, LazyLock};
use tauri::{AppHandle, Emitter, Runtime};

#[derive(Clone, Serialize)]
struct Line {
    id: String,
    stream: &'static str,
    level: &'static str,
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
            stream,
            level,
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
    r#"(?i)((?:\b{FIELD}["']?\s*[:=]\s*|--{FIELD}\s+|cloudflared\s+service\s+install\s+))(?:"[^"]*"|'[^']*'|[^\s,;&]+)"#
)).unwrap()
});
static ENCODED_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"eyJ[A-Za-z0-9+/_-]{40,}={0,2}").unwrap());

static USER_INFO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"://[^/\s?#@]+@").unwrap());
static JSON_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(?:[^"\\]|\\.)*"\s*:"#).unwrap());
