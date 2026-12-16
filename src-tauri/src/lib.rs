mod cloudflared;
mod language;
mod login;
mod tray;
mod tunnels;
mod updates;
use tauri::{tray::TrayIconBuilder, ActivationPolicy, AppHandle, Emitter, Manager};

#[tauri::command]
fn open_window<R: tauri::Runtime>(app: AppHandle<R>) -> tauri::Result<()> {
    let window = app
        .get_webview_window("main")
        .ok_or(tauri::Error::WindowNotFound)?;
    window.unminimize()?;
    window.show()?;
    app.set_activation_policy(ActivationPolicy::Regular)?;
    window.set_focus()?;
    app.emit("session", "visible")
}

pub fn desktop_builder() -> tauri::Builder<tauri::Wry> {
    builder_with_releases(
        updates::github,
        tunnels::controls::external::pids,
        login::register,
        tunnels::controls::recovery::watch,
    )
}

// Native WebView tests run with an offline release source by default.
pub fn builder() -> tauri::Builder<tauri::Wry> {
    builder_with_processes(Vec::new)
}

pub fn builder_with_processes(pids: fn() -> Vec<u32>) -> tauri::Builder<tauri::Wry> {
    builder_with_releases(|| None, pids, || login::Login(|| false), |_| {})
}

fn builder_with_releases(
    fetch: fn() -> Option<Vec<u8>>,
    pids: fn() -> Vec<u32>,
    register_login: fn() -> login::Login,
    watch_recovery: fn(&AppHandle),
) -> tauri::Builder<tauri::Wry> {
    tauri::Builder::default()
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("managed-tunnels")
                .on_event(|app, event| {
                    if matches!(
                        event,
                        tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
                    ) {
                        tunnels::controls::shutdown(app);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            app.manage(tunnels::Store::local(app.path().app_data_dir()?, pids));
            app.manage(tunnels::controls::logs::Destinations {
                downloads: app.path().download_dir().ok(),
                clipboard: Box::new(tunnels::controls::logs::copy_text),
            });
            app.set_activation_policy(ActivationPolicy::Accessory);
            app.manage(cloudflared::Bundle::native(
                app.path().resource_dir().unwrap_or_default(),
            ));
            app.manage(register_login());
            let menu = language::menu(app.handle())?;
            watch_recovery(app.handle());
            // Restored tunnels must resolve the installed version on their first launch.
            updates::start(app.handle(), fetch)?;
            tunnels::startup::restore(app.handle());
            TrayIconBuilder::with_id("status")
                .icon_templated(tauri::include_image!("icons/tray.png"))
                .tooltip("Cloudflared UI")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => {
                        if let Err(error) = open_window(app.clone()) {
                            eprintln!("Apertura della finestra non riuscita: {error}");
                        }
                    }
                    "quit" => quit(app.clone()),
                    id => tray::control(app, id),
                })
                .build(app)?;
            tunnels::controls::external::watch(app.handle().clone());
            tray::install(app.handle(), menu)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(error) = window.hide().and_then(|_| {
                    window
                        .app_handle()
                        .set_activation_policy(ActivationPolicy::Accessory)?;
                    window.emit("session", "hidden")
                }) {
                    eprintln!("Chiusura della finestra non riuscita: {error}");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_window,
            quit,
            login::login_enabled,
            language::get_language,
            language::set_language,
            cloudflared::cloudflared_version,
            updates::check_cloudflared_update,
            updates::install::change_cloudflared,
            crate::updates::install::cloudflared_plan,
            tunnels::add_tunnel,
            tunnels::changes::edit_tunnel,
            tunnels::changes::remove_tunnel,
            tunnels::controls::logs::log_history,
            tunnels::controls::logs::clear_logs,
            tunnels::controls::logs::share_logs,
            tunnels::controls::external::external_processes,
            tunnels::startup::set_auto_start,
            tunnels::controls::tunnel_status,
            tunnels::controls::start_tunnel,
            tunnels::controls::stop_tunnel,
            tunnels::quick::start_all,
            tunnels::quick::quick_status,
            tunnels::quick::stop_all,
            tunnels::list_tunnels
        ])
}

#[tauri::command]
fn quit(app: AppHandle) {
    tunnels::controls::shutdown(&app);
    if let Err(error) = app.emit("session", "exiting") {
        eprintln!("Evento di uscita non inviato: {error}");
    }
    app.exit(0);
}
