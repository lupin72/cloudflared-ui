use super::{list_tunnels, Store, Tunnel};
use tauri::{Emitter, State};

fn stage(store: &Store, tunnels: &[Tunnel]) -> Result<tempfile::NamedTempFile, &'static str> {
    let file = tempfile::NamedTempFile::new_in(&store.dir).map_err(|_| "storage")?;
    serde_json::to_writer(&file, tunnels).map_err(|_| "storage")?;
    Ok(file)
}

#[tauri::command]
pub(crate) fn edit_tunnel<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    store: State<'_, Store>,
    id: String,
    name: String,
    token: Option<String>,
) -> Result<Tunnel, &'static str> {
    if name.trim().is_empty() {
        return Err("invalidName");
    }
    let replacement = if let Some(raw) = token.as_deref().filter(|s| !s.is_empty()) {
        let (value, key) = super::parse_token(raw).ok_or("invalidToken")?;
        if key != id {
            return Err("wrongTunnel");
        }
        Some(value)
    } else {
        None
    };
    let _guard = store.writer.lock().map_err(|_| "storage")?;
    let mut tunnels = list_tunnels(store.clone())?;
    let tunnel = tunnels.iter_mut().find(|t| t.id == id).ok_or("storage")?;
    tunnel.name = name;
    let updated = tunnel.clone();
    let file = stage(&store, &tunnels)?;
    let path = store.dir.join("tunnels.json");
    let mut processes = store.processes.lock().unwrap();
    let reservation = processes.reserve_change(&store, &id)?;
    if let Some(value) = replacement {
        let old = store.credentials.get(&id).map_err(|_| "keychain")?;
        store
            .credentials
            .replace(&id, value.as_bytes())
            .map_err(|_| "keychain")?;
        if file.persist(path).is_err() {
            store
                .credentials
                .replace(&id, &old)
                .map_err(|_| "cleanup")?;
            return Err("storage");
        }
        super::controls::restart_if_running(
            app.clone(),
            &mut processes,
            id,
            reservation,
            value.as_bytes(),
        );
    } else {
        file.persist(path).map_err(|_| "storage")?;
    }
    let _ = app.emit("tunnels-changed", ());
    Ok(updated)
}

#[tauri::command]
pub(crate) fn remove_tunnel<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    store: State<'_, Store>,
    id: String,
) -> Result<(), &'static str> {
    let _guard = store.writer.lock().map_err(|_| "storage")?;
    let mut tunnels = list_tunnels(store.clone())?;
    let index = tunnels.iter().position(|t| t.id == id).ok_or("storage")?;
    tunnels.remove(index);
    let file = stage(&store, &tunnels)?;
    let mut processes = store.processes.lock().unwrap();
    let reservation = processes.reserve_change(&store, &id)?;
    let old = store.credentials.get(&id).map_err(|_| "keychain")?;
    let original = std::str::from_utf8(&old).map_err(|_| "keychain")?;
    // Only a live or starting process must stop before deleting the credential.
    // Keep an idle session intact until commit so rollback preserves its timer.
    let running = if reservation.is_none() {
        processes.detach(&app, &id)
    } else {
        None
    };
    let error = if store.credentials.remove(&id).is_err() {
        "keychain"
    } else if file.persist(store.dir.join("tunnels.json")).is_err() {
        store
            .credentials
            .add(&id, original)
            .map_err(|_| "cleanup")?;
        "storage"
    } else {
        processes.detach(&app, &id);
        let _ = app.emit("tunnels-changed", ());
        return Ok(());
    };
    if let Some(registration) = running {
        // A denied deletion may leave the Keychain locked. Reuse the preflight read.
        super::controls::launch(app, &mut processes, id, registration, Some(old));
    }
    Err(error)
}
