use super::{controls::stop_tunnel, list_tunnels, Store};
use tauri::{AppHandle, Emitter, Runtime, State};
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
