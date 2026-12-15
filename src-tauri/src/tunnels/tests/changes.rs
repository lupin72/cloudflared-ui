use super::*;

#[test]
fn rename_preserves_identity_and_startup_choice_on_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let original = json!({"id":ID,"name":"Old","autoStart":true});
    std::fs::write(
        dir.path().join("tunnels.json"),
        json!([original]).to_string(),
    )
    .unwrap();
    let keys = Memory::default();
    let expected = json!({"id":ID,"name":"New","autoStart":true});
    assert_eq!(
        invoke(
            &dir,
            keys.clone(),
            "edit_tunnel",
            json!({"id":ID,"name":"New"})
        ),
        Ok(expected.clone())
    );
    assert_eq!(
        invoke(&dir, keys, "list_tunnels", json!({})),
        Ok(json!([expected]))
    );
}

#[test]
fn invalid_edits_do_not_even_rename() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Memory::default();
    let original = invoke(
        &dir,
        keys.clone(),
        "add_tunnel",
        json!({"name":"Old","token":token()}),
    )
    .unwrap();
    let other = STANDARD.encode(
        String::from_utf8(STANDARD.decode(token()).unwrap())
            .unwrap()
            .replace(ID, "11111111-2222-4333-8444-555555555555"),
    );
    for (name, input, error) in [
        ("New", other.as_str(), "wrongTunnel"),
        ("New", "bad", "invalidToken"),
        (" ", "", "invalidName"),
    ] {
        assert_eq!(
            invoke(
                &dir,
                keys.clone(),
                "edit_tunnel",
                json!({"id":ID,"name":name,"token":input})
            ),
            Err(json!(error))
        );
    }
    assert_eq!(
        invoke(&dir, keys, "list_tunnels", json!({})),
        Ok(json!([original]))
    );
}
