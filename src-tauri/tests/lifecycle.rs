#[path = "lifecycle/version.rs"]
mod version;
// A native macOS event loop must run on the main thread.
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy as Policy};
use std::{sync::mpsc, thread, time::Duration};
use tauri::{webview::PageLoadEvent, Listener, Manager};

fn main() {
    // Fail the executable even if the scenario panics while the event loop is still running.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        report(panic);
        std::process::exit(1);
    }));
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(40));
        eprintln!("Session did not terminate");
        std::process::exit(1);
    });
    let (ready, loaded) = mpsc::channel();
    let mut context = tauri::generate_context!();
    let dir = std::env::temp_dir().join(format!("cloudflared-ui-lifecycle-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(dir.clone()),
    );
    let app = cloudflared_ui::builder()
        .on_page_load(move |_, page| {
            if matches!(page.event(), PageLoadEvent::Finished) {
                ready.send(()).unwrap();
            }
        })
        .build(context)
        .unwrap();
    let handle = app.handle().clone();
    let (sender, events) = mpsc::channel();
    app.listen("session", move |event| {
        sender.send(event.payload().to_owned()).unwrap();
    });

    let scenario = thread::spawn(move || {
        let timeout = Duration::from_secs(10);
        loaded.recv_timeout(timeout).expect("WebView did not load");
        let tray = handle.tray_by_id("status").expect("menu bar icon");
        assert!(tray.rect().unwrap().is_some());
        let window = handle.get_webview_window("main").unwrap();
        assert!(!window.is_visible().unwrap());
        let policy = || {
            let (send, receive) = mpsc::channel();
            handle
                .run_on_main_thread(move || {
                    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
                    send.send(app.activationPolicy()).unwrap();
                })
                .unwrap();
            receive.recv_timeout(timeout).unwrap()
        };
        assert_eq!(policy(), Policy::Accessory);
        version::check(&window);
        let original = window.ns_window().unwrap();
        let open = || {
            window
                .eval("window.__TAURI__.core.invoke('open_window')")
                .unwrap();
            assert_eq!(
                events.recv_timeout(timeout).expect("open_window"),
                r#""visible""#
            );
            assert!(window.is_visible().unwrap());
            assert_eq!(policy(), Policy::Regular);
            let deadline = std::time::Instant::now() + timeout;
            while !window.is_focused().unwrap() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "Expected window focus"
                );
                thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(handle.webview_windows().len(), 1);
            assert_eq!(
                handle
                    .get_webview_window("main")
                    .unwrap()
                    .ns_window()
                    .unwrap(),
                original
            );
        };
        open();
        // Change only this test app's appearance, leaving macOS preferences alone.
        for (theme, color) in [
            (tauri::Theme::Light, "rgb(245, 245, 247)"),
            (tauri::Theme::Dark, "rgb(30, 30, 32)"),
        ] {
            handle.set_theme(Some(theme));
            let deadline = std::time::Instant::now() + timeout;
            loop {
                let (send, receive) = mpsc::channel();
                window
                    .eval_with_callback(
                        "getComputedStyle(document.documentElement).backgroundColor",
                        move |value| send.send(value).unwrap(),
                    )
                    .unwrap();
                let actual = receive.recv_timeout(timeout).unwrap();
                if actual == format!(r#""{color}""#) {
                    break;
                }
                assert!(std::time::Instant::now() < deadline, "{theme:?}: {actual}");
                thread::sleep(Duration::from_millis(50));
            }
        }
        handle.set_theme(None);
        open();

        window.close().unwrap();
        assert_eq!(events.recv_timeout(timeout).expect("close"), r#""hidden""#);
        assert_eq!(policy(), Policy::Accessory);
        assert!(!window.is_visible().unwrap());
        open();

        window.eval("window.__TAURI__.core.invoke('quit')").unwrap();
        assert_eq!(events.recv_timeout(timeout).expect("quit"), r#""exiting""#);
    });
    assert_eq!(app.run_return(|_, _| {}), 0);
    scenario.join().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
