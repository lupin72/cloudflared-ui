use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::{Manager, Wry};

fn main() {
    let context = tauri::generate_context!();
    if std::env::args_os().nth(1).as_deref() == Some("--verify-bundle".as_ref()) {
        std::process::exit(verify_bundle(context));
    }
    cloudflared_ui::desktop_builder()
        .run(context)
        .expect("Impossibile avviare Cloudflared UI");
}

// Exercise the installed WebView and native resource lookup without registering
// a login item, restoring user tunnels or contacting the update service.
fn verify_bundle(mut context: tauri::Context<Wry>) -> i32 {
    let dir = tempfile::tempdir().expect("temporary app directory");
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(dir.path().into()),
    );
    for window in &mut context.config_mut().app.windows {
        window.incognito = true;
    }
    let app = cloudflared_ui::builder()
        .build(context)
        .expect("offline app");
    let handle = app.handle().clone();
    let check = thread::spawn(move || {
        let script = format!(
            r#"document.getElementById('app-version')?.textContent === 'Cloudflared UI {}' &&
               document.getElementById('cloudflared-version')?.textContent.endsWith(' {}')"#,
            env!("CARGO_PKG_VERSION"),
            include_str!("../cloudflared/version").trim()
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(150));
            // Tauri creates configured windows when the event loop becomes ready.
            let Some(window) = handle.get_webview_window("main") else {
                continue;
            };
            let (send, receive) = mpsc::channel();
            if window
                .eval_with_callback(&script, move |result| {
                    let _ = send.send(result);
                })
                .is_err()
                || receive.recv_timeout(Duration::from_secs(5)).as_deref() != Ok("true")
            {
                continue;
            }
            if handle.tray_by_id("status").is_some() && matches!(window.is_visible(), Ok(false)) {
                handle.exit(0);
                return true;
            }
        }
        eprintln!("Bundle verification timed out");
        handle.exit(1);
        false
    });
    let status = app.run_return(|_, _| {});
    if check.join().unwrap_or(false) {
        status
    } else {
        1
    }
}
