pub(crate) mod external;
pub(crate) mod logs;
mod readiness;
pub(crate) mod recovery;
mod retry;
use super::{list_tunnels, parse_token, Store};
use serde::Serialize;
use sha2::{Digest, Sha256};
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
    online: Option<bool>,
    exiting: bool,
    entries: HashMap<String, Entry>,
    rejected: HashMap<String, [u8; 32]>,
    generation: u64,
}

impl Default for Processes {
    fn default() -> Self {
        Self {
            switching: false,
            pids: Box::new(Vec::new),
            online: None,
            exiting: false,
            entries: HashMap::new(),
            generation: 0,
            rejected: HashMap::new(),
            now: Box::new(Instant::now),
        }
    }
}
struct Entry {
    outage: recovery::Outage,
    retry: retry::Retry,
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
    #[serde(rename = "retryIn", skip_serializing_if = "Option::is_none")]
    retry_in: Option<u64>,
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
        let retry_in = self
            .entries
            .get(&id)
            .and_then(|e| e.retry.remaining((self.now)()));
        Status {
            id,
            state,
            seconds,
            retry_in,
        }
    }
    // A managed process already holds the reservation until it stops.
    pub(super) fn reserve_change(
        &self,
        store: &Store,
        id: &str,
    ) -> Result<Option<external::Registration>, &'static str> {
        if self.switching {
            return Err("busy");
        }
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
        self.rejected.remove(id);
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
    // A rejected session has already exited. Stopping cannot clear its credential error.
    if processes.rejected.contains_key(&id) {
        return Err("stopped");
    }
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
    let mut processes = store.processes.lock().unwrap();
    if !list_tunnels(store.clone())?.iter().any(|t| t.id == id) {
        return Err("storage");
    }
    if processes.switching {
        return Err("busy");
    }
    if processes.exiting {
        return Err("exiting");
    }
    if processes
        .entries
        .get(&id)
        .is_some_and(|e| !matches!(e.state, "error" | "rejected"))
    {
        return Err("busy");
    }
    let registration = external::Registration::reserve(&store.dir, &id)?;
    if let Some(previous) = processes.rejected.get(&id).copied() {
        let session = processes.entries.get(&id).map(|e| e.generation);
        drop(processes);
        let token = store.credentials.get(&id).map_err(|_| "keychain")?;
        if previous == <[u8; 32]>::from(Sha256::digest(&token)) {
            return Err("rejected");
        }
        processes = store.processes.lock().unwrap();
        if processes.switching {
            return Err("busy");
        }
        if processes.exiting {
            return Err("exiting");
        }
        if processes.rejected.get(&id) != Some(&previous)
            || processes.entries.get(&id).map(|e| e.generation) != session
        {
            return Err("busy");
        }
        processes.rejected.remove(&id);
    }
    launch(app, &mut processes, id, registration, None, None);
    Ok(())
}

pub(super) fn restart_if_running<R: Runtime>(
    app: AppHandle<R>,
    processes: &mut Processes,
    id: String,
    reservation: Option<external::Registration>,
    token: &[u8],
) {
    if processes.rejected.get(&id) == Some(&Sha256::digest(token).into()) {
        return;
    }
    if processes
        .entries
        .get(&id)
        .is_some_and(|entry| entry.state != "error")
    {
        if let Some(registration) = processes.detach(&app, &id).or(reservation) {
            launch(app, processes, id, registration, None, None);
        }
    }
}

type Executable = (PathBuf, String);
pub(super) fn recover<R: Runtime>(
    app: AppHandle<R>,
    processes: &mut Processes,
    id: String,
    registration: external::Registration,
    token: Vec<u8>,
) {
    launch(app, processes, id, registration, None, Some(token));
}

fn launch<R: Runtime>(
    app: AppHandle<R>,
    processes: &mut Processes,
    id: String,
    registration: external::Registration,
    mut trial: Option<switching::Trial>,
    mut recovery_token: Option<Vec<u8>>,
) {
    processes.generation += 1;
    let generation = processes.generation;
    let now = (processes.now)();
    // A version switch replaces the child, but only /ready can end an outage.
    let mut outage = trial
        .as_ref()
        .and_then(|_| processes.entries.get(&id))
        .map_or(recovery::Outage::Connected, |previous| previous.outage);
    outage.disconnect(now);
    processes.entries.insert(
        id.clone(),
        Entry {
            outage,
            retry: Default::default(),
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
        loop {
            let prepared = match &trial {
                Some(t) => Ok(t.executable.clone()),
                None => crate::updates::install::verified(&app).map_err(|_| ()),
            }
            .and_then(|executable| prepare(&store, executable, &id, recovery_token.take()));
            let mut processes = store.processes.lock().unwrap();
            let Some(entry) = processes
                .entries
                .get_mut(&id)
                .filter(|e| e.generation == generation)
            else {
                return;
            };
            let Ok((mut cmd, home, token, version)) = prepared else {
                entry.state = "error";
                if trial.is_none() {
                    entry.registration.take();
                }
                processes.notify(&app, &id);
                return;
            };
            let fingerprint = Sha256::digest(&token).into();
            let (tx, rx) = mpsc::channel();
            let result: Result<_, ()> = (|| {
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
            })();
            let Ok((managed, readiness::Watch { endpoint, readers })) = result else {
                drop(processes);
                if !retry::wait(&store, &app, &id, generation) {
                    return;
                }
                continue;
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
                        _ => break,
                    };
                }
                if !matches!(entry.child.as_mut().unwrap().child.try_wait(), Ok(None)) {
                    break;
                }
                if written && target.complete() {
                    if let Some(t) = trial.take() {
                        let _ = t.started.send(());
                    }
                }
                let previous = entry.state;
                if let Some(ready) = probe {
                    if ready == Some(true) {
                        endpoint.lock().unwrap().rejected = false;
                        entry.retry = Default::default();
                        entry.outage = recovery::Outage::Connected;
                    } else if ready == Some(false) {
                        entry.outage.disconnect(now);
                    }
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
                    }
                }
                entry.outage.check(&app, &id, now);
                if entry.state != previous {
                    processes.notify(&app, &id);
                }
            }
            // Reap before waiting for the final registration message on either pipe.
            {
                let mut processes = store.processes.lock().unwrap();
                let Some(entry) = processes
                    .entries
                    .get_mut(&id)
                    .filter(|e| e.generation == generation)
                else {
                    return;
                };
                entry.child.take();
            }
            for reader in readers {
                let _ = reader.join();
            }
            if endpoint.lock().unwrap().rejected {
                let mut processes = store.processes.lock().unwrap();
                let Some(entry) = processes
                    .entries
                    .get_mut(&id)
                    .filter(|e| e.generation == generation)
                else {
                    return;
                };
                entry.registration.take();
                entry.state = "rejected";
                entry.since = None;
                processes.rejected.insert(id.clone(), fingerprint);
                processes.notify(&app, &id);
                return;
            }
            if !retry::wait(&store, &app, &id, generation) {
                return;
            }
        }
    });
}

fn prepare(
    store: &Store,
    (path, version): Executable,
    id: &str,
    recovery_token: Option<Vec<u8>>,
) -> Result<(Command, tempfile::TempDir, Vec<u8>, String), ()> {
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
