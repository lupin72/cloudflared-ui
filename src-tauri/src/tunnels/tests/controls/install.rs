use super::*;

const HEALTHY: &str = r#"
read -r token
echo '{"message":"Generated Connector ID: 01234567-89ab-4cde-8123-456789abcdef"}'
echo '{"message":"Starting metrics server on 127.0.0.1:1/metrics"}'
exec /bin/sleep 30
"#;

fn change(s: &Session, confirmed: bool, interrupt: &[&str]) -> Result<Value, Value> {
    s.call("change_cloudflared", json!({"target":"2027.1.0", "rollback":false, "confirmed":confirmed, "interrupt":interrupt}))
}

#[test]
fn cancellation_preserves_the_active_version() {
    let s = Session::new("exit 1");
    assert_eq!(change(&s, false, &[]), Err(json!("cancelled")));
    assert_eq!(
        s.call("cloudflared_version", json!({})),
        Ok(json!("2026.12.0"))
    );
}

#[test]
fn active_tunnel_requires_explicit_interruption_consent() {
    let s = Session::new(HEALTHY);
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(change(&s, true, &[]), Err(json!("consent")));
    s.action("stop_tunnel").unwrap();
    s.event("stopped");
}

#[test]
fn install_uses_verified_version_for_display_and_subsequent_checks() {
    let s = Session::new(HEALTHY);
    change(&s, true, &[]).unwrap();
    assert_eq!(
        s.call("cloudflared_version", json!({})),
        Ok(json!("2027.1.0"))
    );
    assert_eq!(
        s.call("check_cloudflared_update", json!({"manual":false}))
            .unwrap()["status"],
        "current"
    );
}

use crate::updates::{install::Installer, Updates};
use sha2::{Digest, Sha256};
use std::path::Path;
pub(super) fn fixture(dir: &Path) -> (Updates, Installer) {
    release(dir, HEALTHY, |_, _| {})
}

fn release(
    dir: &Path,
    script: &str,
    alter: impl FnOnce(&mut Value, &mut Vec<u8>),
) -> (Updates, Installer) {
    let binary = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'cloudflared version 2027.1.0'; exit 0; fi\n{script}\n"
    );
    let (updates, mut installer) = artifact(dir, binary.as_bytes(), alter);
    // Probe the synthetic executable before starting the tunnel trial, as on macOS.
    installer.verify = |path, _, tag| {
        let output = std::process::Command::new(path)
            .env_clear()
            .arg("--version")
            .output()
            .map_err(|_| "startup")?;
        if output.status.success()
            && output.stdout == format!("cloudflared version {tag}\n").as_bytes()
        {
            Ok(())
        } else {
            Err("startup")
        }
    };
    (updates, installer)
}

fn artifact(
    dir: &Path,
    binary: &[u8],
    alter: impl FnOnce(&mut Value, &mut Vec<u8>),
) -> (Updates, Installer) {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        Default::default(),
    ));
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o755);
    header.set_size(binary.len() as u64);
    header.set_cksum();
    tar.append_data(&mut header, "cloudflared", binary).unwrap();
    let mut data = tar.into_inner().unwrap().finish().unwrap();
    let name = "cloudflared-darwin-amd64.tgz";
    let url =
        format!("https://github.com/cloudflare/cloudflared/releases/download/2027.1.0/{name}");
    let sha = |v: &[u8]| {
        Sha256::digest(v)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let mut metadata = json!({"tag_name":"2027.1.0","draft":false,"prerelease":false,
       "body":format!("{name}: {}",sha(binary)),
       "assets":[{"name":name,"browser_download_url":url,"size":data.len(),"digest":format!("sha256:{}",sha(&data))}]});
    alter(&mut metadata, &mut data);
    let updates = Updates::new(
        dir.into(),
        "amd64",
        "2026.12.0",
        || 100,
        move || Some(metadata.to_string().into_bytes()),
    );
    let mut installer = Installer::native(dir.into(), "amd64");
    installer.download = Box::new(move |source| {
        if source == url {
            Ok(data.clone())
        } else {
            Err("network")
        }
    });
    (updates, installer)
}

