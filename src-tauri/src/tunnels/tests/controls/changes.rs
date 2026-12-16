use super::*;
use std::sync::atomic::AtomicBool;

fn rotated() -> String {
    STANDARD.encode(
        json!({"a":"abcdef0123456789abcdef0123456789","t":ID,
        "s":"BAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="})
        .to_string(),
    )
}

#[test]
fn rotation_restarts_a_starting_tunnel_with_the_new_secret() {
    let (s, respond) = ready_session(&rotated());
    s.action("start_tunnel").unwrap();
    s.event("starting");
    let command = format!("sudo cloudflared service install {}", rotated());
    assert_eq!(
        s.call("edit_tunnel", json!({"id":ID,"name":"New","token":command})),
        Ok(json!({"id":ID,"name":"New","autoStart":false}))
    );
    s.event("stopped");
    s.event("starting");
    respond(ID, 1);
    s.event("connected");
    s.action("stop_tunnel").unwrap();
}

struct Fault {
    keys: Memory,
    disk: Option<PathBuf>,
    locked: AtomicBool,
}

impl Fault {
    fn fail_commit(&self) {
        let path = self.disk.as_ref().unwrap();
        fs::rename(path, path.with_extension("offline")).unwrap();
        fs::create_dir(path).unwrap();
    }
}

impl Credentials for Fault {
    fn get(&self, id: &str) -> Result<Vec<u8>, ()> {
        if self.locked.load(Ordering::Relaxed) {
            return Err(());
        }
        self.keys.get(id)
    }
    fn add(&self, id: &str, value: &str) -> Result<(), ()> {
        self.keys.add(id, value)
    }
    fn replace(&self, id: &str, value: &[u8]) -> Result<(), ()> {
        if self.disk.is_none() {
            return Err(());
        }
        self.keys.replace(id, value)?;
        if value == rotated().as_bytes() {
            self.fail_commit();
        }
        Ok(())
    }
    fn remove(&self, id: &str) -> Result<(), ()> {
        if self.disk.is_none() {
            self.locked.store(true, Ordering::Relaxed);
            return Err(());
        }
        self.keys.remove(id)?;
        self.fail_commit();
        Ok(())
    }
}

#[test]
fn failed_rotation_keeps_original_name_and_working_token() {
    let (s, respond) = ready_session(&token());
    let path = s._dir.path().join("tunnels.json");
    for disk in [false, true] {
        let fault = Fault {
            keys: s.keys.clone(),
            locked: AtomicBool::new(false),
            disk: disk.then(|| path.clone()),
        };
        let result = invoke(
            &s._dir,
            fault,
            "edit_tunnel",
            json!({"id":ID,"name":"New","token":rotated()}),
        );
        if disk {
            fs::remove_dir(&path).unwrap();
            fs::rename(path.with_extension("offline"), &path).unwrap();
            assert_eq!(result, Err(json!("storage")));
        } else {
            assert_eq!(result, Err(json!("keychain")));
        }
        assert_eq!(
            s.call("list_tunnels", json!({})).unwrap()[0]["name"],
            "Synthetic"
        );
    }
    s.action("start_tunnel").unwrap();
    s.event("starting");
    respond(ID, 1);
    s.event("connected");
    s.action("stop_tunnel").unwrap();
}

#[test]
fn remove_stops_a_connected_tunnel_and_frees_the_credential_even_when_stopped() {
    let (s, respond) = ready_session(&token());
    s.action("start_tunnel").unwrap();
    s.event("starting");
    respond(ID, 1);
    s.event("connected");
    for active in [true, false] {
        assert_eq!(s.action("remove_tunnel"), Ok(Value::Null));
        if active {
            s.event("stopped");
        }
        assert_eq!(s.call("tunnel_status", json!({})), Ok(json!([])));
        assert_eq!(
            invoke(&s._dir, s.keys.clone(), "list_tunnels", json!({})),
            Ok(json!([]))
        );
        assert_eq!(s.action("start_tunnel"), Err(json!("storage")));
        s.call("add_tunnel", json!({"name":"Again","token":token()}))
            .unwrap();
    }
}

#[test]
fn failed_removal_recovers_the_active_tunnel() {
    for disk in [false, true] {
        let (s, respond) = ready_session_with_credentials(&token(), |keys, path| Fault {
            keys,
            locked: AtomicBool::new(false),
            disk: disk.then_some(path),
        });
        s.action("start_tunnel").unwrap();
        s.event("starting");
        respond(ID, 1);
        s.event("connected");
        let result = s.action("remove_tunnel");
        if disk {
            let path = s._dir.path().join("tunnels.json");
            fs::remove_dir(&path).unwrap();
            fs::rename(path.with_extension("offline"), path).unwrap();
            assert_eq!(result, Err(json!("storage")));
        } else {
            assert_eq!(result, Err(json!("keychain")));
        }
        assert_eq!(
            invoke(&s._dir, s.keys.clone(), "list_tunnels", json!({})),
            Ok(json!([{"id":ID,"name":"Synthetic","autoStart":false}]))
        );
        s.event("stopped");
        s.event("starting");
        respond(ID, 1);
        s.event("connected");
        s.action("stop_tunnel").unwrap();
    }
}

