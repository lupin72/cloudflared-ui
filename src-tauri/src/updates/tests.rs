use super::*;
use serde_json::{json, Value};
use tauri::{ipc::CallbackFn, test::*, webview::InvokeRequest, WebviewWindowBuilder};

fn release(tag: &str, cpu: &str) -> Value {
    let name = format!("cloudflared-darwin-{cpu}.tgz");
    json!({
        "tag_name": tag, "draft": false, "prerelease": false,
        "assets": [{
            "name": name,
            "browser_download_url": format!("https://github.com/cloudflare/cloudflared/releases/download/{tag}/{name}")
        }]
    })
}

fn check(dir: &tempfile::TempDir, now: u64, manual: bool, response: Option<Value>) -> Value {
    scenario(dir, now, manual, response, "amd64").0
}

fn scenario(
    dir: &tempfile::TempDir,
    now: u64,
    manual: bool,
    response: Option<Value>,
    cpu: &'static str,
) -> (Value, Option<Value>) {
    use tauri::Listener;
    let app = mock_builder()
        .manage(Updates::new(
            dir.path().into(),
            cpu,
            "2026.9.9",
            move || now,
            move || {
                response
                    .as_ref()
                    .map(|value| value.to_string().into_bytes())
            },
        ))
        .invoke_handler(tauri::generate_handler![check_cloudflared_update])
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    app.listen("cloudflared-update", move |event| {
        send.send(serde_json::from_str(event.payload()).unwrap())
            .unwrap();
    });
    let result = get_ipc_response(
        &window,
        InvokeRequest {
            cmd: "check_cloudflared_update".into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: json!({"manual":manual}).into(),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        },
    )
    .unwrap()
    .deserialize()
    .unwrap();
    (result, receive.try_recv().ok())
}

#[test]
fn manual_check_reports_newer_official_release() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        check(&dir, 1800000000, true, Some(release("2026.10.0", "amd64"))),
        json!({"checkedAt":1800000000,"status":"available","latest":"2026.10.0"})
    );
}

#[test]
fn same_or_older_version_is_current() {
    let dir = tempfile::tempdir().unwrap();
    for tag in ["2026.9.9", "2025.12.20", "2026.9.8"] {
        assert_eq!(
            check(&dir, 100, true, Some(release(tag, "amd64")))["status"],
            "current"
        );
    }
}

#[test]
fn rejects_unstable_malformed_or_ambiguous_releases_and_wrong_cpu_or_origin() {
    let dir = tempfile::tempdir().unwrap();
    let valid = release("2027.1.0", "amd64");
    let mut cases = vec![
        release("2027.1.0", "arm64"),
        release("2027.13.0", "amd64"),
        release("2027.1.0-beta", "amd64"),
        release("2027.1.+1", "amd64"),
        json!({}),
    ];
    for key in ["draft", "prerelease"] {
        let mut candidate = valid.clone();
        candidate[key] = json!(true);
        cases.push(candidate);
    }
    let mut duplicate = valid.clone();
    duplicate["assets"]
        .as_array_mut()
        .unwrap()
        .push(valid["assets"][0].clone());
    cases.push(duplicate);
    for url in ["https://github.com/other/cloudflared/releases/download/2027.1.0/cloudflared-darwin-amd64.tgz",
        "https://github.com/cloudflare/cloudflared/releases/download/2027.1.1/cloudflared-darwin-amd64.tgz",
        "http://github.com/cloudflare/cloudflared/releases/download/2027.1.0/cloudflared-darwin-amd64.tgz"] {
        let mut candidate = valid.clone();
        candidate["assets"][0]["browser_download_url"] = json!(url);
        cases.push(candidate);
    }
    for candidate in cases {
        assert_eq!(
            check(&dir, 100, true, Some(candidate)),
            json!({"status":"incompatible","checkedAt":100})
        );
    }
}

#[test]
fn weekly_checks_survive_restarts_and_manual_checks_reset_the_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let newer = || Some(release("2026.9.10", "amd64"));
    let first = check(&dir, 100, false, newer());
    assert_eq!(first["status"], "available");
    assert_eq!(check(&dir, 604899, false, None), first);
    let offline = check(&dir, 604900, false, None);
    assert_eq!(offline, json!({"checkedAt":604900, "status":"network"}));
    assert_eq!(check(&dir, 604901, false, newer()), offline);
    let manual = check(&dir, 604902, true, newer());
    assert_eq!(manual["checkedAt"], 604902);
    assert_eq!(manual["status"], "available");
    assert_eq!(check(&dir, 1209701, false, None), manual);
    assert_eq!(check(&dir, 99, false, None)["checkedAt"], 99);
}

#[test]
fn apple_silicon_publishes_a_new_result_only_when_due() {
    let dir = tempfile::tempdir().unwrap();
    let (_, event) = scenario(
        &dir,
        100,
        false,
        Some(release("2027.1.1", "arm64")),
        "arm64",
    );
    assert_eq!(
        event,
        Some(json!({"checkedAt":100, "status":"available", "latest":"2027.1.1"}))
    );
    assert_eq!(scenario(&dir, 101, false, None, "arm64").1, None);
}
