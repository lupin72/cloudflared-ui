// Each app launch needs its own macOS main thread and native event loop.
use std::{
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::{webview::PageLoadEvent, Emitter, Listener, Manager, WebviewWindow};

fn expect(window: &WebviewWindow, condition: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (send, receive) = mpsc::channel();
        window
            .eval_with_callback(format!("Boolean({condition})"), move |result| {
                send.send(result).unwrap();
            })
            .unwrap();
        let result = receive.recv_timeout(Duration::from_secs(3)).unwrap();
        if result == "true" {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Expected {condition}, got {result}"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

fn main() {
    let Ok(identifier) = std::env::var("CF_TEST_IDENTIFIER") else {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let identifier = format!("io.github.lupin72.localization-test-{nonce}");
        let dir = std::env::temp_dir().join(&identifier);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("tunnels.json"), r#"[{"name":"Synthetic","id":"11111111-2222-4333-8444-555555555555","autoStart":false}]"#).unwrap();
        let passed = ["(it-IT)", "(it-IT)", "(en-US)", "(en-US)"]
            .iter()
            .enumerate()
            .all(|(step, system)| {
                Command::new(std::env::current_exe().unwrap())
                    .env("CF_TEST_IDENTIFIER", &identifier)
                    .env("CF_TEST_STEP", step.to_string())
                    .args(["-AppleLanguages", system])
                    .status()
                    .unwrap()
                    .success()
            });
        std::fs::remove_dir_all(dir).unwrap();
        assert!(passed);
        return;
    };
    assert!(identifier.starts_with("io.github.lupin72.localization-test-"));
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        report(panic);
        std::process::exit(1);
    }));
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(30));
        panic!("App did not exit");
    });
    let mut context = tauri::generate_context!();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(std::env::temp_dir().join(&identifier)),
    );
    context.config_mut().identifier = identifier;
    let (ready, loaded) = mpsc::channel();
    let app = cloudflared_ui::builder()
        .on_page_load(move |_, page| {
            if matches!(page.event(), PageLoadEvent::Finished) {
                ready.send(()).unwrap();
            }
        })
        .build(context)
        .unwrap();
    let handle = app.handle().clone();
    let (send, changes) = mpsc::channel();
    app.listen("language-changed", move |event| {
        send.send(event.payload().to_owned()).unwrap();
    });
    let (send, checks) = mpsc::channel();
    app.listen("cloudflared-update", move |event| {
        send.send(event.payload().to_owned()).unwrap();
    });
    let scenario = thread::spawn(move || {
        loaded.recv_timeout(Duration::from_secs(10)).unwrap();
        let window = handle.get_webview_window("main").unwrap();
        let step = std::env::var("CF_TEST_STEP").unwrap();
        let (preference, locale, next) = match step.as_str() {
            "0" => ("system", "it", "en"),
            "1" => ("en", "en", "it"),
            "2" => ("it", "it", "system"),
            "3" => ("system", "en", ""),
            _ => unreachable!(),
        };
        window.eval("window.__TAURI__.core.invoke('get_language').then(value => window.current = value)").unwrap();
        expect(&window, &format!("window.current?.preference === '{preference}' && window.current.locale === '{locale}'"));
        expect_language(&window, preference, locale);
        if step == "0" {
            expect(
                &window,
                "document.querySelector('#update-result')?.textContent.includes('rete')",
            );
            expect(
                &window,
                "document.querySelector('#last-check')?.textContent.includes('Ultimo controllo')",
            );
            expect(
                &window,
                "document.querySelector('#logs h2')?.textContent === 'Log in tempo reale'",
            );
            expect(
                &window,
                "document.querySelector('#log-history')?.textContent === 'Storico'",
            );
            window
                .eval("document.querySelector('#log-history').click()")
                .unwrap();
            expect(&window,"document.querySelector('#log-copy')?.disabled && document.querySelector('#log-export')?.disabled && document.querySelector('#log-clear')?.textContent === 'Cancella tutto'");
            window
                .eval("document.querySelector('#log-history').click()")
                .unwrap();
            for (id, level, text) in [
                ("a", "error", "First error"),
                ("b", "warning", "Untranslated <em>warning</em>"),
                ("b", "error", "Second error"),
            ] {
                handle
                    .emit(
                        "tunnel-log",
                        serde_json::json!({"id":id, "stream":"stderr", "level":level, "text":text}),
                    )
                    .unwrap();
            }
            expect(
                &window,
                "document.querySelectorAll('#logs li').length === 3",
            );
            window.eval("document.querySelector('#log-tunnel').value = 'b'; document.querySelector('#log-tunnel').dispatchEvent(new Event('change'))").unwrap();
            expect(&window, "document.querySelectorAll('#logs li').length === 2 && !document.querySelector('#logs').textContent.includes('First error')");
            window.eval("document.querySelector('#log-level').value = 'warning'; document.querySelector('#log-level').dispatchEvent(new Event('change'))").unwrap();
            expect(&window, "document.querySelectorAll('#logs li').length === 1 && document.querySelector('#logs li').textContent.includes('Avviso')");
            while checks.try_recv().is_ok() {}
            window
                .eval("document.querySelector('#check-update').click()")
                .unwrap();
            let payload = checks.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&payload).unwrap()["status"],
                "network"
            );
            window.show().unwrap();
            window.set_theme(Some(tauri::Theme::Light)).unwrap();
            expect(
                &window,
                "matchMedia('(prefers-color-scheme: light)').matches",
            );
            window.eval("window.lightBackground = getComputedStyle(document.documentElement).backgroundColor").unwrap();
            window.set_theme(Some(tauri::Theme::Dark)).unwrap();
            expect(
                &window,
                "matchMedia('(prefers-color-scheme: dark)').matches",
            );
            expect(&window, "window.lightBackground && getComputedStyle(document.documentElement).backgroundColor !== window.lightBackground");
            window.set_theme(None).unwrap();
        }
        if !next.is_empty() {
            window
                .eval(format!(
                    r#"
                const log = document.createElement('pre');
                log.textContent = 'Synthetic connection ready';
                document.body.append(log);
                const select = document.querySelector('#language');
                select.value = '{next}';
                select.dispatchEvent(new Event('change'));
            "#
                ))
                .unwrap();
            let expected = if next == "it" { "it" } else { "en" };
            let payload = changes.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&payload).unwrap(),
                serde_json::json!({"preference": next, "locale": expected})
            );
            expect_language(&window, next, expected);
            if step == "0" {
                expect(&window,"document.querySelector('#log-history')?.textContent === 'History' && document.querySelector('#log-copy')?.textContent === 'Copy' && document.querySelector('#log-export')?.textContent === 'Export'");
                expect(&window, "document.querySelector('#logs h2').textContent === 'Live logs' && document.querySelector('#logs li').textContent.includes('Warning') && document.querySelector('#logs code').textContent === 'Untranslated <em>warning</em>'");
                expect(&window, "document.querySelector('#update-result').textContent.includes('network') && document.querySelector('#check-update').textContent === 'Check for updates'");
                handle
                    .emit(
                        "cloudflared-update",
                        serde_json::json!({
                            "checkedAt": 1800000000, "status": "available", "latest": "2027.1.0"
                        }),
                    )
                    .unwrap();
                expect(&window, "document.querySelector('#update-result').textContent === 'Version available 2027.1.0'");
                expect(&window, "document.querySelector('#install-update:enabled')?.textContent === 'Install 2027.1.0'");
                window
                    .eval("document.querySelector('#install-update').click()")
                    .unwrap();
                expect(&window, "document.querySelector('#confirm-update[open] h3')?.textContent === 'Install cloudflared 2027.1.0?'");
                window.eval("document.documentElement.lang = 'it'; window.dispatchEvent(new Event('language-changed'))").unwrap();
                expect(&window, "document.querySelector('#confirm-update h3')?.textContent === 'Installare cloudflared 2027.1.0?' && document.querySelector('#cancel-update').textContent === 'Annulla'");
                window
                    .eval("document.querySelector('#cancel-update').click()")
                    .unwrap();
                expect(&window, "!document.querySelector('#confirm-update').open && document.querySelector('#install-update:enabled')?.textContent === 'Installa 2027.1.0'");
            }
            expect(&window, "log.textContent === 'Synthetic connection ready'");
        }
        handle.exit(0);
    });
    assert_eq!(app.run_return(|_, _| {}), 0);
    scenario.join().unwrap();
}

