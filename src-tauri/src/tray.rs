use crate::{
    language,
    tunnels::{controls, quick},
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    AppHandle, Emitter, Listener, Manager, Wry,
};

#[derive(Default)]
struct Rejected(Mutex<Vec<String>>);

pub fn install(app: &AppHandle, menu: Menu<Wry>) -> tauri::Result<()> {
    app.manage(menu);
    app.manage(Rejected::default());
    let queued = Arc::new(AtomicBool::new(false));
    for event in [
        "tunnel-state",
        "tunnels-changed",
        "language-changed",
        "tunnel-control-result",
    ] {
        let handle = app.clone();
        let queued = queued.clone();
        app.listen(event, move |message| {
            let rejected = handle.state::<Rejected>();
            if event == "tunnel-control-result" {
                if let Ok(ids) = serde_json::from_str(message.payload()) {
                    *rejected.0.lock().unwrap() = ids;
                }
            } else if event == "tunnel-state" {
                #[derive(serde::Deserialize)]
                struct Change {
                    id: String,
                }
                if let Ok(change) = serde_json::from_str::<Change>(message.payload()) {
                    rejected.0.lock().unwrap().retain(|id| id != &change.id);
                }
            }
            // State events can be emitted under the process lock, even on the main thread.
            if queued.swap(true, Ordering::Relaxed) {
                return;
            }
            let app = handle.clone();
            let queued = queued.clone();
            tauri::async_runtime::spawn(async move {
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    queued.store(false, Ordering::Relaxed);
                    if let Err(error) = refresh(&handle) {
                        eprintln!("Menu: {error}");
                    }
                });
            });
        });
    }
    refresh(app)
}

fn refresh(app: &AppHandle) -> tauri::Result<()> {
    let menu = app.state::<Menu<Wry>>();
    let it = language::get_language(app.clone()).locale == "it";
    let text = |italian, english| if it { italian } else { english };
    let Some(tray) = app.tray_by_id("status") else {
        return Ok(());
    };
    // Keep the existing localized Open and Quit items.
    let previous = menu
        .items()?
        .iter()
        .take_while(|item| item.id() != "open")
        .count();
    for index in (0..previous).rev() {
        menu.remove_at(index)?;
    }
    let mut position = 0;
    let mut item = |id: &str, label: &str, enabled| -> tauri::Result<()> {
        menu.insert(
            &MenuItem::with_id(app, id, label, enabled, None::<&str>)?,
            position,
        )?;
        position += 1;
        Ok(())
    };
    match quick::quick_status(app.state()) {
        Err(_) => {
            tray.set_title(Some("!"))?;
            item(
                "summary",
                text("Stato non disponibile", "Status unavailable"),
                false,
            )?;
        }
        Ok(status) => {
            let rejected = app.state::<Rejected>().0.lock().unwrap().clone();
            let count = status.tunnels.len();
            let pending = status.tunnels.iter().any(|t| {
                matches!(
                    t.state,
                    "starting" | "checking" | "reconnecting" | "retrying"
                )
            });
            let marker = if status.errors > 0 || !rejected.is_empty() {
                " !"
            } else if pending {
                " …"
            } else {
                ""
            };
            let title = format!("{}/{count}", status.connected);
            tray.set_title(Some(format!("{title}{marker}")))?;
            let mut summary = format!("{} {title}", text("Connessi", "Connected"));
            if status.errors > 0 {
                summary.push_str(&format!(
                    " · {} {}",
                    text("Errori", "Errors"),
                    status.errors
                ));
            }
            if !rejected.is_empty() {
                summary.push_str(&format!(
                    " · {} {}",
                    text("Comandi falliti", "Failed commands"),
                    rejected.len()
                ));
            }
            item("summary", &summary, false)?;
            let mut can_start = false;
            let mut can_stop = false;
            for row in status.tunnels {
                let name = row.name.replace(char::is_control, " ").replace('&', "&&");
                if row.state == "external" {
                    let state = text("Esterno (sola lettura)", "External (read-only)");
                    item(
                        &format!("external:{}", row.id),
                        &format!("{name} · {state}"),
                        false,
                    )?;
                    continue;
                }
                let state = match row.state {
                    "stopped" => text("Fermo", "Stopped"),
                    "starting" => text("In avvio", "Starting"),
                    "connected" => text("Connesso", "Connected"),
                    "checking" => text("In verifica", "Checking connection"),
                    "rejected" => text("Token rifiutato", "Token rejected"),
                    "reconnecting" | "retrying" => text("In riconnessione", "Reconnecting"),
                    "error" => text("Errore", "Error"),
                    _ => continue,
                };
                let (action, verb) = if matches!(row.state, "stopped" | "error" | "rejected") {
                    can_start = true;
                    ("start", text("Avvia", "Start"))
                } else {
                    can_stop = true;
                    ("stop", text("Ferma", "Stop"))
                };
                let warning = if rejected.contains(&row.id) {
                    " ! "
                } else {
                    ""
                };
                item(
                    &format!("{action}:{}", row.id),
                    &format!("{warning}{verb} {name} · {state}"),
                    true,
                )?;
            }
            item("start-all", text("Avvia tutti", "Start all"), can_start)?;
            item("stop-all", text("Ferma tutti", "Stop all"), can_stop)?;
        }
    }
    menu.insert(&PredefinedMenuItem::separator(app)?, position)?;
    Ok(())
}

pub fn control(app: &AppHandle, id: &str) {
    let result = match id {
        "start-all" => quick::start_all(app.clone(), app.state()).map(|_| ()),
        "stop-all" => quick::stop_all(app.clone(), app.state()).map(|_| ()),
        _ => {
            let Some((action, id)) = id.split_once(':') else {
                return;
            };
            let result = match action {
                "start" => controls::start_tunnel(app.clone(), app.state(), id.into()),
                "stop" => controls::stop_tunnel(app.clone(), app.state(), id.into()),
                _ => return,
            };
            if result == Err("external") {
                let _ = app.emit("tunnels-changed", ());
            } else if !matches!(result, Ok(()) | Err("busy" | "stopped")) {
                let _ = app.emit("tunnel-control-result", [id]);
            }
            return;
        }
    };
    if result.is_err() {
        let _ = app.emit("tunnels-changed", ());
    }
}