#[test]
fn stopped_tunnel_changes_refresh_the_menu_without_disclosing_credentials() {
    let s = Session::new("exit 1");
    let (tx, rx) = mpsc::channel();
    s.window.listen_any("tunnels-changed", move |event| {
        tx.send(event.payload().to_owned()).unwrap();
    });
    s.call("edit_tunnel", json!({"id":ID,"name":"Office"}))
        .unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "null");
    assert_eq!(
        s.call("quick_status", json!({})).unwrap()["tunnels"],
        json!([{"id":ID,"name":"Office","state":"stopped"}])
    );
    s.action("remove_tunnel").unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), "null");
    assert_eq!(
        s.call("quick_status", json!({})).unwrap()["tunnels"],
        json!([])
    );
}

#[test]
fn another_session_cannot_change_or_remove_a_running_tunnel() {
    let (owner, respond) = ready_session(&token());
    owner.action("start_tunnel").unwrap();
    owner.event("starting");
    respond(ID, 1);
    owner.event("connected");
    for (command, body) in [
        ("remove_tunnel", json!({"id":ID})),
        (
            "edit_tunnel",
            json!({"id":ID,"name":"Other","token":rotated()}),
        ),
    ] {
        assert_eq!(
            invoke(&owner._dir, owner.keys.clone(), command, body),
            Err(json!("external"))
        );
    }
    assert_eq!(
        owner.call("quick_status", json!({})).unwrap()["tunnels"],
        json!([{"id":ID,"name":"Synthetic","state":"connected"}])
    );
    owner.action("stop_tunnel").unwrap();
}

#[test]
fn only_a_new_token_resumes_a_rejected_tunnel() {
    let s = Session::new(&format!(
        r#"
        read -r secret
        if test "$secret" = '{}'; then
            echo '{{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}}' >&2
            exit 1
        fi
        exec sleep 60
    "#,
        token()
    ));
    s.action("start_tunnel").unwrap();
    s.event("starting");
    s.event("rejected");
    for value in [Value::Null, json!(token())] {
        s.call("edit_tunnel", json!({"id":ID,"name":"New","token":value}))
            .unwrap();
        assert_eq!(
            s.call("tunnel_status", json!({})).unwrap()[0]["state"],
            "rejected"
        );
    }
    s.call(
        "edit_tunnel",
        json!({"id":ID,"name":"New","token":rotated()}),
    )
    .unwrap();
    assert_eq!(
        s.call("tunnel_status", json!({})).unwrap()[0]["state"],
        "starting"
    );
    s.event("stopped");
    s.event("starting");
    s.action("stop_tunnel").unwrap();
}

#[test]
fn failed_removal_preserves_retry_deadline() {
    let s = Session::with_credentials("exit 1", None, |keys, _| Fault {
        keys,
        locked: AtomicBool::new(false),
        disk: None,
    });
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap()["retryIn"],
        1
    );
    assert_eq!(s.action("remove_tunnel"), Err(json!("keychain")));
    assert_eq!(s.call("tunnel_status", json!({})).unwrap()[0]["retryIn"], 1);
    s.elapsed.store(1, Ordering::Relaxed);
    s.event("starting");
    s.event("error");
}

#[test]
fn removing_a_rejected_tunnel_forgets_the_rejection() {
    let s = Session::new(
        r#"
        cat >/dev/null
        echo '{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}' >&2
        exit 1
    "#,
    );
    s.action("start_tunnel").unwrap();
    s.event("starting");
    s.event("rejected");
    s.action("remove_tunnel").unwrap();
    s.event("stopped");
    s.call("add_tunnel", json!({"name":"Again","token":token()}))
        .unwrap();
    s.action("start_tunnel").unwrap();
    s.event("starting");
    s.action("stop_tunnel").unwrap();
}

#[test]
fn removing_during_backoff_cancels_the_old_session_even_after_readding() {
    let s = Session::new("cat >/dev/null; exit 1");
    let alerts = alerts(&s);
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap()["retryIn"],
        1
    );
    s.action("remove_tunnel").unwrap();
    s.event("stopped");
    s.call("add_tunnel", json!({"name":"Again","token":rotated()}))
        .unwrap();
    let app = s._app.handle();
    recovery::signal(app, recovery::Signal::Path(false));
    s.elapsed.store(600, Ordering::Relaxed);
    recovery::signal(app, recovery::Signal::Wake);
    recovery::signal(app, recovery::Signal::Path(true));
    assert!(s.events.recv_timeout(Duration::from_millis(300)).is_err());
    assert!(matches!(alerts.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert_eq!(
        s.call("tunnel_status", json!({})).unwrap()[0]["state"],
        "stopped"
    );
}
