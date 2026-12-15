use super::{
    controls::{external::live_ids, start_tunnel, stop_tunnel},
    list_tunnels, Store,
};
use tauri::{AppHandle, Emitter, Runtime, State};

#[tauri::command]
pub(crate) fn start_all<R: Runtime>(
    app: AppHandle<R>,
    store: State<'_, Store>,
) -> Result<Vec<String>, &'static str> {
    let mut failed = Vec::new();
    for tunnel in list_tunnels(store.clone())? {
        match start_tunnel(app.clone(), store.clone(), tunnel.id.clone()) {
            Ok(()) | Err("busy" | "external") => {}
            Err(_) => failed.push(tunnel.id),
        }
    }
    let _ = app.emit("tunnel-control-result", &failed);
    Ok(failed)
}

#[tauri::command]
pub(crate) fn stop_all<R: Runtime>(
    app: AppHandle<R>,
    store: State<'_, Store>,
) -> Result<Vec<String>, &'static str> {
    let mut failed = Vec::new();
    for tunnel in list_tunnels(store.clone())? {
        match stop_tunnel(app.clone(), store.clone(), tunnel.id.clone()) {
            Ok(()) | Err("stopped") => {}
            Err(_) => failed.push(tunnel.id),
        }
    }
    let _ = app.emit("tunnel-control-result", &failed);
    Ok(failed)
}

#[derive(serde::Serialize)]
pub(crate) struct Overview {
    pub connected: usize,
    pub errors: usize,
    pub tunnels: Vec<Row>,
}

#[derive(serde::Serialize)]
pub(crate) struct Row {
    pub id: String,
    pub name: String,
    pub state: &'static str,
}

#[tauri::command]
pub(crate) fn quick_status(store: State<'_, Store>) -> Result<Overview, &'static str> {
    let saved = list_tunnels(store.clone())?;
    let external = live_ids(&store, &saved);
    let processes = store.processes.lock().unwrap();
    let tunnels: Vec<_> = saved
        .into_iter()
        .map(|t| Row {
            state: match processes.status(t.id.clone()).state {
                "stopped" | "error" | "rejected" if external.contains(&t.id) => "external",
                state => state,
            },
            id: t.id,
            name: t.name,
        })
        .collect();
    Ok(Overview {
        connected: tunnels.iter().filter(|t| t.state == "connected").count(),
        errors: tunnels
            .iter()
            .filter(|t| matches!(t.state, "error" | "rejected"))
            .count(),
        tunnels,
    })
}
