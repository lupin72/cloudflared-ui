pub(crate) mod external;
mod logs;
mod readiness;
use super::{list_tunnels, parse_token, Store};
use serde::Serialize;
use std::path::PathBuf;
use std::{
    collections::HashMap,
    io::Write,
    process::{Child, Command, Stdio},
    thread,
};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

pub(super) struct Processes {
    pub(super) now: Box<dyn Fn() -> Instant + Send + Sync>,
    switching: bool,
    pub(super) pids: Box<dyn Fn() -> Vec<u32> + Send + Sync>,
    exiting: bool,
    entries: HashMap<String, Entry>,
    generation: u64,
}

impl Default for Processes {
    fn default() -> Self {
        Self {
            switching: false,
            pids: Box::new(Vec::new),
            exiting: false,
            entries: HashMap::new(),
            generation: 0,
            now: Box::new(Instant::now),
        }
    }
}
struct Entry {
    since: Option<Instant>,
    generation: u64,
    child: Option<Managed>,
    // Keep ownership across process replacement, including a failed trial.
    registration: Option<external::Registration>,
    state: &'static str,
}

struct Managed {
    version: String,
    child: Child,
    _home: tempfile::TempDir,
}

impl Drop for Managed {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct Status {
    id: String,
    pub(super) state: &'static str,
    seconds: u64,
}

impl Processes {
    fn failed(&mut self, id: &str) {
        let entry = self.entries.get_mut(id).unwrap();
        entry.child.take();
        if !self.switching {
            entry.registration.take();
        }
        entry.state = "error";
    }

    pub(super) fn status(&self, id: String) -> Status {
        let state = self.entries.get(&id).map_or("stopped", |e| e.state);
        let seconds = self
            .entries
            .get(&id)
            .filter(|e| e.state == "connected")
            .and_then(|e| e.since)
            .map_or(0, |t| (self.now)().duration_since(t).as_secs());
        Status { id, state, seconds }
    }
    fn notify(&self, app: &AppHandle<impl Runtime>, id: &str) {
        let _ = app.emit("tunnel-state", self.status(id.into()));
    }
}

#[tauri::command]
pub(crate) fn tunnel_status(store: State<'_, Store>) -> Result<Vec<Status>, &'static str> {
    let tunnels = list_tunnels(store.clone())?;
    let processes = store.processes.lock().unwrap();
    Ok(tunnels
        .into_iter()
        .map(|t| processes.status(t.id))
        .collect())
}

#[tauri::command]
pub(crate) fn stop_tunnel<R: Runtime>(
    app: AppHandle<R>,
    store: State<'_, Store>,
    id: String,
) -> Result<(), &'static str> {
    let mut processes = store.processes.lock().unwrap();
    processes.entries.remove(&id).ok_or("stopped")?;
    processes.notify(&app, &id);
    Ok(())
}

#[tauri::command]
pub(crate) fn start_tunnel<R: Runtime>(
    app: AppHandle<R>,
    store: State<'_, Store>,
    id: String,
) -> Result<(), &'static str> {
    if !list_tunnels(store.clone())?.iter().any(|t| t.id == id) {
        return Err("storage");
    }
    let mut processes = store.processes.lock().unwrap();
    if processes.exiting {
        return Err("exiting");
    }
    if processes
        .entries
        .get(&id)
        .is_some_and(|e| e.state != "error")
    {
        return Err("busy");
    }
    if processes.switching {
        return Err("busy");
    }
    let registration = external::Registration::reserve(&store.dir, &id)?;
    launch(app, &mut processes, id, registration, None);
    Ok(())
}