fn plan(s: &Session) -> Value {
    s.call("cloudflared_plan", json!({})).unwrap()
}

#[test]
fn restarts_only_confirmed_processes_and_can_restore_offline() {
    let s = Session::new(HEALTHY);
    s.action("start_tunnel").unwrap();
    s.event("starting");
    let other = Session::open(HEALTHY, Some(s._dir.path()));
    let (tx, changes) = mpsc::channel();
    s._app.listen("cloudflared-changed", move |event| {
        tx.send(event.payload().to_owned()).unwrap();
    });
    change(&s, true, &[ID]).unwrap();
    assert_eq!(changes.try_recv().unwrap(), r#""2027.1.0""#);
    assert_eq!(other.action("start_tunnel"), Err(json!("external")));
    assert_eq!(plan(&s)["previous"], "2026.12.0");
    assert_eq!(plan(&s)["running"][0]["version"], "2027.1.0");
    let rollback = json!({"target":"2026.12.0","rollback":true,"confirmed":true,"interrupt":[ID]});
    s.call("change_cloudflared", rollback).unwrap();
    assert_eq!(changes.try_recv().unwrap(), r#""2026.12.0""#);
    assert_eq!(other.action("start_tunnel"), Err(json!("external")));
    assert_eq!(plan(&s)["running"][0]["version"], "2026.12.0");
    assert_eq!(
        s.call("cloudflared_version", json!({})),
        Ok(json!("2026.12.0"))
    );
    s.action("stop_tunnel").unwrap();
}

#[test]
fn failed_launch_restarts_the_previous_build() {
    let s = Session::with_release(HEALTHY, |dir| release(dir, "exit 1", |_, _| {}));
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(change(&s, true, &[ID]), Err(json!("startup")));
    assert_eq!(
        s.call("cloudflared_version", json!({})),
        Ok(json!("2026.12.0"))
    );
    assert_eq!(plan(&s)["running"][0]["version"], "2026.12.0");
    s.action("stop_tunnel").unwrap();
}

#[test]
fn rejects_corrupt_or_untrusted_artifacts_before_interruption() {
    for case in ["download", "hash", "origin", "cpu", "signature", "version"] {
        let s = Session::with_release(HEALTHY, |dir| {
            let (updates, mut installer) = release(dir, HEALTHY, |meta, bytes| match case {
                "download" => bytes[0] ^= 1,
                "hash" => {
                    meta["body"] =
                        json!(format!("cloudflared-darwin-amd64.tgz: {}", "0".repeat(64)))
                }
                "origin" => {
                    meta["assets"][0]["browser_download_url"] =
                        json!("https://example.invalid/asset")
                }
                "cpu" => meta["assets"][0]["name"] = json!("cloudflared-darwin-arm64.tgz"),
                _ => {}
            });
            if case == "signature" {
                installer.verify = |_, _, _| Err("signature")
            }
            if case == "version" {
                installer.verify = |_, _, _| Err("startup")
            }
            (updates, installer)
        });
        s.action("start_tunnel").unwrap();
        s.event("starting");
        let reason = match case {
            "signature" => "signature",
            "version" => "startup",
            _ => "integrity",
        };
        assert_eq!(change(&s, true, &[ID]), Err(json!(reason)));
        assert_eq!(
            s.call("cloudflared_version", json!({})),
            Ok(json!("2026.12.0"))
        );
        s.action("stop_tunnel").unwrap();
        s.event("stopped");
    }
}

#[test]
fn stop_during_download_survives_the_version_change_event() {
    use std::sync::Mutex;
    let (begin, downloading) = mpsc::channel();
    let (resume, go) = mpsc::channel();
    let go = Mutex::new(go);
    let s = Session::with_release(HEALTHY, |dir| {
        let (updates, mut installer) = fixture(dir);
        let download = installer.download;
        installer.download = Box::new(move |source| {
            begin.send(()).unwrap();
            go.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            download(source)
        });
        (updates, installer)
    });
    let (tx, rx) = mpsc::channel();
    s._app.listen("cloudflared-changed", move |event| {
        tx.send(event.payload().to_owned()).unwrap()
    });
    s.action("start_tunnel").unwrap();
    s.event("starting");
    let window = s.window.clone();
    let task =
        std::thread::spawn(move || {
            get_ipc_response(&window,InvokeRequest{
        cmd:"change_cloudflared".into(),callback:CallbackFn(0),error:CallbackFn(1),
        url:"tauri://localhost".parse().unwrap(),
        body:json!({"target":"2027.1.0","rollback":false,"confirmed":true,"interrupt":[ID]}).into(),
        headers:Default::default(),invoke_key:INVOKE_KEY.into(),
    }).map(|_|())
        });
    downloading.recv_timeout(Duration::from_secs(5)).unwrap();
    s.action("stop_tunnel").unwrap();
    s.event("stopped");
    resume.send(()).unwrap();
    task.join().unwrap().unwrap();
    assert_eq!(rx.try_recv().unwrap(), r#""2027.1.0""#);
    assert_eq!(plan(&s)["running"], json!([]));
    assert_eq!(
        s.call("tunnel_status", json!({})).unwrap()[0]["state"],
        "stopped"
    );
}

#[test]
fn rejects_unsigned_native_and_wrong_architecture_executables() {
    for (cpu, error) in [(12, "integrity"), (7, "signature")] {
        let s = Session::with_release(HEALTHY, |dir| {
            // Synthetic 64-bit Mach-O executable header, no load commands or signature.
            let mut binary = [0; 32];
            binary[..16]
                .copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe, cpu, 0, 0, 1, 3, 0, 0, 0, 2, 0, 0, 0]);
            artifact(dir, &binary, |_, _| {})
        });
        assert_eq!(change(&s, true, &[]), Err(json!(error)));
        assert_eq!(
            s.call("cloudflared_version", json!({})),
            Ok(json!("2026.12.0"))
        );
    }
}

#[test]
fn rollback_cannot_announce_a_different_version_for_the_bundle() {
    let s = Session::with_release(HEALTHY, |dir| {
        let versions = dir.join("versions-amd64");
        fs::create_dir(&versions).unwrap();
        fs::write(
            versions.join("active.json"),
            json!({
                "active": {"version":"2026.12.0","digest":null},
                "previous": {"version":"2026.11.0","digest":null}
            })
            .to_string(),
        )
        .unwrap();
        fixture(dir)
    });
    let (tx, rx) = mpsc::channel();
    s._app.listen("cloudflared-changed", move |_| {
        let _ = tx.send(());
    });
    let rollback = json!({"target":"2026.11.0","rollback":true,"confirmed":true,"interrupt":[]});
    assert_eq!(
        s.call("change_cloudflared", rollback),
        Err(json!("integrity"))
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(
        s.call("cloudflared_version", json!({})),
        Ok(json!("2026.12.0"))
    );
}

#[test]
fn update_check_rejects_an_invalid_local_version_before_using_the_cache() {
    let s = Session::with_release(HEALTHY, |dir| {
        let versions = dir.join("versions-amd64");
        fs::create_dir(&versions).unwrap();
        fs::write(
            versions.join("active.json"),
            json!({"active":{"version":"invalid","digest":"a".repeat(64)}}).to_string(),
        )
        .unwrap();
        fixture(dir)
    });
    assert_eq!(
        s.call("check_cloudflared_update", json!({"manual":false})),
        Err(json!("integrity"))
    );
}

#[test]
fn another_session_recognizes_the_owner_after_update_and_rollback() {
    let s = Session::new(HEALTHY);
    let other = Session::open(HEALTHY, Some(s._dir.path()));
    let (tx, logs) = mpsc::channel();
    s.window.listen_any("tunnel-log", move |_| {
        let _ = tx.send(());
    });
    s.action("start_tunnel").unwrap();
    logs.recv_timeout(Duration::from_secs(10)).unwrap();
    let owner = || other.call("quick_status", json!({})).unwrap()["tunnels"][0]["state"].clone();
    assert_eq!(owner(), "external");
    change(&s, true, &[ID]).unwrap();
    assert_eq!(owner(), "external");
    s.call(
        "change_cloudflared",
        json!({"target":"2026.12.0","rollback":true,"confirmed":true,"interrupt":[ID]}),
    )
    .unwrap();
    assert_eq!(owner(), "external");
    s.action("stop_tunnel").unwrap();
}

#[test]
fn rejected_trial_keeps_credentials_blocked_during_recovery() {
    let rejected = r#"
        read -r token
        echo '{"message":"Register tunnel error from server side","error":"Unauthorized: Invalid tunnel secret"}' >&2
        exit 1
    "#;
    let s = Session::with_release(HEALTHY, |dir| release(dir, rejected, |_, _| {}));
    s.action("start_tunnel").unwrap();
    s.event("starting");
    assert_eq!(change(&s, true, &[ID]), Err(json!("startup")));
    s.event("starting");
    s.event("rejected");
    assert_eq!(s.action("start_tunnel"), Err(json!("rejected")));
    assert_eq!(
        s.call("cloudflared_version", json!({})),
        Ok(json!("2026.12.0"))
    );
    assert_eq!(plan(&s)["running"], json!([]));
}

#[test]
fn pending_retry_uses_the_version_selected_at_its_deadline() {
    for rollback in [false, true] {
        let s = if rollback {
            let s = Session::with_release(HEALTHY, |dir| release(dir, "exit 1", |_, _| {}));
            change(&s, true, &[]).unwrap();
            s
        } else {
            Session::new("exit 1")
        };
        s.action("start_tunnel").unwrap();
        s.event("starting");
        assert_eq!(
            s.events.recv_timeout(Duration::from_secs(5)).unwrap()["retryIn"],
            1
        );
        let target = if rollback { "2026.12.0" } else { "2027.1.0" };
        s.call(
            "change_cloudflared",
            json!({"target":target,"rollback":rollback,"confirmed":true,"interrupt":[]}),
        )
        .unwrap();
        assert_eq!(plan(&s)["running"], json!([]));
        assert_eq!(s.call("tunnel_status", json!({})).unwrap()[0]["retryIn"], 1);
        let (tx, logs) = mpsc::channel();
        s.window.listen_any("tunnel-log", move |_| {
            let _ = tx.send(());
        });
        s.elapsed.store(1, Ordering::Relaxed);
        s.event("starting");
        logs.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(plan(&s)["running"][0]["version"], target);
        s.action("stop_tunnel").unwrap();
        s.event("stopped");
    }
}

#[test]
fn replacing_a_disconnected_process_preserves_the_outage() {
    use crate::language::{Language, Preference};
    let s = Session::new(HEALTHY);
    s._app
        .manage(std::sync::Mutex::new(Language::resolve(Preference::En)));
    let alerts = alerts(&s);
    s.action("start_tunnel").unwrap();
    s.event("starting");
    s.elapsed.store(299, Ordering::Relaxed);
    change(&s, true, &[ID]).unwrap();
    s.event("starting");
    assert!(alerts.try_recv().is_err());
    s.elapsed.store(300, Ordering::Relaxed);
    assert_eq!(
        alerts.recv_timeout(Duration::from_secs(3)).unwrap()["id"],
        ID
    );
    s.action("stop_tunnel").unwrap();
}
