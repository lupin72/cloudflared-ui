use super::*;
use crate::tunnels::controls::*;
use std::{fs, os::unix::fs::PermissionsExt, sync::mpsc, time::Duration};
use tauri::{Listener, Manager, WebviewWindow};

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
        Self::open(script, None)
    }
    fn open(script: &str, data: Option<&std::path::Path>) -> Self {
        Self::with_credentials(script, data, |keys, _| keys)
    }

    fn with_credentials<C: Credentials>(
        script: &str,
        data: Option<&std::path::Path>,
        credentials: impl FnOnce(Memory, PathBuf) -> C,
    ) -> Self {
        Self::configured(script, data, install::fixture, credentials)
    }
    fn with_release(
        script: &str,
        fixture: impl FnOnce(
            &std::path::Path,
        ) -> (crate::updates::Updates, crate::updates::install::Installer),
    ) -> Self {
        Self::configured(script, None, fixture, |keys, _| keys)
    }
    fn configured<C: Credentials>(
        script: &str,
        data: Option<&std::path::Path>,
        fixture: impl FnOnce(
            &std::path::Path,
        ) -> (crate::updates::Updates, crate::updates::install::Installer),
        credentials: impl FnOnce(Memory, PathBuf) -> C,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("cloudflared");
        fs::create_dir_all(&bin).unwrap();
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
        let mut store = Store::new(
            data.unwrap_or(dir.path()).into(),
            credentials(
                keys.clone(),
                data.unwrap_or(dir.path()).join("tunnels.json"),
            ),
        );
        let clock = elapsed.clone();
        store.log_time = Box::new(move || 1_800_000_000 + clock.load(Ordering::Relaxed));
        let clock = elapsed.clone();
        let base = std::time::Instant::now();
        store.processes.lock().unwrap().now =
            Box::new(move || base + Duration::from_secs(clock.load(Ordering::Relaxed)));
        let (updates, installer) = fixture(dir.path());
        let clipboard = dir.path().join("clipboard");
        let app = mock_builder()
            .manage(crate::tunnels::controls::logs::Destinations {
                downloads: Some(dir.path().into()),
                clipboard: Box::new(move |data| fs::write(&clipboard, data)),
            })
            .manage(updates)
            .manage(installer)
            .manage(crate::cloudflared::Bundle::simulated(dir.path().into()))
            .manage(store)
            .invoke_handler(tauri::generate_handler![
                external::external_processes,
                add_tunnel,
                crate::tunnels::changes::edit_tunnel,
                crate::tunnels::changes::remove_tunnel,
                list_tunnels,
                crate::tunnels::controls::logs::log_history,
                crate::tunnels::controls::logs::clear_logs,
                crate::tunnels::controls::logs::share_logs,
                crate::updates::check_cloudflared_update,
                crate::cloudflared::cloudflared_version,
                crate::updates::install::change_cloudflared,
                crate::updates::install::cloudflared_plan,
                tunnel_status,
                start_tunnel,
                stop_tunnel,
                crate::tunnels::quick::start_all,
                crate::tunnels::quick::quick_status,
                crate::tunnels::quick::stop_all,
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
        if data.is_none() {
            s.call("add_tunnel", json!({"name":"Synthetic","token":token()}))
                .unwrap();
        }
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
fn transient_exits_retry_once_per_deadline_without_echoing_credentials() {
    let s = Session::new("cat >&2; exit 255");
    s.action("start_tunnel").unwrap();
    s.event("starting");
    for delay in [1, 2, 4, 8, 16, 32, 60, 60, 60] {
        assert_eq!(
            s.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            json!({"id":ID,"state":"retrying","seconds":0,"retryIn":delay})
        );
        assert_eq!(s.action("start_tunnel"), Err(json!("busy")));
        s.elapsed.fetch_add(delay - 1, Ordering::Relaxed);
        assert!(s.events.recv_timeout(Duration::from_millis(220)).is_err());
        assert_eq!(s.call("tunnel_status", json!({})).unwrap()[0]["retryIn"], 1);
        s.elapsed.fetch_add(1, Ordering::Relaxed);
        s.event("starting");
    }
    s.action("stop_tunnel").unwrap();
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
        None,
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
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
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
    use crate::language::{Language, Preference};
    s._app
        .manage(std::sync::Mutex::new(Language::resolve(Preference::En)));
    let alerts = alerts(&s);
    for start in [400, 800] {
        s.elapsed.store(start, Ordering::Relaxed);
        respond(ID, 0);
        s.event("reconnecting");
        recovery::signal(s._app.handle(), recovery::Signal::Wake);
        s.elapsed.store(start + 299, Ordering::Relaxed);
        respond(ID, 0);
        assert!(alerts.recv_timeout(Duration::from_millis(150)).is_err());
        s.elapsed.store(start + 300, Ordering::Relaxed);
        respond(ID, 0);
        assert_eq!(
            alerts.recv_timeout(Duration::from_secs(2)).unwrap(),
            json!({"id":ID,"body":"Tunnel “Synthetic” has been disconnected for 5 minutes."})
        );
        respond(ID, 1);
        s.event("connected");
    }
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
mod install;
mod logs;
#[test]
fn unknown_external_is_read_only_and_does_not_block_start() {
    let s = Session::new("exec /bin/sleep 30");
    let path = s._dir.path().join("synthetic").join("cloudflared");
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::copy("/bin/sleep", &path).unwrap();
    let mut child = std::process::Command::new(path).arg("30").spawn().unwrap();
    let pid = child.id();
    s._app.state::<Store>().processes.lock().unwrap().pids = Box::new(move || vec![pid]);
    let list = || s.call("external_processes", json!({})).unwrap();
    assert_eq!(list(), json!([{"pid":pid,"id":null}]));
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(s.call("stop_all", json!({})), Ok(json!([])));
    s.event("stopped");
    assert_eq!(list(), json!([{"pid":pid,"id":null}]));
    s.call("quit", json!({})).unwrap();
    assert_eq!(list(), json!([{"pid":pid,"id":null}]));
    assert!(child.try_wait().unwrap().is_none());
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(list(), json!([]));
}

#[test]
fn restore_skips_external_tunnel_and_starts_next_selection() {
    let owner = Session::new("read -r secret\nexec /bin/sleep 120");
    let other = Session::open(
        "read -r secret\nexec /bin/sleep 120",
        Some(owner._dir.path()),
    );
    add_second(&other);
    for id in [ID, OTHER] {
        crate::tunnels::startup::set_auto_start(other._app.state(), id.into(), true).unwrap();
    }
    owner.action("start_tunnel").unwrap();
    owner.event("starting");
    crate::tunnels::startup::restore(other._app.handle());
    assert_eq!(
        other.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":OTHER,"state":"starting","seconds":0})
    );
    other.call("stop_all", json!({})).unwrap();
    assert_eq!(other.action("start_tunnel"), Err(json!("external")));
    owner.action("stop_tunnel").unwrap();
    owner.event("stopped");
}

#[test]
fn another_session_recognizes_the_same_live_tunnel_and_cannot_control_it() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let owner = Session::new(&format!(
        "read -r secret\necho $$ > '{}'\nexec /bin/sleep 120",
        pid_file.display()
    ));
    let other = Session::open(
        "read -r secret\necho ready\nexec /bin/sleep 120",
        Some(owner._dir.path()),
    );
    add_second(&other);
    let (tx, changes) = mpsc::channel();
    other.window.listen_any("tunnels-changed", move |event| {
        let _ = tx.send(event.payload().to_owned());
    });
    external::watch(other._app.handle().clone());
    owner.action("start_tunnel").unwrap();
    owner.event("starting");
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let pid: u32 = loop {
        if let Ok(value) = fs::read_to_string(&pid_file) {
            if let Ok(pid) = value.trim().parse() {
                break pid;
            }
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    };
    for session in [&owner, &other] {
        session._app.state::<Store>().processes.lock().unwrap().pids = Box::new(move || vec![pid]);
    }
    let list = |s: &Session| s.call("external_processes", json!({})).unwrap();
    // During exec macOS may temporarily deny process metadata.
    while list(&other) == json!([]) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        changes.recv_timeout(Duration::from_secs(5)).unwrap(),
        "null"
    );
    assert_eq!(list(&owner), json!([]));
    assert_eq!(list(&other), json!([{"pid":pid,"id":ID}]));
    assert_eq!(
        other.call("quick_status", json!({})).unwrap()["tunnels"][0]["state"],
        "external"
    );
    assert_eq!(other.action("start_tunnel"), Err(json!("external")));
    let (tx, results) = mpsc::channel();
    other
        .window
        .listen_any("tunnel-control-result", move |event| {
            tx.send(event.payload().to_owned()).unwrap();
        });
    let (tx, logs) = mpsc::channel();
    other.window.listen_any("tunnel-log", move |event| {
        tx.send(serde_json::from_str::<Value>(event.payload()).unwrap())
            .unwrap();
    });
    assert_eq!(other.call("start_all", json!({})), Ok(json!([])));
    assert_eq!(results.recv_timeout(Duration::from_secs(5)).unwrap(), "[]");
    assert_eq!(
        other.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":OTHER,"state":"starting","seconds":0})
    );
    assert_eq!(
        logs.recv_timeout(Duration::from_secs(30)).unwrap()["id"],
        OTHER
    );
    assert_eq!(other.action("stop_tunnel"), Err(json!("stopped")));
    assert_eq!(other.call("stop_all", json!({})), Ok(json!([])));
    assert_eq!(
        other.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":OTHER,"state":"stopped","seconds":0})
    );
    assert_eq!(list(&other), json!([{"pid":pid,"id":ID}]));
    other.call("start_all", json!({})).unwrap();
    assert_eq!(
        logs.recv_timeout(Duration::from_secs(30)).unwrap()["id"],
        OTHER
    );
    other.call("quit", json!({})).unwrap();
    for state in ["starting", "stopped"] {
        assert_eq!(
            other.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            json!({"id":OTHER,"state":state,"seconds":0})
        );
    }
    assert_eq!(list(&other), json!([{"pid":pid,"id":ID}]));
    owner.action("stop_tunnel").unwrap();
    owner.event("stopped");
    assert_eq!(list(&other), json!([]));
    assert_eq!(
        other.call("quick_status", json!({})).unwrap()["tunnels"][0]["state"],
        "stopped"
    );
}

#[test]
fn edge_rejection_suspends_relaunch_until_credentials_change() {
    let s = Session::new(&format!(
        r#"
        read -r secret
        if test "$secret" = '{}'; then
            echo '{{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}}' >&2
        fi
        exit 1
    "#,
        token()
    ));
    s.action("start_tunnel").unwrap();
    s.event("starting");
    s.event("rejected");
    recovery::signal(s._app.handle(), recovery::Signal::Wake);
    recovery::signal(s._app.handle(), recovery::Signal::Path(false));
    recovery::signal(s._app.handle(), recovery::Signal::Path(true));
    s.elapsed.store(3600, Ordering::Relaxed);
    assert!(s.events.recv_timeout(Duration::from_millis(250)).is_err());
    assert_eq!(s.action("start_tunnel"), Err(json!("rejected")));
    let rotated = STANDARD.encode(
        json!({"a":"abcdef0123456789abcdef0123456789","t":ID,
        "s":STANDARD.encode([1;32])})
        .to_string(),
    );
    s.keys.0.lock().unwrap().insert(ID.into(), rotated);
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap()["retryIn"],
        1
    );
    s.action("stop_tunnel").unwrap();
}

#[test]
fn internal_recovery_clears_earlier_rejection_and_resets_backoff() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let s = Session::new(&format!(
        r#"
        read -r secret
        if /bin/mkdir "$0.attempt"; then
            echo '{{"message":"Request failed","error":"Unauthorized: Invalid tunnel secret"}}'
            exit 1
        fi
        echo '{{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}}'
        echo '{{"message":"Generated Connector ID: {ID}"}}'
        echo '{{"message":"Starting metrics server on 127.0.0.1:{port}/metrics"}}'
        while test ! -f "$0.done"; do /bin/sleep 0.1; done
    "#
    ));
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap()["retryIn"],
        1
    );
    s.elapsed.store(1, Ordering::Relaxed);
    s.event("starting");
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        assert!(socket.read(&mut [0; 512]).unwrap() > 0);
        let body = json!({"status":200,"connectorId":ID,"readyConnections":1});
        write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}").unwrap();
        sent.send(()).unwrap();
    });
    received.recv_timeout(Duration::from_secs(5)).unwrap();
    s.event("connected");
    fs::write(s._dir.path().join("cloudflared/amd64.done"), "").unwrap();
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":ID,"state":"retrying","seconds":0,"retryIn":1})
    );
    s.action("stop_tunnel").unwrap();
    s.event("stopped");
    s.elapsed.store(100, Ordering::Relaxed);
    assert!(s.events.recv_timeout(Duration::from_millis(250)).is_err());
}

