use super::{list_tunnels, Store};
use crate::tunnels::Tunnel;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use tauri::State;

#[derive(Serialize)]
pub(crate) struct External {
    pid: u32,
    id: Option<String>,
}

#[tauri::command]
pub(crate) fn external_processes(store: State<'_, Store>) -> Vec<External> {
    let saved = list_tunnels(store.clone()).unwrap_or_default();
    let processes = store.processes.lock().unwrap();
    let known = registrations(&store.dir, &saved);
    (processes.pids)()
        .into_iter()
        .filter(|&pid| {
            !processes
                .entries
                .values()
                .any(|e| e.child.as_ref().is_some_and(|c| c.child.id() == pid))
        })
        .filter_map(|pid| {
            let info = metadata(pid)?;
            let name = info.pbi_name.map(|c| c as u8);
            let id = known
                .get(&identity(&info))
                .copied()
                .flatten()
                .map(str::to_owned);
            (name.starts_with(b"cloudflared\0") || id.is_some()).then_some(External { pid, id })
        })
        .collect()
}

// Two records for one process make the association ambiguous.
fn registrations<'a>(dir: &Path, saved: &'a [Tunnel]) -> HashMap<Identity, Option<&'a str>> {
    let mut known = HashMap::new();
    for tunnel in saved {
        if let Some(stamp) = read_stamp(dir, &tunnel.id) {
            known
                .entry(stamp)
                .and_modify(|id| *id = None)
                .or_insert(Some(tunnel.id.as_str()));
        }
    }
    known
}

// The tray only needs registered tunnels. Avoid enumerating every macOS process.
pub(crate) fn live_ids(store: &Store, saved: &[Tunnel]) -> HashSet<String> {
    let processes = store.processes.lock().unwrap();
    registrations(&store.dir, saved)
        .into_iter()
        .filter_map(|(stamp, id)| {
            let id = id?;
            if processes
                .entries
                .get(id)
                .is_some_and(|entry| entry.child.is_some())
            {
                return None;
            }
            (identity(&metadata(stamp.0)?) == stamp).then(|| id.to_owned())
        })
        .collect()
}

// Darwin's BSD process metadata contains no arguments or environment.
fn metadata(pid: u32) -> Option<libc::proc_bsdinfo> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: libproc writes at most size bytes into aligned storage.
    let bytes = unsafe {
        libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if bytes != size {
        return None;
    }
    // SAFETY: the complete integer-only structure was initialized.
    let info = unsafe { info.assume_init() };
    (info.pbi_status != libc::SZOMB && info.pbi_pid == pid).then_some(info)
}

pub(crate) fn pids() -> Vec<u32> {
    // SAFETY: a null buffer requests a count, then we supply the actual capacity in bytes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return vec![];
    }
    let mut pids = vec![0u32; count as usize + 64];
    let size = std::mem::size_of_val(pids.as_slice()) as i32;
    let used = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(used.max(0) as usize);
    pids
}

// A PID alone can be reused. Only associate processes launched with a validated
// token by another instance of this app, using the kernel's full start time.
type Identity = (u32, u64, u64);

fn identity(info: &libc::proc_bsdinfo) -> Identity {
    (info.pbi_pid, info.pbi_start_tvsec, info.pbi_start_tvusec)
}

fn record(dir: &Path, id: &str) -> Option<std::path::PathBuf> {
    let id = uuid::Uuid::parse_str(id).ok()?;
    Some(dir.join(format!("{id}.running")))
}

fn read_stamp(dir: &Path, id: &str) -> Option<Identity> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(record(dir, id)?)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    serde_json::from_reader(file.take(128)).ok()
}

// Keep the same inode locked from the start request until the child is reaped.
// A record left after a crash only counts while that exact child is alive.
pub(in crate::tunnels) struct Registration(File);

impl Registration {
    pub(super) fn reserve(dir: &Path, id: &str) -> Result<Self, &'static str> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(record(dir, id).ok_or("storage")?)
            .map_err(|_| "storage")?;
        if !file.metadata().map_err(|_| "storage")?.is_file() {
            return Err("storage");
        }
        file.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => "external",
            _ => "storage",
        })?;
        if let Some(stamp) = read_stamp(dir, id) {
            if metadata(stamp.0).as_ref().map(identity) == Some(stamp) {
                return Err("external");
            }
        }
        Ok(Self(file))
    }

    pub(super) fn publish(&mut self, pid: u32) -> Result<(), ()> {
        let stamp = identity(&metadata(pid).ok_or(())?);
        self.0.rewind().map_err(|_| ())?;
        self.0.set_len(0).map_err(|_| ())?;
        serde_json::to_writer(&self.0, &stamp).map_err(|_| ())?;
        self.0.flush().map_err(|_| ())
    }
}

// Other sessions cannot send us Tauri events. Invalidate the menu only when
// the set of externally managed tunnels changes, even with the window hidden.
pub(crate) fn watch<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
    use tauri::{Emitter, Manager};
    let snapshot =
        |store: State<'_, Store>| list_tunnels(store.clone()).map(|saved| live_ids(&store, &saved));
    let mut previous = snapshot(app.state()).unwrap_or_default();
    std::thread::spawn(move || {
        let store = app.state::<Store>();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if store.processes.lock().unwrap().exiting {
                return;
            }
            if let Ok(current) = snapshot(store.clone()) {
                if current != previous {
                    previous = current;
                    let _ = app.emit("tunnels-changed", ());
                }
            }
        }
    });
}
