use super::*;

pub(crate) enum Signal {
    Wake,
    Path(bool),
}

pub(crate) fn signal(app: &AppHandle<impl Runtime>, signal: Signal) {
    let store = app.state::<Store>();
    let mut processes = store.processes.lock().unwrap();
    if let Signal::Path(online) = signal {
        let previous = processes.online.replace(online);
        if !online || previous != Some(false) {
            return;
        }
    }
    // Only the owning worker may launch. Live children keep probing /ready.
    let now = (processes.now)();
    for entry in processes.entries.values_mut() {
        entry.retry.resume(now);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Outage {
    Connected,
    Since(Instant),
    Notified,
}

impl Outage {
    pub(super) fn disconnect(&mut self, now: Instant) {
        if matches!(self, Self::Connected) {
            *self = Self::Since(now);
        }
    }

    pub(super) fn check(&mut self, app: &AppHandle<impl Runtime>, id: &str, now: Instant) {
        if !matches!(self, Self::Since(start) if now.duration_since(*start) >= Duration::from_secs(300))
        {
            return;
        }
        let Ok(tunnels) = list_tunnels(app.state()) else {
            return;
        };
        let Some(tunnel) = tunnels.into_iter().find(|t| t.id == id) else {
            return;
        };
        *self = Self::Notified;
        let language = app.state::<std::sync::Mutex<crate::language::Language>>();
        let body = match language.lock().unwrap().locale {
            "it" => format!("Il tunnel “{}” è disconnesso da 5 minuti.", tunnel.name),
            _ => format!(
                "Tunnel “{}” has been disconnected for 5 minutes.",
                tunnel.name
            ),
        };
        if app.try_state::<Native>().is_some() {
            if let Ok(text) = std::ffi::CString::new(body.replace('\0', "�")) {
                // SAFETY: cf_notify copies the UTF-8 string before returning.
                unsafe { cf_notify(text.as_ptr()) };
            }
        }
        let _ = app.emit(
            "tunnel-disconnected",
            serde_json::json!({"id":id,"body":body}),
        );
    }
}

unsafe extern "C" {
    fn cf_watch(send: extern "C" fn(i32));
    fn cf_notify(text: *const std::ffi::c_char);
    fn cf_continuous_ns() -> u64;
}

static SIGNALS: std::sync::OnceLock<mpsc::Sender<Signal>> = std::sync::OnceLock::new();

extern "C" fn receive(event: i32) {
    if let Some(tx) = SIGNALS.get() {
        let signal = match event {
            0 => Signal::Path(false),
            1 => Signal::Path(true),
            2 => Signal::Wake,
            _ => return,
        };
        let _ = tx.send(signal);
    }
}

struct Native;

pub(crate) fn watch(app: &AppHandle) {
    // Anchor the existing session clock to a monotonic source that includes sleep.
    let base = Instant::now();
    // SAFETY: this reads a system clock without arguments or shared state.
    let continuous = || unsafe { cf_continuous_ns() };
    let start = continuous();
    app.state::<Store>().processes.lock().unwrap().now =
        Box::new(move || base + Duration::from_nanos(continuous().saturating_sub(start)));
    let (tx, rx) = mpsc::channel();
    if SIGNALS.set(tx).is_err() {
        return;
    }
    app.manage(Native);
    let handle = app.clone();
    thread::spawn(move || {
        for event in rx {
            signal(&handle, event);
        }
    });
    // SAFETY: setup runs on the main thread. The callback has static lifetime.
    unsafe { cf_watch(receive) };
}
