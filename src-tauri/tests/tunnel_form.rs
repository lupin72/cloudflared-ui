// WKWebView needs a native main-thread event loop.
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::{webview::PageLoadEvent, Manager};

fn main() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        report(panic);
        std::process::exit(1);
    }));
    let (ready, loaded) = mpsc::channel();
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = format!("io.github.lupin72.test.{}", uuid::Uuid::new_v4());
    let dir = tempfile::tempdir().unwrap();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(dir.path().into()),
    );
    std::fs::write(
        dir.path().join("tunnels.json"),
        r#"[{"id":"01234567-89ab-4cde-8123-456789abcdef","name":"Home","autoStart":false}]"#,
    )
    .unwrap();
    let app = cloudflared_ui::builder()
        .on_page_load(move |_, page| {
            if matches!(page.event(), PageLoadEvent::Finished) {
                ready.send(()).unwrap();
            }
        })
        .build(context)
        .unwrap();
    let handle = app.handle().clone();
    let scenario = thread::spawn(move || {
        let timeout = Duration::from_secs(10);
        loaded.recv_timeout(timeout).unwrap();
        let window = handle.get_webview_window("main").unwrap();
        let check = |script: &str| {
            let deadline = Instant::now() + timeout;
            loop {
                let (tx, rx) = mpsc::channel();
                window
                    .eval_with_callback(script, move |value| tx.send(value).unwrap())
                    .unwrap();
                if rx.recv_timeout(timeout).unwrap() == "true" {
                    break;
                }
                assert!(Instant::now() < deadline, "Condition failed: {script}");
                thread::sleep(Duration::from_millis(50));
            }
        };
        check("document.querySelector('#tunnels button[type=submit]').disabled === false");
        window
            .eval(
                r#"
          document.documentElement.lang = "en";
          document.querySelector('#tunnel-name').value = "Synthetic";
          document.querySelector('#tunnel-token').value = "invalid";
          document.querySelector('#tunnels form button[type=button]').click();
        "#,
            )
            .unwrap();
        check("document.querySelector('#tunnel-token').type === 'text' && document.querySelector('#tunnels form button').textContent === 'Hide'");
        window
            .eval(
                r#"
          document.querySelector('#start-now').checked = true;
          document.querySelector('#tunnels form').requestSubmit();
          document.querySelector('#start-now').click();
          document.querySelector('#tunnels form button[type=button]').click();
        "#,
            )
            .unwrap();
        check("document.querySelector('#tunnel-token').type === 'password' && document.querySelector('#tunnels [role=status]').textContent === 'Check the token or command.'");
        check("document.querySelector('#start-now').checked && !document.querySelector('#start-now').disabled && !document.querySelector('#tunnels form button[type=button]').disabled");
        window.eval("document.querySelector('#start-now').click(); document.documentElement.lang = 'it'").unwrap();
        check("document.querySelector('#tunnels [role=status]').textContent === 'Controlla il token o il comando.'");
        check("document.querySelector('label[for=start-now]')?.textContent === 'Avvia subito' && !document.querySelector('#start-now').checked");
        window.eval("document.documentElement.lang = 'en'").unwrap();
        check("document.querySelector('label[for=start-now]')?.textContent === 'Start now'");
        check("document.querySelector('#tunnels li .edit')?.textContent === 'Edit'");
        window
            .eval("document.querySelector('#tunnels li .edit').click()")
            .unwrap();
        check("document.querySelector('#tunnel-name').value === 'Home' && document.querySelector('#tunnel-token').value === '' && !document.querySelector('#tunnel-token').required");
        window.eval("document.querySelector('#tunnel-name').value = 'Office'; document.querySelector('#tunnels form').requestSubmit()").unwrap();
        check("document.querySelector('#tunnels li').textContent.includes('Office') && document.querySelector('#tunnel-token').required");
        window.eval("document.documentElement.lang = 'it'; document.querySelector('#tunnels li .remove').click()").unwrap();
        check("document.querySelector('#tunnels dialog[open]')?.textContent.includes('Rimuovi dal Mac')");
        window
            .eval("document.querySelector('#tunnels dialog .cancel').click()")
            .unwrap();
        check("!document.querySelector('#tunnels dialog[open]') && document.querySelector('#tunnels li .edit').textContent === 'Modifica'");
        window.eval("window.__TAURI__.core.invoke('quit')").unwrap();
    });
    assert_eq!(app.run_return(|_, _| {}), 0);
    scenario.join().unwrap();
}
