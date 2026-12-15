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

#[test]
fn history_reopens_with_only_redacted_output() {
    let s = Session::new("read -r token; echo \"ERR failed $token password=synthetic-secret\"");
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    let live = events.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(live["text"], "ERR failed [REDACTED] password=[REDACTED]");
    s.event("starting");
    assert_eq!(
        s.events.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({"id":ID,"state":"retrying","seconds":0,"retryIn":1})
    );
    s.action("stop_tunnel").unwrap();
    let reopened = Session::open("", Some(s._dir.path()));
    let history = reopened.call("log_history", json!({})).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["text"], live["text"]);
    assert_eq!(history[0]["id"], ID);
    assert!(!history.to_string().contains("synthetic-secret"));
    assert!(!history.to_string().contains(&token()));
}

#[test]
fn history_keeps_only_the_newest_quarter_mib_for_up_to_seven_days() {
    let s = Session::new(
        r#"
        i=1
        while [ "$i" -le 17 ]; do
            printf 'INF %s %15500s\n' "$i" x
            i=$((i+1))
        done
    "#,
    );
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    for _ in 0..17 {
        events.recv_timeout(Duration::from_secs(30)).unwrap();
    }
    s.action("stop_tunnel").unwrap();
    s.elapsed.store(604799, Ordering::Relaxed);
    let history = s.call("log_history", json!({})).unwrap();
    let lines = history.as_array().unwrap();
    assert_eq!(lines.len(), 16);
    assert!(lines[0]["text"].as_str().unwrap().starts_with("INF 2 "));
    assert!(lines[15]["text"].as_str().unwrap().starts_with("INF 17 "));
    s.elapsed.store(604801, Ordering::Relaxed);
    assert_eq!(s.call("log_history", json!({})), Ok(json!([])));
    let reopened = Session::open("", Some(s._dir.path()));
    assert_eq!(reopened.call("log_history", json!({})), Ok(json!([])));
}

#[test]
fn copy_and_export_share_only_matching_safe_events() {
    let other_id = "11111111-2222-4333-8444-555555555555";
    let other = STANDARD.encode(
        String::from_utf8(STANDARD.decode(token()).unwrap())
            .unwrap()
            .replace(ID, other_id),
    );
    let s = Session::new(&format!(
        r#"
        read -r credential
        if test "$credential" = '{other}'; then
            echo 'ERR excluded tunnel'
        else
            echo 'INF excluded level'
            printf 'ERR caffè %s %s Authorization: Bearer synthetic-secret\n' "$credential" 'password="one\"synthetic-tail"'
        fi
    "#
    ));
    s.call("add_tunnel", json!({ "name":"Synthetic", "token":other }))
        .unwrap();
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    s.call("start_tunnel", json!({"id":other_id})).unwrap();
    for _ in 0..3 {
        events.recv_timeout(Duration::from_secs(30)).unwrap();
    }
    let share = |destination: &str| {
        s.call(
            "share_logs",
            json!({"destination":destination,"id":ID,"level":"error"}),
        )
        .unwrap()
    };
    let filename = share("export");
    let exported = fs::read_to_string(s._dir.path().join(filename.as_str().unwrap())).unwrap();
    share("copy");
    assert_eq!(
        exported,
        fs::read_to_string(s._dir.path().join("clipboard")).unwrap()
    );
    assert_eq!(exported.lines().count(), 1);
    assert!(exported.contains(ID) && exported.contains("ERR caffè [REDACTED]"));
    for secret in [
        "excluded",
        "synthetic-secret",
        "synthetic-tail",
        &token(),
        &other,
    ] {
        assert!(!exported.contains(secret));
    }
}

#[test]
fn clear_removes_all_levels_across_restarts() {
    let s = Session::new("echo 'INF a'; echo 'ERR b'");
    let events = logs(&s);
    s.action("start_tunnel").unwrap();
    for _ in 0..2 {
        events.recv_timeout(Duration::from_secs(30)).unwrap();
    }
    assert_eq!(
        s.call("log_history", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    s.call("clear_logs", json!({})).unwrap();
    assert_eq!(s.call("log_history", json!({})), Ok(json!([])));
    let reopened = Session::open("", Some(s._dir.path()));
    assert_eq!(reopened.call("log_history", json!({})), Ok(json!([])));
}
