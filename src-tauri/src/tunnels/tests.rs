use super::*;
use serde_json::{json, Value};
use tauri::{ipc::CallbackFn, test::*, webview::InvokeRequest, WebviewWindowBuilder};

const ID: &str = "01234567-89ab-4cde-8123-456789abcdef";
fn token() -> String {
    STANDARD.encode(
        json!({"a":"abcdef0123456789abcdef0123456789","t":ID,
        "s":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="})
        .to_string(),
    )
}

#[derive(Default, Clone)]
struct Memory(std::sync::Arc<Mutex<std::collections::HashMap<String, String>>>);
impl Credentials for Memory {
    fn get(&self, id: &str) -> Result<Vec<u8>, ()> {
        self.0
            .lock()
            .unwrap()
            .get(id)
            .map(|s| s.as_bytes().to_vec())
            .ok_or(())
    }
    fn add(&self, id: &str, token: &str) -> Result<(), ()> {
        let mut keys = self.0.lock().unwrap();
        if keys.contains_key(id) {
            return Err(());
        }
        keys.insert(id.to_string(), token.to_string());
        Ok(())
    }
    fn replace(&self, id: &str, token: &[u8]) -> Result<(), ()> {
        *self.0.lock().unwrap().get_mut(id).ok_or(())? = String::from_utf8(token.to_vec()).unwrap();
        Ok(())
    }
    fn remove(&self, id: &str) -> Result<(), ()> {
        self.0.lock().unwrap().remove(id).map(|_| ()).ok_or(())
    }
}

fn invoke(
    dir: &tempfile::TempDir,
    credentials: impl Credentials,
    cmd: &str,
    body: Value,
) -> Result<Value, Value> {
    let app = mock_builder()
        .manage(Store::new(dir.path().into(), credentials))
        .invoke_handler(tauri::generate_handler![
            add_tunnel,
            super::changes::edit_tunnel,
            super::changes::remove_tunnel,
            list_tunnels,
            super::startup::set_auto_start,
            super::controls::tunnel_status
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    ipc(&window, cmd, body)
}

fn ipc(window: &tauri::WebviewWindow<MockRuntime>, cmd: &str, body: Value) -> Result<Value, Value> {
    get_ipc_response(
        window,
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
    .map(|body| body.deserialize().unwrap())
}

#[test]
fn reopen_returns_only_metadata_with_literal_name() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    let name = "<img src=x onerror=alert(1)> $(echo hello)";
    let expected = json!({"name":name, "id":ID, "autoStart":false});
    assert_eq!(
        invoke(
            &dir,
            keys.clone(),
            "add_tunnel",
            json!({"name":name,"token":token()})
        ),
        Ok(expected.clone())
    );
    assert_eq!(
        invoke(&dir, keys, "list_tunnels", json!({})),
        Ok(json!([expected]))
    );
}

#[test]
fn denied_keychain_leaves_no_tunnel() {
    struct Denied;
    impl Credentials for Denied {
        fn get(&self, _: &str) -> Result<Vec<u8>, ()> {
            Err(())
        }
        fn add(&self, _: &str, _: &str) -> Result<(), ()> {
            Err(())
        }
        fn remove(&self, _: &str) -> Result<(), ()> {
            Err(())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        invoke(
            &dir,
            Denied,
            "add_tunnel",
            json!({"name":"Home","token":token()})
        ),
        Err(json!("keychain"))
    );
    assert_eq!(
        invoke(&dir, Denied, "list_tunnels", json!({})),
        Ok(json!([]))
    );
}

#[test]
fn retry_after_disk_failure_does_not_find_a_stranded_credential() {
    struct DiskFailure(Memory, PathBuf);
    impl Credentials for DiskFailure {
        fn get(&self, _: &str) -> Result<Vec<u8>, ()> {
            Err(())
        }
        fn add(&self, id: &str, token: &str) -> Result<(), ()> {
            self.0.add(id, token)?;
            std::fs::rename(&self.1, self.1.with_extension("offline")).unwrap();
            Ok(())
        }
        fn remove(&self, id: &str) -> Result<(), ()> {
            self.0.remove(id)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    let body = json!({"name":"Home","token":token()});
    let failure = DiskFailure(keys.clone(), dir.path().to_owned());
    let result = invoke(&dir, failure, "add_tunnel", body.clone());
    std::fs::rename(dir.path().with_extension("offline"), dir.path()).unwrap();
    assert_eq!(result, Err(json!("storage")));
    assert!(invoke(&dir, keys, "add_tunnel", body).is_ok());
}

#[test]
fn same_id_in_install_command_is_duplicate_even_after_rename() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    let upper = STANDARD.encode(
        String::from_utf8(STANDARD.decode(token()).unwrap())
            .unwrap()
            .replace(ID, &ID.to_uppercase()),
    );
    let command = format!(" sudo cloudflared service install {upper} ");
    assert_eq!(
        invoke(
            &dir,
            keys.clone(),
            "add_tunnel",
            json!({"name":"Home","token":command})
        )
        .unwrap()["id"],
        ID
    );
    assert_eq!(
        invoke(
            &dir,
            keys,
            "add_tunnel",
            json!({"name":"Office","token":token()})
        ),
        Err(json!("duplicate"))
    );
}

#[test]
fn rejects_malformed_payloads_and_shell_text_without_echoing_input() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    for invalid in [
        format!(
            "sudo cloudflared service install {}; echo injected",
            token()
        ),
        format!("$(echo {})", token()),
        "not-base64".into(),
        STANDARD.encode("not-json"),
        // cloudflared's Go decoder also matches "T" to the tunnel ID.
        STANDARD.encode(format!(
            r#"{{"a":"abcdef0123456789abcdef0123456789","s":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=","t":"{ID}","T":"11111111-2222-4333-8444-555555555555"}}"#
        )),
        STANDARD.encode(json!({"t":ID}).to_string()),
        STANDARD
            .encode(json!({"a":"abcdef0123456789abcdef0123456789","t":ID,"s":"bad!"}).to_string()),
        STANDARD.encode(
            json!({"a":"","t":ID,"s":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}).to_string(),
        ),
    ] {
        assert_eq!(
            invoke(
                &dir,
                keys.clone(),
                "add_tunnel",
                json!({"name":"Home","token":invalid})
            ),
            Err(json!("invalidToken"))
        );
    }
    assert_eq!(
        invoke(
            &dir,
            keys.clone(),
            "add_tunnel",
            json!({"name":"  ","token":token()})
        ),
        Err(json!("invalidName"))
    );
    assert_eq!(invoke(&dir, keys, "list_tunnels", json!({})), Ok(json!([])));
}

#[test]
#[ignore = "uses a unique service in the user's macOS Keychain"]
fn mac_keychain_round_trip() {
    use security_framework::passwords::{delete_generic_password, get_generic_password};
    let dir = tempfile::tempdir().unwrap();
    let service = format!(
        "io.github.lupin72.cloudflared-ui.test.{}",
        uuid::Uuid::new_v4()
    );
    let command = format!("cloudflared service install {}", token());
    let result = invoke(
        &dir,
        Keychain(service.clone()),
        "add_tunnel",
        json!({"name":"Synthetic","token":command}),
    );
    let stored = get_generic_password(&service, ID);
    let cleanup = delete_generic_password(&service, ID);
    assert!(result.is_ok());
    assert!(stored.is_ok_and(|bytes| bytes == token().as_bytes()));
    cleanup.unwrap();
    assert_eq!(
        get_generic_password(&service, ID)
            .err()
            .map(|error| error.code()),
        Some(-25300)
    );
}

#[test]
fn saved_tunnel_is_stopped_until_explicit_start() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    invoke(
        &dir,
        keys.clone(),
        "add_tunnel",
        json!({"name":"Synthetic","token":token()}),
    )
    .unwrap();
    assert_eq!(
        invoke(&dir, keys, "tunnel_status", json!({})),
        Ok(json!([{"id":ID,"state":"stopped","seconds":0}]))
    );
}

mod changes;
mod controls;

mod startup;
