pub(crate) mod external;
mod logs;
mod readiness;
use super::{list_tunnels, parse_token, Store};
use crate::cloudflared::Bundle;
use serde::Serialize;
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
    pub(super) pids: Box<dyn Fn() -> Vec<u32> + Send + Sync>,
    exiting: bool,
    entries: HashMap<String, Entry>,
    generation: u64,
}

impl Default for Processes {
    fn default() -> Self {
        Self {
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
    registration: Option<external::Registration>,
    state: &'static str,
}

struct Managed {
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
    // A managed process already holds the reservation until it stops.
    pub(super) fn reserve_change(
        &self,
        store: &Store,
        id: &str,
    ) -> Result<Option<external::Registration>, &'static str> {
        if self
            .entries
            .get(id)
            .is_some_and(|e| e.registration.is_some())
        {
            Ok(None)
        } else {
            external::Registration::reserve(&store.dir, id).map(Some)
        }
    }

    pub(super) fn detach(
        &mut self,
        app: &AppHandle<impl Runtime>,
        id: &str,
    ) -> Option<external::Registration> {
        let entry = self.entries.remove(id)?;
        drop(entry.child);
        self.notify(app, id);
        entry.registration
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
    if !processes.entries.contains_key(&id) {
        return Err("stopped");
    }
    processes.detach(&app, &id);
    Ok(())
}

#[tauri::command]
pub(crate) fn start_tunnel<R: Runtime>(
    app: AppHandle<R>,
    store: State<'_, Store>,
    id: String,
) -> Result<(), &'static str> {
    let mut processes = store.processes.lock().unwrap();
    if !list_tunnels(store.clone())?.iter().any(|t| t.id == id) {
        return Err("storage");
    }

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
    let registration = external::Registration::reserve(&store.dir, &id)?;
    launch(app, &mut processes, id, registration, None);
    Ok(())
}

pub(super) fn restart_if_running<R: Runtime>(
    app: AppHandle<R>,
    processes: &mut Processes,
    id: String,
) {
    if processes
        .entries
        .get(&id)
        .is_some_and(|entry| entry.state != "error")
    {
        if let Some(registration) = processes.detach(&app, &id) {
            launch(app, processes, id, registration, None);
        }
    }
}

pub(super) fn launch<R: Runtime>(
    app: AppHandle<R>,
    processes: &mut Processes,
    id: String,
    registration: external::Registration,
    recovery_token: Option<Vec<u8>>,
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
        let prepared = prepare(&store, &app.state::<Bundle>(), &id, recovery_token);
        let mut processes = store.processes.lock().unwrap();
        let Some(entry) = processes
            .entries
            .get_mut(&id)
            .filter(|e| e.generation == generation)
        else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let result = prepared.and_then(|(mut cmd, home, token)| {
            let mut managed = Managed {
                child: cmd.spawn().map_err(|_| ())?,
                _home: home,
            };
            let output = logs::Output::new(app.clone(), id.clone(), &token)?;
            let endpoint = readiness::Endpoint::watch(&mut managed.child, output)?;
            entry
                .registration
                .as_mut()
                .unwrap()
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
            entry.registration.take();
            entry.state = "error";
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
                        entry.child.take();
                        entry.registration.take();
                        entry.state = "error";
                        processes.notify(&app, &id);
                        return;
                    }
                };
            }
            if !matches!(entry.child.as_mut().unwrap().child.try_wait(), Ok(None)) {
                entry.since = None;
                entry.child.take();
                entry.registration.take();
                entry.state = "error";
                processes.notify(&app, &id);
                return;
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
    bundle: &Bundle,
    id: &str,
    recovery_token: Option<Vec<u8>>,
) -> Result<(Command, tempfile::TempDir, Vec<u8>), ()> {
    let (path, _) = bundle.verified().map_err(|_| ())?;
    let token = match recovery_token {
        Some(token) => token,
        None => store.credentials.get(id)?,
    };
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
    Ok((cmd, home, token))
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