fn expect_language(window: &WebviewWindow, preference: &str, locale: &str) {
    let menu = window.state::<tauri::menu::Menu<tauri::Wry>>();
    // State and language changes schedule a single refresh on the macOS main thread.
    let summary = if locale == "it" {
        "Connessi 0/1"
    } else {
        "Connected 0/1"
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !menu
        .get("summary")
        .is_some_and(|item| item.as_menuitem_unchecked().text().unwrap() == summary)
    {
        assert!(Instant::now() < deadline, "Expected menu summary {summary}");
        thread::sleep(Duration::from_millis(20));
    }
    let item = |id: &str| menu.get(id).unwrap().as_menuitem_unchecked().clone();
    assert!(item("start-all").is_enabled().unwrap());
    assert!(!item("stop-all").is_enabled().unwrap());
    let start = item("start:11111111-2222-4333-8444-555555555555");
    let (all, row) = if locale == "it" {
        ("Avvia tutti", "Avvia Synthetic · Fermo")
    } else {
        ("Start all", "Start Synthetic · Stopped")
    };
    assert_eq!(item("start-all").text().unwrap(), all);
    assert_eq!(start.text().unwrap(), row);
    let tray = window.app_handle().tray_by_id("status").unwrap();
    assert!(tray.rect().unwrap().is_some());
    let (label, tunnels) = if locale == "it" {
        ("Lingua", "Tunnel")
    } else {
        ("Language", "Tunnels")
    };
    expect(
        window,
        &format!(
            "document.documentElement.lang === '{locale}' &&
        document.querySelector('#tunnel-title').textContent === '{tunnels}' &&
        document.querySelector('label[for=language]').textContent === '{label}' &&
        document.querySelector('#language:enabled')?.value === '{preference}'"
        ),
    );
}
