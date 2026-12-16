use super::{list_tunnels, Store};
use tauri::State;

#[tauri::command]
pub(crate) fn set_auto_start(
    store: State<'_, Store>,
    id: String,
    enabled: bool,
) -> Result<(), &'static str> {
    let _guard = store.writer.lock().map_err(|_| "storage")?;
    let mut tunnels = list_tunnels(store.clone())?;
    tunnels
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or("storage")?
        .auto_start = enabled;
    let file = tempfile::NamedTempFile::new_in(&store.dir).map_err(|_| "storage")?;
    serde_json::to_writer(&file, &tunnels).map_err(|_| "storage")?;
    file.persist(store.dir.join("tunnels.json"))
        .map_err(|_| "storage")?;
    Ok(())
}

// Called exclusively by Tauri setup, once for both login and manual launches.
pub(crate) fn restore(app: &tauri::AppHandle<impl tauri::Runtime>) {
    use tauri::Manager;
    let store = app.state::<Store>();
    let Ok(tunnels) = list_tunnels(store.clone()) else {
        // The window reports the same storage error via list_tunnels.
        return;
    };
    for tunnel in tunnels.into_iter().filter(|t| t.auto_start) {
        match super::controls::start_tunnel(app.clone(), store.clone(), tunnel.id) {
            Ok(()) | Err("busy" | "external") => {}
            Err(error) => eprintln!("Avvio automatico non riuscito: {error}"),
        }
    }
}
