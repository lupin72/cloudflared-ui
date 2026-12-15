use super::*;

fn logs(session: &Session) -> mpsc::Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    session._app.listen("tunnel-log", move |event| {
        let _ = tx.send(serde_json::from_str(event.payload()).unwrap());
    });
    rx
}

#[test]
fn live_output_preserves_original_lines_and_separates_streams() {
    let s = Session::new(
        r#"
        printf '%s' '{"level":"info","message":"caff'
        printf '\303'
        printf '\250"}\n'
        printf '%s\n' '{"level":"warn","message":"Retrying"}' >&2
        printf 'Provided Tunnel token is not valid.' >&2
    "#,
    );
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    let lines: Vec<_> = (0..3)
        .map(|_| events.recv_timeout(Duration::from_secs(10)).unwrap())
        .collect();
    for (stream, level, text) in [
        ("stdout", "info", r#"{"level":"info","message":"caffè"}"#),
        (
            "stderr",
            "warning",
            r#"{"level":"warn","message":"Retrying"}"#,
        ),
        ("stderr", "error", "Provided Tunnel token is not valid."),
    ] {
        assert!(
            lines.contains(&json!({"id":ID,"stream":stream,"level":level,"text":text})),
            "{lines:?}"
        );
    }
}

#[test]
fn fragmented_credentials_never_reach_error_events() {
    let token = token();
    let s = Session::new(&format!(
        r#"
        printf 'failed: %s' '{}' >&2
        printf '%s\n' '{}' >&2
        printf '%s' '{{"level":"error","error":"bad AAAAAAAAAAAAA'
        printf '%s\n' 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=","headers":{{"Authorization":"Bearer synthetic-header"}},"password":"synthetic-password"}}'
        printf '%s' 'failed: --token synthetic-cli Authorization: Basic synthetic-basic' >&2
        printf '%s\n' '{{"message":"failed: ?access_token=synthetic-query","nested":[{{"api\u004bey":"synthetic-key"}}]}}'
    "#,
        &token[..29],
        &token[29..]
    ));
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    for _ in 0..4 {
        let line = events.recv_timeout(Duration::from_secs(10)).unwrap();
        let text = line["text"].as_str().unwrap();
        assert!(
            text.contains("[REDACTED]")
                && !text.contains("synthetic-")
                && !text.contains(&token[..29])
                && !text.contains("AAAAAAAAAA"),
            "{text}"
        );
        assert!(text.contains("failed:") || text.contains("bad "));
    }
}

#[test]
fn concurrent_tunnels_keep_their_own_lines_after_oversized_output() {
    const OTHER: &str = "11111111-2222-4333-8444-555555555555";
    let other = STANDARD.encode(
        String::from_utf8(STANDARD.decode(token()).unwrap())
            .unwrap()
            .replace(ID, OTHER),
    );
    let s = Session::new(&format!(
        r#"
        read -r credential
        if test "$credential" = '{other}'; then
            printf '%17000snever-publish\n' x
            printf '2026-01-02T03:04:05Z WRN edge B\n' >&2
        else
            printf 'ERR edge A\n'
        fi
    "#
    ));
    s.call("add_tunnel", json!({ "name":"Synthetic", "token":other }))
        .unwrap();
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    s.call("start_tunnel", json!({"id":OTHER})).unwrap();
    let mut lines = (0..2)
        .map(|_| events.recv_timeout(Duration::from_secs(10)).unwrap())
        .collect::<Vec<_>>();
    lines.sort_by_key(|line| line["id"].to_string());
    assert_eq!(
        lines[0],
        json!({"id":ID,"level":"error","stream":"stdout","text":"ERR edge A"})
    );
    assert_eq!(
        lines[1],
        json!({"id":OTHER,"level":"warning","stream":"stderr","text":"2026-01-02T03:04:05Z WRN edge B"})
    );
}

#[test]
fn diagnostic_errors_keep_context_without_url_or_header_credentials() {
    let s = Session::new(
        r#"
        printf '%s\n' 'ERR https://user:synthetic-url@example.test/path X-Auth-Key: synthetic-header' >&2
        printf '%s\n' '{"level":"error","message":"Authorization: Bearer synthetic-duplicate","message":"retry failed"}'
    "#,
    );
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    for _ in 0..2 {
        let line = events.recv_timeout(Duration::from_secs(10)).unwrap();
        let text = line["text"].as_str().unwrap();
        assert!(!text.contains("synthetic-"), "{text}");
        assert!(
            text.contains("example.test/path") || text.contains("retry failed"),
            "{text}"
        );
    }
}

#[test]
fn long_non_secret_paths_are_preserved_verbatim() {
    let path = "/Applications/Cloudflared-UI/Contents/Resources/cloudflared/amd64";
    let s = Session::new(&format!("echo 'INF binary {path}'"));
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    let line = events.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(line["text"], format!("INF binary {path}"));
}