#[test]
fn quit_cancels_pending_retry() {
    let s = Session::new("read -r secret; exit 1");
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap()["retryIn"],
        1
    );
    s.call("quit", json!({})).unwrap();
    s.event("stopped");
    s.elapsed.store(3600, Ordering::Relaxed);
    assert!(s.events.recv_timeout(Duration::from_millis(250)).is_err());
    assert_eq!(s.action("start_tunnel"), Err(json!("exiting")));
}

#[test]
fn registration_before_first_probe_supersedes_rejection_without_claiming_readiness() {
    let s = Session::new(
        r#"
        read -r secret
        echo '{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}' >&2
        echo '{"message":"Registered tunnel connection","connIndex":0}' >&2
        exit 1
        "#,
    );
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":ID,"state":"retrying","seconds":0,"retryIn":1})
    );
    s.action("stop_tunnel").unwrap();
}

#[test]
fn repeated_global_controls_preserve_active_tunnels_and_skip_stopped_ones() {
    let s = Session::new("exec /bin/sleep 30");
    add_second(&s);
    s.action("start_tunnel").unwrap();
    s.event("starting");
    for _ in 0..2 {
        assert_eq!(s.call("start_all", json!({})), Ok(json!([])));
    }
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":OTHER,"state":"starting","seconds":0})
    );
    s.call("stop_tunnel", json!({"id":OTHER})).unwrap();
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":OTHER,"state":"stopped","seconds":0})
    );
    for _ in 0..2 {
        assert_eq!(s.call("stop_all", json!({})), Ok(json!([])));
    }
    s.event("stopped");
    assert!(s.events.try_recv().is_err());
}

