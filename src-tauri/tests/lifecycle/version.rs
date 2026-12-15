use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub fn check(window: &tauri::WebviewWindow) {
    let eval = |script: &str| {
        let (send, receive) = mpsc::channel();
        window
            .eval_with_callback(script, move |value| send.send(value).unwrap())
            .unwrap();
        receive.recv_timeout(Duration::from_secs(5)).unwrap()
    };
    let original = eval("document.documentElement.lang");
    let deadline = Instant::now() + Duration::from_secs(12);
    eval("document.documentElement.lang = 'en'");
    let version = loop {
        let text = eval("document.getElementById('cloudflared-version').textContent");
        match text.as_str() {
            r#""Active cloudflared version 2026.12.0""# => break true,
            r#""cloudflared is missing. Reinstall the app.""# => break false,
            _ if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
            _ => panic!("Unexpected version message: {text}"),
        }
    };
    while eval("document.getElementById('app-version')?.textContent") != r#""Cloudflared UI 1.0.0""# {
        assert!(Instant::now() < deadline, "Expected Cloudflared UI 1.0.0");
        thread::sleep(Duration::from_millis(50));
    }
    if std::env::var_os("EXPECT_BUNDLED_CLOUDFLARED").is_some() {
        assert!(version, "Missing installed cloudflared");
    }
    eval("document.documentElement.lang = 'it'");
    let italian = eval("document.getElementById('cloudflared-version').textContent");
    assert_eq!(
        italian,
        if version {
            r#""Versione attiva di cloudflared 2026.12.0""#
        } else {
            r#""cloudflared manca nell’app. Reinstalla l’app.""#
        }
    );
    eval(&format!("document.documentElement.lang = {original}"));
}
