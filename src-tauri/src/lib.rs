mod cloudflared;
mod tunnels;

use tauri::{
    menu::MenuBuilder, tray::TrayIconBuilder, ActivationPolicy, AppHandle, Emitter, Manager,
};

#[tauri::command]
fn open_window(app: AppHandle) -> tauri::Result<()> {
    let window = app
        .get_webview_window("main")
        .ok_or(tauri::Error::WindowNotFound)?;
    window.unminimize()?;
    window.show()?;
    window.set_focus()?;
    app.emit("session", "visible")
}

pub fn builder() -> tauri::Builder<tauri::Wry> {
    tauri::Builder::default()
        .setup(|app| {
            app.manage(tunnels::Store::local(app.path().app_data_dir()?));
            app.set_activation_policy(ActivationPolicy::Accessory);
            app.manage(cloudflared::Bundle::native(
                app.path().resource_dir().unwrap_or_default(),
            ));
            let menu = MenuBuilder::new(app)
                .text("open", "Apri Cloudflared UI")
                .separator()
                .text("quit", "Esci")
                .build()?;
            TrayIconBuilder::with_id("status")
                .icon_templated(tauri::include_image!("icons/icon.png"))
                .tooltip("Cloudflared UI")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => {
                        if let Err(error) = open_window(app.clone()) {
                            eprintln!("Apertura della finestra non riuscita: {error}");
                        }
                    }
                    "quit" => quit(app.clone()),
                    _ => {}
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(error) = window.hide().and_then(|_| window.emit("session", "hidden")) {
                    eprintln!("Chiusura della finestra non riuscita: {error}");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_window,
            quit,
            cloudflared::cloudflared_version,
            tunnels::add_tunnel,
            tunnels::list_tunnels
        ])
}

#[tauri::command]
fn quit(app: AppHandle) {
    if let Err(error) = app.emit("session", "exiting") {
        eprintln!("Evento di uscita non inviato: {error}");
    }
    app.exit(0);
}