const OTHER: &str = "11111111-2222-4333-8444-555555555555";
fn add_second(s: &Session) {
    let raw = String::from_utf8(STANDARD.decode(token()).unwrap()).unwrap();
    s.call(
        "add_tunnel",
        json!({"name":"Second","token":STANDARD.encode(raw.replace(ID, OTHER))}),
    )
    .unwrap();
}

#[test]
fn failed_start_is_visible_alongside_the_other_managed_tunnel() {
    let s = Session::new(&format!(
        r#"
        read -r secret
        if test "$secret" = '{}'; then
            echo '{{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}}' >&2
            exit 1
        fi
        exec /bin/sleep 30
    "#,
        token()
    ));
    add_second(&s);
    s.call("start_all", json!({})).unwrap();
    for _ in 0..3 {
        s.events.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    assert_eq!(
        s.call("quick_status", json!({})),
        Ok(json!({
            "connected":0,"errors":1,
            "tunnels":[
                {"id":ID,"name":"Synthetic","state":"rejected"},
                {"id":OTHER,"name":"Second","state":"starting"}
            ]
        }))
    );
    s.call("stop_all", json!({})).unwrap();
}

#[test]
fn adding_a_stopped_tunnel_invalidates_the_menu_without_sending_credentials() {
    let s = Session::new("exit 1");
    let (tx, rx) = mpsc::channel();
    s.window.listen_any("tunnels-changed", move |event| {
        tx.send(event.payload().to_owned()).unwrap();
    });
    add_second(&s);
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "null");
}

