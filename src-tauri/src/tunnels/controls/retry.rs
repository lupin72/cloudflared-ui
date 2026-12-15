use super::{AppHandle, Runtime, Store};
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
            let now = (processes.now)();
            let Some(entry) = processes
                .entries
                .get_mut(id)
                .filter(|e| e.generation == generation)
            else {
                return false;
            };
            let retry = &mut entry.retry;
            match retry.deadline {
                None => {
                    entry.child.take();
                    entry.since = None;
                    retry.delay = (retry.delay * 2).clamp(1, 60);
                    retry.deadline = Some(now + Duration::from_secs(retry.delay));
                    entry.state = "retrying";
                    processes.notify(app, id);
                }
                Some(at) if now >= at => {
                    retry.deadline = None;
                    entry.state = "starting";
                    processes.notify(app, id);
                    return true;
                }
                _ => {}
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
