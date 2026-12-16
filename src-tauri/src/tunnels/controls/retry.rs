use super::{external::Registration, AppHandle, Runtime, Store};
use std::{
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Retry {
    delay: u64,
    deadline: Option<Instant>,
}

impl Retry {
    pub(super) fn resume(&mut self, now: Instant) {
        if let Some(deadline) = &mut self.deadline {
            *deadline = now;
        }
    }

    pub fn remaining(&self, now: Instant) -> Option<u64> {
        self.deadline
            .map(|at| at.saturating_duration_since(now).as_secs_f64().ceil() as u64)
    }
}

// One worker owns a session from start until stop. A replacement session
// cannot inherit an old timer, even if it has the same tunnel ID.
pub(super) fn wait(
    store: &Store,
    app: &AppHandle<impl Runtime>,
    id: &str,
    generation: u64,
) -> bool {
    loop {
        {
            let mut processes = store.processes.lock().unwrap();
            let switching = processes.switching;
            let now = (processes.now)();
            let Some(entry) = processes
                .entries
                .get_mut(id)
                .filter(|e| e.generation == generation)
            else {
                return false;
            };
            entry.outage.disconnect(now);
            let retry = &mut entry.retry;
            match retry.deadline {
                None => {
                    entry.child.take();
                    entry.since = None;
                    if switching {
                        entry.state = "error";
                        processes.notify(app, id);
                        return false;
                    }
                    entry.registration.take();
                    retry.delay = (retry.delay * 2).clamp(1, 60);
                    retry.deadline = Some(now + Duration::from_secs(retry.delay));
                    entry.state = "retrying";
                    processes.notify(app, id);
                }
                Some(at) if !switching && now >= at => {
                    retry.deadline = None;
                    // Another session may have taken ownership during backoff.
                    let reserved = match Registration::reserve(&store.dir, id) {
                        Ok(registration) => {
                            entry.outage.check(app, id, now);
                            entry.state = "starting";
                            entry.registration = Some(registration);
                            true
                        }
                        Err("external") => {
                            processes.entries.remove(id);
                            false
                        }
                        Err(_) => {
                            entry.state = "error";
                            false
                        }
                    };
                    processes.notify(app, id);
                    return reserved;
                }
                _ => entry.outage.check(app, id, now),
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}

// cloudflared 2026.12.0. An origin 401 is unrelated to edge registration.
pub(super) fn rejected(message: &str, error: Option<&str>) -> bool {
    message == "Register tunnel error from server side"
        && error == Some("Unauthorized: Invalid tunnel secret")
}
