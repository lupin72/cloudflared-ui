use super::*;

impl Processes {
    fn finish_switch(&mut self) {
        self.switching = false;
        for entry in self.entries.values_mut().filter(|e| e.state == "error") {
            entry.registration.take();
        }
    }

    fn affected(&self) -> impl Iterator<Item = &String> {
        self.entries
            .iter()
            .filter(|(_, e)| e.child.is_some() || e.state == "starting")
            .map(|(id, _)| id)
    }

    fn consent(&self, interrupt: &[String]) -> Result<(), &'static str> {
        if self.exiting {
            return Err("exiting");
        }
        if self.affected().any(|id| !interrupt.contains(id)) {
            return Err("consent");
        }
        Ok(())
    }
}

pub(crate) fn check(store: &Store, interrupt: &[String]) -> Result<(), &'static str> {
    store.processes.lock().unwrap().consent(interrupt)
}

#[derive(Serialize)]
pub(crate) struct Running {
    id: String,
    name: String,
    version: Option<String>,
}

pub(crate) fn running(store: State<'_, Store>) -> Result<Vec<Running>, &'static str> {
    let tunnels = list_tunnels(store.clone())?;
    let processes = store.processes.lock().unwrap();
    Ok(processes
        .affected()
        .map(|id| Running {
            id: id.clone(),
            name: tunnels
                .iter()
                .find(|t| t.id == *id)
                .map_or_else(|| id.clone(), |t| t.name.clone()),
            version: processes.entries[id]
                .child
                .as_ref()
                .map(|m| m.version.clone()),
        })
        .collect())
}

pub(super) struct Trial {
    pub(super) executable: Executable,
    pub(super) started: mpsc::Sender<()>,
}

// Keep the old selection on disk until every surviving child has announced
// its connector and metrics endpoint. Connectivity is still reported by /ready.
pub(crate) fn activate<R: Runtime>(
    app: &AppHandle<R>,
    interrupt: &[String],
    executable: Executable,
    commit: impl FnOnce() -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let store = app.state::<Store>();
    let mut processes = store.processes.lock().unwrap();
    processes.consent(interrupt)?;
    processes.switching = true;
    let ids: Vec<_> = processes.affected().cloned().collect();
    let trials = start(app, &mut processes, ids, executable);
    drop(processes);
    let (mut processes, started) = wait(&store, &trials);
    let result = if processes.exiting {
        Err("exiting")
    } else if !started {
        Err("startup")
    } else {
        commit()
    };
    if result.is_err() && !processes.exiting {
        drop(processes);
        let previous = crate::updates::install::verified(app);
        processes = store.processes.lock().unwrap();
        let ids = trials
            .iter()
            .filter(|t| t.current(&processes) && !processes.rejected.contains_key(&t.id))
            .map(|t| t.id.clone())
            .collect();
        if let Ok(previous) = previous {
            let recovery = start(app, &mut processes, ids, previous);
            drop(processes);
            let (guard, recovered) = wait(&store, &recovery);
            processes = guard;
            if !recovered {
                processes.finish_switch();
                return Err("recovery");
            }
        } else {
            processes.finish_switch();
            return Err("recovery");
        }
    }
    processes.finish_switch();
    result
}

struct Attempt {
    id: String,
    generation: u64,
    rx: mpsc::Receiver<()>,
}
impl Attempt {
    fn current(&self, p: &Processes) -> bool {
        p.entries
            .get(&self.id)
            .is_some_and(|e| e.generation == self.generation)
    }
}

fn start(
    app: &AppHandle<impl Runtime>,
    processes: &mut Processes,
    ids: Vec<String>,
    executable: Executable,
) -> Vec<Attempt> {
    ids.into_iter()
        .map(|id| {
            let (started, rx) = mpsc::channel();
            let registration = processes
                .entries
                .get_mut(&id)
                .unwrap()
                .registration
                .take()
                .expect("active tunnel owns its registration");
            launch(
                app.clone(),
                processes,
                id.clone(),
                registration,
                Some(Trial {
                    executable: executable.clone(),
                    started,
                }),
                None,
            );
            Attempt {
                id,
                generation: processes.generation,
                rx,
            }
        })
        .collect()
}

fn wait<'a>(store: &'a Store, trials: &[Attempt]) -> (std::sync::MutexGuard<'a, Processes>, bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    for t in trials {
        if t.rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_err()
        {
            let p = store.processes.lock().unwrap();
            if t.current(&p) {
                return (p, false);
            }
        }
    }
    let p = store.processes.lock().unwrap();
    let started = trials
        .iter()
        .all(|t| !t.current(&p) || p.entries[&t.id].child.is_some());
    (p, started)
}
