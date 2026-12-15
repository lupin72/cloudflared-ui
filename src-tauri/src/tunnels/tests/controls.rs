use super::*;
use crate::tunnels::controls::*;
use std::{fs, os::unix::fs::PermissionsExt, sync::mpsc, time::Duration};
use tauri::{Listener, WebviewWindow};

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
struct Session {
    keys: Memory,
    elapsed: Arc<AtomicU64>,
    window: WebviewWindow<MockRuntime>,
    events: mpsc::Receiver<Value>,
    _app: tauri::App<MockRuntime>,
    _dir: tempfile::TempDir,
}

impl Session {
    fn new(script: &str) -> Self {
        Self::with_credentials(script, |keys, _| keys)
    }

    fn with_credentials<C: Credentials>(
        script: &str,
        credentials: impl FnOnce(Memory, PathBuf) -> C,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("cloudflared");
        fs::create_dir(&bin).unwrap();
        let path = bin.join("amd64");
        fs::write(
            &path,
            format!("#!/bin/sh\nif [ \"$1\" = --version ]; then exit 0; fi\n{script}\n"),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        // macOS can delay the first execution of a new script. Run the
        // fixture once before the tunnel event deadlines start.
        assert!(std::process::Command::new(path)
            .arg("--version")
            .status()
            .unwrap()
            .success());
        let elapsed = Arc::new(AtomicU64::default());
        let keys = Memory::default();
        let store = Store::new(
            dir.path().into(),
            credentials(keys.clone(), dir.path().join("tunnels.json")),
        );
        let clock = elapsed.clone();
        let base = std::time::Instant::now();
        store.processes.lock().unwrap().now =
            Box::new(move || base + Duration::from_secs(clock.load(Ordering::Relaxed)));
        let app = mock_builder()
            .manage(crate::cloudflared::Bundle::simulated(dir.path().into()))
            .manage(store)
            .invoke_handler(tauri::generate_handler![
                add_tunnel,
                crate::tunnels::changes::edit_tunnel,
                crate::tunnels::changes::remove_tunnel,
                list_tunnels,
                tunnel_status,
                start_tunnel,
                stop_tunnel,
                quit
            ])
            .build(mock_context(noop_assets()))
            .unwrap();
        let (tx, events) = mpsc::channel();
        app.listen("tunnel-state", move |e| {
            let _ = tx.send(serde_json::from_str(e.payload()).unwrap());
        });
        let window = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let s = Self {
            keys,
            elapsed,
            window,
            events,
            _app: app,
            _dir: dir,
        };
        s.call("add_tunnel", json!({"name":"Synthetic","token":token()}))
            .unwrap();
        s
    }
    fn call(&self, cmd: &str, body: Value) -> Result<Value, Value> {
        get_ipc_response(
            &self.window,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: body.into(),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .map(|r| r.deserialize().unwrap())
    }
    fn action(&self, cmd: &str) -> Result<Value, Value> {
        self.call(cmd, json!({"id":ID}))
    }
    fn event(&self, state: &str) {
        assert_eq!(
            self.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            json!({"id":ID,"state":state,"seconds":0})
        );
    }
}

#[test]
fn start_once_then_stop() {
    let s = Session::new("exec /bin/sleep 30");
    assert_eq!(s.action("start_tunnel"), Ok(Value::Null));
    s.event("starting");
    assert_eq!(s.action("start_tunnel"), Err(json!("busy")));
    assert_eq!(s.action("stop_tunnel"), Ok(Value::Null));
    s.event("stopped");
    assert_eq!(
        s.call("tunnel_status", json!({})).unwrap()[0]["state"],
        "stopped"
    );
}

#[test]
fn failed_child_reports_error_without_echoing_credentials_and_can_restart() {
    let s = Session::new("cat >&2; exit 255");
    for _ in 0..2 {
        s.action("start_tunnel").unwrap();
        s.event("starting");
        s.event("error");
    }
}

fn ready_session(expected: &str) -> (Session, impl Fn(&str, u32)) {
    ready_session_with_credentials(expected, |keys, _| keys)
}

fn ready_session_with_credentials<C: Credentials>(
    expected: &str,
    credentials: impl FnOnce(Memory, PathBuf) -> C,
) -> (Session, impl Fn(&str, u32)) {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        time::Instant,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let s = Session::with_credentials(
        &format!(
            r#"
 read -r secret
 test "$secret" = '{}' || exec /bin/sleep 30
 test "$*" = "tunnel --config config.yml --no-autoupdate --metrics 127.0.0.1:0 --output json run --token-file /dev/stdin" || exit 2
 printf '%s' '{{"message":"Generated Connector '
 echo 'ID: {ID}"}}'
 echo '{{"message":"Starting metrics server on 127.0.0.1:{port}/metrics"}}' >&2
 exec /bin/sleep 30
 "#,
            expected
        ),
        credentials,
    );
    let respond = move |connector: &str, count: u32| {
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut socket = loop {
            if let Ok((socket, _)) = listener.accept() {
                break socket;
            }
            assert!(Instant::now() < deadline, "no readiness request");
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut request = [0; 512];
        let n = socket.read(&mut request).unwrap();
        assert!(request[..n].starts_with(b"GET /ready HTTP/1."));
        let code = if count > 0 { 200 } else { 503 };
        let body = json!({"status":code,"connectorId":connector,"readyConnections":count});
        write!(
            socket,
            "HTTP/1.1 {code} Test\r\nConnection: close\r\n\r\n{body}"
        )
        .unwrap();
    };
    (s, respond)
}

#[test]
fn only_matching_ready_connections_start_and_preserve_elapsed_time() {
    let (s, respond) = ready_session(&token());
    s.action("start_tunnel").unwrap();
    s.event("starting");
    respond("11111111-2222-4333-8444-555555555555", 1);
    respond(ID, 0);
    assert_eq!(
        s.call("tunnel_status", json!({})).unwrap()[0]["state"],
        "starting"
    );
    s.elapsed.store(120, Ordering::Relaxed);
    respond(ID, 1);
    s.event("connected");
    s.elapsed.store(185, Ordering::Relaxed);
    respond(ID, 2);
    respond(ID, 1);
    assert_eq!(
        s.call("tunnel_status", json!({})).unwrap()[0]["seconds"],
        65
    );
    respond(ID, 0);
    s.event("reconnecting");
    respond(ID, 1);
    s.event("connected");
    respond("11111111-2222-4333-8444-555555555555", 1);
    s.event("checking");
    s.elapsed.store(195, Ordering::Relaxed);
    respond(ID, 1);
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":ID,"state":"connected","seconds":10})
    );
    s.action("stop_tunnel").unwrap();
    s.event("stopped");
}

#[test]
fn quit_stops_managed_children_and_blocks_late_starts() {
    let s = Session::new("exec /bin/sleep 30");
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(s.call("quit", json!({})), Ok(Value::Null));
    s.event("stopped");
    assert_eq!(s.action("start_tunnel"), Err(json!("exiting")));
}

// MockRuntime::request_exit is unimplemented. The native lifecycle test covers app.exit.
#[tauri::command]
fn quit(app: tauri::AppHandle<MockRuntime>) {
    shutdown(&app);
}

mod changes;
mod logs;
