use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Mutex};
use tauri::{Emitter, State};

pub(crate) mod changes;
pub(crate) mod controls;
pub(crate) mod quick;
pub(crate) mod startup;

trait Credentials: Send + Sync + 'static {
    fn get(&self, id: &str) -> Result<Vec<u8>, ()>;
    fn add(&self, id: &str, token: &str) -> Result<(), ()>;
    fn replace(&self, _id: &str, _token: &[u8]) -> Result<(), ()> {
        Err(())
    }
    fn remove(&self, id: &str) -> Result<(), ()>;
}

struct Keychain(String);

impl Credentials for Keychain {
    fn get(&self, id: &str) -> Result<Vec<u8>, ()> {
        security_framework::passwords::get_generic_password(&self.0, id).map_err(|_| ())
    }
    fn add(&self, id: &str, token: &str) -> Result<(), ()> {
        // Add only, so a failed save can never overwrite an existing credential.
        security_framework::os::macos::keychain::SecKeychain::default()
            .and_then(|keys| keys.add_generic_password(&self.0, id, token.as_bytes()))
            .map_err(|_| ())
    }
    fn replace(&self, id: &str, token: &[u8]) -> Result<(), ()> {
        security_framework::passwords::set_generic_password(&self.0, id, token).map_err(|_| ())
    }
    fn remove(&self, id: &str) -> Result<(), ()> {
        security_framework::passwords::delete_generic_password(&self.0, id).map_err(|_| ())
    }
}

pub(crate) struct Store {
    dir: PathBuf,
    credentials: Box<dyn Credentials>,
    writer: Mutex<()>,
    processes: Mutex<controls::Processes>,
    history: Mutex<Option<controls::logs::History>>,
    log_time: Box<dyn Fn() -> u64 + Send + Sync>,
}
impl Store {
    pub(crate) fn local(dir: PathBuf, pids: fn() -> Vec<u32>) -> Self {
        let store = Self::new(
            dir,
            Keychain("io.github.lupin72.cloudflared-ui.tunnels".into()),
        );
        store.processes.lock().unwrap().pids = Box::new(pids);
        store
    }
    fn new(dir: PathBuf, credentials: impl Credentials) -> Self {
        Self {
            dir,
            credentials: Box::new(credentials),
            writer: Mutex::new(()),
            processes: Mutex::default(),
            history: Mutex::default(),
            log_time: Box::new(|| {
                std::time::UNIX_EPOCH
                    .elapsed()
                    .unwrap_or_default()
                    .as_secs()
            }),
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Tunnel {
    id: String,
    name: String,
    auto_start: bool,
}

#[tauri::command]
pub(crate) fn list_tunnels(store: State<'_, Store>) -> Result<Vec<Tunnel>, &'static str> {
    match std::fs::read(store.dir.join("tunnels.json")) {
        Ok(data) => serde_json::from_slice(&data).map_err(|_| "storage"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(_) => Err("storage"),
    }
}

#[tauri::command]
pub(crate) fn add_tunnel<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    store: State<'_, Store>,
    name: String,
    token: String,
    auto_start: Option<bool>,
) -> Result<Tunnel, &'static str> {
    if name.trim().is_empty() {
        return Err("invalidName");
    }
    let (token, id) = parse_token(&token).ok_or("invalidToken")?;
    let tunnel = Tunnel {
        id,
        name,
        auto_start: auto_start.unwrap_or(false),
    };

    let _guard = store.writer.lock().map_err(|_| "storage")?;
    let mut tunnels = list_tunnels(store.clone())?;
    if tunnels.iter().any(|saved| saved.id == tunnel.id) {
        return Err("duplicate");
    }
    tunnels.push(tunnel.clone());
    std::fs::create_dir_all(&store.dir).map_err(|_| "storage")?;
    let file = tempfile::NamedTempFile::new_in(&store.dir).map_err(|_| "storage")?;
    serde_json::to_writer(&file, &tunnels).map_err(|_| "storage")?;
    store
        .credentials
        .add(&tunnel.id, token)
        .map_err(|_| "keychain")?;
    if file.persist(store.dir.join("tunnels.json")).is_err() {
        store
            .credentials
            .remove(&tunnel.id)
            .map_err(|_| "cleanup")?;
        return Err("storage");
    }
    let _ = app.emit("tunnels-changed", ());
    Ok(tunnel)
}

fn parse_token(token: &str) -> Option<(&str, String)> {
    #[derive(Deserialize)]
    struct Payload {
        // Match cloudflared's case-insensitive JSON keys so serde rejects
        // duplicates even when the second value uses a different case.
        #[serde(alias = "A")]
        a: String,
        #[serde(alias = "T")]
        t: String,
        #[serde(alias = "S", alias = "ſ")]
        s: String,
    }
    let words: Vec<_> = token.split_ascii_whitespace().collect();
    let token = match words.as_slice() {
        [raw]
        | ["cloudflared", "service", "install", raw]
        | ["sudo", "cloudflared", "service", "install", raw] => *raw,
        _ => return None,
    };

    let payload: Payload = serde_json::from_slice(&STANDARD.decode(token).ok()?).ok()?;
    let id = uuid::Uuid::parse_str(&payload.t).ok()?;
    if id.is_nil()
        || payload.a.len() != 32
        || !payload.a.bytes().all(|b| b.is_ascii_hexdigit())
        || STANDARD.decode(payload.s).ok()?.len() < 32
    {
        return None;
    }
    Some((token, id.to_string()))
}

#[cfg(test)]
mod tests;