#[test]
fn rejected_global_starts_report_each_failed_id_to_the_menu() {
    let s = Session::new("exit 1");
    add_second(&s);
    s.call("quit", json!({})).unwrap();
    let (tx, rx) = mpsc::channel();
    s.window.listen_any("tunnel-control-result", move |event| {
        tx.send(serde_json::from_str::<Value>(event.payload()).unwrap())
            .unwrap();
    });
    assert_eq!(s.call("start_all", json!({})), Ok(json!([ID, OTHER])));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        json!([ID, OTHER])
    );
}

#[test]
fn stop_all_cancels_waiting_without_hiding_a_rejected_token() {
    let s = Session::new(&format!(
        r#"
        read -r secret
        if test "$secret" = '{}'; then
            echo '{{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}}' >&2
        fi
        exit 1
        "#,
        token()
    ));
    add_second(&s);
    s.action("start_tunnel").unwrap();
    s.event("starting");
    s.event("rejected");
    s.call("start_tunnel", json!({"id":OTHER})).unwrap();
    for state in ["starting", "retrying"] {
        let event = s.events.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(event["id"], OTHER);
        assert_eq!(event["state"], state);
    }
    let overview = |second: &str| {
        assert_eq!(
            s.call("quick_status", json!({})),
            Ok(json!({
                "connected":0,"errors":1,
                "tunnels":[
                    {"id":ID,"name":"Synthetic","state":"rejected"},
                    {"id":OTHER,"name":"Second","state":second}
                ]
            }))
        );
    };
    overview("retrying");
    assert_eq!(s.call("stop_all", json!({})), Ok(json!([])));
    overview("stopped");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":OTHER,"state":"stopped","seconds":0})
    );
    s.elapsed.store(3600, Ordering::Relaxed);
    assert!(s.events.recv_timeout(Duration::from_millis(250)).is_err());
}

