use super::*;

#[test]
fn automatic_start_selection_survives_relaunch_and_can_be_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    let call = |cmd, body| invoke(&dir, keys.clone(), cmd, body);
    call("add_tunnel", json!({"name":"Synthetic","token":token()})).unwrap();
    for enabled in [true, false] {
        call("set_auto_start", json!({"id":ID,"enabled":enabled})).unwrap();
        assert_eq!(
            call("list_tunnels", json!({})),
            Ok(json!([{"id":ID,"name":"Synthetic","autoStart":enabled}]))
        );
    }
}

#[test]
fn adding_with_auto_start_does_not_imply_start_now() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    let call = |cmd, body| invoke(&dir, keys.clone(), cmd, body);
    let created = call(
        "add_tunnel",
        json!({"name":"Synthetic","token":token(),"autoStart":true}),
    )
    .unwrap();
    assert_eq!(created["autoStart"], true);
    assert_eq!(
        call("tunnel_status", json!({})).unwrap()[0]["state"],
        "stopped"
    );
}

#[test]
fn launch_restores_only_selected_tunnels_and_reopening_respects_stop() {
    use crate::tunnels::controls::*;
    use std::{fs, os::unix::fs::PermissionsExt, sync::mpsc, time::Duration};
    use tauri::Listener;
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    let bin = dir.path().join("cloudflared");
    fs::create_dir(&bin).unwrap();
    let path = bin.join("amd64");
    fs::write(&path, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    let other = "11111111-2222-4333-8444-555555555555";
    let second = STANDARD.encode(
        String::from_utf8(STANDARD.decode(token()).unwrap())
            .unwrap()
            .replace(ID, other),
    );
    for (name, raw, selected) in [("A", token(), true), ("B", second, false)] {
        invoke(
            &dir,
            keys.clone(),
            "add_tunnel",
            json!({"name":name,"token":raw,"autoStart":selected}),
        )
        .unwrap();
    }
    for _ in 0..2 {
        let store = Store::new(dir.path().into(), keys.clone());
        let now = std::time::Instant::now();
        store.processes.lock().unwrap().now = Box::new(move || now);
        let app = mock_builder()
            .manage(crate::cloudflared::Bundle::simulated(dir.path().into()))
            .manage(store)
            .invoke_handler(tauri::generate_handler![
                start_tunnel,
                stop_tunnel,
                tunnel_status,
                crate::tunnels::quick::quick_status,
                crate::tunnels::quick::start_all,
                crate::tunnels::quick::stop_all,
                crate::open_window
            ])
            .build(mock_context(noop_assets()))
            .unwrap();
        let (tx, events) = mpsc::channel();
        app.listen("tunnel-state", move |event| {
            tx.send(serde_json::from_str::<Value>(event.payload()).unwrap())
                .unwrap();
        });
        let window = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        crate::tunnels::startup::restore(app.handle());
        let call = |cmd, body| ipc(&window, cmd, body).unwrap();
        let states = || call("tunnel_status", json!({}));
        assert_eq!(states()[0]["state"], "starting");
        assert_eq!(states()[1]["state"], "stopped");
        assert_eq!(
            call("quick_status", json!({})),
            json!({"connected":0,"errors":0,"tunnels":[
                {"id":ID,"name":"A","state":"starting"},
                {"id":other,"name":"B","state":"stopped"}
            ]})
        );
        assert_eq!(
            events.recv_timeout(Duration::from_secs(2)).unwrap(),
            json!({"id":ID,"state":"starting","seconds":0})
        );
        call("stop_tunnel", json!({"id":ID}));
        call("open_window", json!({}));
        assert_eq!(states()[0]["state"], "stopped");
        call("start_tunnel", json!({"id":other}));
        assert_eq!(states()[1]["state"], "starting");
        assert_eq!(call("start_all", json!({})), json!([]));
        assert_eq!(states()[0]["state"], "starting");
        assert_eq!(call("stop_all", json!({})), json!([]));
        call("open_window", json!({}));
        assert_eq!(
            states(),
            json!([
                {"id":ID,"state":"stopped","seconds":0},
                {"id":other,"state":"stopped","seconds":0}
            ])
        );
    }
}
