use super::*;
use tauri::{ipc::CallbackFn, test::*, webview::InvokeRequest, WebviewWindowBuilder};

fn check(bundle: Bundle, expected: Result<&'static str, &'static str>) {
    let app = mock_builder()
        .manage(bundle)
        .invoke_handler(tauri::generate_handler![cloudflared_version])
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    assert_ipc_response(
        &window,
        InvokeRequest {
            cmd: "cloudflared_version".into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: Default::default(),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.into(),
        },
        expected,
    );
}

#[test]
fn intel_reports_version_from_bundled_amd64() {
    check(
        Bundle {
            resources: "/Applications/Test.app/Contents/Resources".into(),
            arch: "x86_64",
            probe: |path| match path.to_str() {
                Some("/Applications/Test.app/Contents/Resources/cloudflared/amd64") => {
                    Ok("cloudflared version 2026.12.0 (built 2026-12-03-14:53 UTC)\n".into())
                }
                _ => Err("missing"),
            },
        },
        Ok("2026.12.0"),
    );
}

#[test]
fn apple_silicon_reports_version_from_bundled_arm64() {
    check(
        Bundle {
            resources: "/Applications/Test.app/Contents/Resources".into(),
            arch: "aarch64",
            probe: |path| match path.to_str() {
                Some("/Applications/Test.app/Contents/Resources/cloudflared/arm64") => {
                    Ok("cloudflared version 2026.12.0 (built 2026-12-03-14:53 UTC)\n".into())
                }
                _ => Err("missing"),
            },
        },
        Ok("2026.12.0"),
    );
}

#[test]
fn missing_bundle_does_not_fall_back_to_path() {
    check(
        Bundle::native("/nonexistent/Test.app/Contents/Resources".into()),
        Err("missing"),
    );
}

#[test]
fn corrupted_resource_is_rejected_before_launch() {
    let dir = tempfile::tempdir().unwrap();
    let resources = dir.path().join("cloudflared");
    std::fs::create_dir(&resources).unwrap();
    for cpu in ["amd64", "arm64"] {
        std::fs::write(resources.join(cpu), b"corrupted").unwrap();
    }
    check(Bundle::native(dir.path().into()), Err("integrity"));
}