#[test]
fn retry_yields_to_another_session_that_started_during_backoff() {
    let s = Session::new("read -r secret; exit 1");
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap()["retryIn"],
        1
    );
    let other = start_elsewhere(&s);
    recovery::signal(s._app.handle(), recovery::Signal::Wake);
    s.event("stopped");
    assert_eq!(
        s.call("quick_status", json!({})).unwrap()["tunnels"][0]["state"],
        "external"
    );
    assert_eq!(s.call("stop_all", json!({})), Ok(json!([])));
    assert_eq!(s.action("start_tunnel"), Err(json!("external")));
    other.action("stop_tunnel").unwrap();
    other.event("stopped");
}

fn start_elsewhere(s: &Session) -> Session {
    let other = Session::open(
        "read -r secret; echo ready; exec /bin/sleep 30",
        Some(s._dir.path()),
    );
    other.keys.0.lock().unwrap().insert(ID.into(), token());
    let (tx, logs) = mpsc::channel();
    other.window.listen_any("tunnel-log", move |_| {
        let _ = tx.send(());
    });
    other.action("start_tunnel").unwrap();
    other.event("starting");
    logs.recv_timeout(Duration::from_secs(10)).unwrap();
    other
}

#[test]
fn menu_shows_external_ownership_until_the_rejected_tunnel_is_free_again() {
    let s = Session::new(
        r#"read -r secret
        echo '{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}' >&2
        exit 1"#,
    );
    s.action("start_tunnel").unwrap();
    s.event("starting");
    s.event("rejected");
    let other = start_elsewhere(&s);
    let menu = || s.call("quick_status", json!({})).unwrap();
    assert_eq!(menu()["tunnels"][0]["state"], "external");
    assert_eq!(menu()["errors"], 0);
    assert_eq!(s.call("start_all", json!({})), Ok(json!([])));
    other.action("stop_tunnel").unwrap();
    other.event("stopped");
    assert_eq!(menu()["tunnels"][0]["state"], "rejected");
    assert_eq!(s.action("start_tunnel"), Err(json!("rejected")));
}

#[test]
fn network_return_and_wake_resume_only_pending_retries() {
    let s = Session::new("read -r secret; exit 1");
    let app = s._app.handle();
    s.action("start_tunnel").unwrap();
    s.event("starting");
    let retry = || {
        assert_eq!(
            s.events.recv_timeout(Duration::from_secs(5)).unwrap()["state"],
            "retrying"
        )
    };
    retry();
    recovery::signal(app, recovery::Signal::Path(true));
    recovery::signal(app, recovery::Signal::Path(false));
    assert!(s.events.recv_timeout(Duration::from_millis(250)).is_err());
    recovery::signal(app, recovery::Signal::Path(true));
    s.event("starting");
    retry();
    recovery::signal(app, recovery::Signal::Path(true));
    assert!(s.events.recv_timeout(Duration::from_millis(250)).is_err());
    recovery::signal(app, recovery::Signal::Wake);
    s.event("starting");
    retry();
    s.action("stop_tunnel").unwrap();
    s.event("stopped");
    recovery::signal(app, recovery::Signal::Wake);
    recovery::signal(app, recovery::Signal::Path(false));
    recovery::signal(app, recovery::Signal::Path(true));
    assert!(s.events.recv_timeout(Duration::from_millis(250)).is_err());
}

fn alerts(s: &Session) -> mpsc::Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    s._app.listen("tunnel-disconnected", move |event| {
        let _ = tx.send(serde_json::from_str(event.payload()).unwrap());
    });
    rx
}

#[test]
fn one_alert_after_five_minutes_across_retries() {
    let s = Session::new("read -r secret; exit 1");
    use crate::language::{Language, Preference};
    s._app
        .manage(std::sync::Mutex::new(Language::resolve(Preference::It)));
    let alerts = alerts(&s);
    s.action("start_tunnel").unwrap();
    for seconds in [299, 900] {
        s.event("starting");
        assert_eq!(
            s.events.recv_timeout(Duration::from_secs(8)).unwrap()["state"],
            "retrying"
        );
        assert!(alerts.try_recv().is_err());
        if seconds == 900 {
            s.elapsed.store(300, Ordering::Relaxed);
            assert_eq!(
                alerts.recv_timeout(Duration::from_secs(3)).unwrap(),
                json!({"id":ID,"body":"Il tunnel “Synthetic” è disconnesso da 5 minuti."})
            );
        }
        s.elapsed.store(seconds, Ordering::Relaxed);
    }
    s.event("starting");
    s.action("stop_tunnel").unwrap();
    assert!(alerts.recv_timeout(Duration::from_millis(250)).is_err());
}