type Executable = (PathBuf, String);
fn launch<R: Runtime>(
    app: AppHandle<R>,
    processes: &mut Processes,
    id: String,
    registration: external::Registration,
    mut trial: Option<switching::Trial>,
) {
    processes.generation += 1;
    let generation = processes.generation;
    processes.entries.insert(
        id.clone(),
        Entry {
            generation,
            since: None,
            child: None,
            registration: Some(registration),
            state: "starting",
        },
    );
    processes.notify(&app, &id);
    thread::spawn(move || {
        let store = app.state::<Store>();
        let prepared = match &trial {
            Some(t) => Ok(t.executable.clone()),
            None => crate::updates::install::verified(&app).map_err(|_| ()),
        }
        .and_then(|executable| prepare(&store, executable, &id));
        let mut processes = store.processes.lock().unwrap();
        let Some(entry) = processes
            .entries
            .get_mut(&id)
            .filter(|e| e.generation == generation)
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let result = prepared.and_then(|(mut cmd, home, token, version)| {
            let mut managed = Managed {
                version,
                child: cmd.spawn().map_err(|_| ())?,
                _home: home,
            };
            let output = logs::Output::new(app.clone(), id.clone(), &token)?;
            let endpoint = readiness::Endpoint::watch(&mut managed.child, output)?;
            entry
                .registration
                .as_mut()
                .ok_or(())?
                .publish(managed.child.id())?;
            let mut stdin = managed.child.stdin.take().unwrap();
            thread::Builder::new()
                .spawn(move || {
                    let _ = tx.send(stdin.write_all(&token).is_ok());
                })
                .map_err(|_| ())?;
            Ok((managed, endpoint))
        });
        let Ok((managed, endpoint)) = result else {
            processes.failed(&id);
            processes.notify(&app, &id);
            return;
        };
        entry.child = Some(managed);
        drop(processes);
        let launched = Instant::now();
        let mut written = false;
        let mut next = launched;
        loop {
            thread::sleep(Duration::from_millis(100));
            let target = *endpoint.lock().unwrap();
            let probe = if written && target.complete() && Instant::now() >= next {
                next = Instant::now() + Duration::from_secs(1);
                Some(target.ready())
            } else {
                None
            };
            let mut processes = store.processes.lock().unwrap();
            let now = (processes.now)();
            let Some(entry) = processes
                .entries
                .get_mut(&id)
                .filter(|e| e.generation == generation)
            else {
                return;
            };
            if !written {
                written = match rx.try_recv() {
                    Ok(true) => true,
                    Err(mpsc::TryRecvError::Empty)
                        if launched.elapsed() < Duration::from_secs(10) =>
                    {
                        false
                    }
                    _ => {
                        entry.since = None;
                        processes.failed(&id);
                        processes.notify(&app, &id);
                        return;
                    }
                };
            }
            if !matches!(entry.child.as_mut().unwrap().child.try_wait(), Ok(None)) {
                entry.since = None;
                processes.failed(&id);
                processes.notify(&app, &id);
                return;
            }
            if written && target.complete() {
                if let Some(t) = trial.take() {
                    let _ = t.started.send(());
                }
            }
            if let Some(ready) = probe {
                let state = match ready {
                    Some(true) => "connected",
                    _ if entry.state == "starting" => "starting",
                    Some(false) => "reconnecting",
                    None => "checking",
                };
                if entry.state != state {
                    // An inconclusive probe cannot establish a disconnection.
                    match ready {
                        Some(true) => entry.since = entry.since.or(Some(now)),
                        Some(false) => entry.since = None,
                        None => {}
                    }
                    entry.state = state;
                    processes.notify(&app, &id);
                }
            }
        }
    });
}

fn prepare(
    store: &Store,
    (path, version): Executable,
    id: &str,
) -> Result<(Command, tempfile::TempDir, Vec<u8>, String), ()> {
    let token = store.credentials.get(id)?;
    let raw = std::str::from_utf8(&token).map_err(|_| ())?;
    if !parse_token(raw).is_some_and(|(value, key)| key == id && raw == value) {
        return Err(());
    }
    let home = tempfile::tempdir().map_err(|_| ())?;
    std::fs::write(home.path().join("config.yml"), "{}\n").map_err(|_| ())?;
    let mut cmd = Command::new(path);
    cmd.env_clear()
        .env("HOME", home.path())
        .current_dir(home.path())
        .args([
            "tunnel",
            "--config",
            "config.yml",
            "--no-autoupdate",
            "--metrics",
            "127.0.0.1:0",
            "--output",
            "json",
            "run",
            "--token-file",
            "/dev/stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok((cmd, home, token, version))
}

pub(crate) fn shutdown(app: &AppHandle<impl Runtime>) {
    let Some(store) = app.try_state::<Store>() else {
        return;
    };
    let mut processes = store.processes.lock().unwrap();
    processes.exiting = true;
    for (id, entry) in std::mem::take(&mut processes.entries) {
        drop(entry);
        processes.notify(app, &id);
    }
}
pub(crate) mod switching;
