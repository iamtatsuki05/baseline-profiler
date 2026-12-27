use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    process::{Command, Stdio},
    thread,
};
fn cli(args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_prof"));
    c.args(args)
        .env_remove("PROF_SERVER")
        .env_remove("PROF_KEY_FILE")
        .env_remove("PROF_TOKEN");
    c
}
fn output(args: &[&str]) -> Value {
    let o = cli(args).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}
#[test]
fn dry_run_maps_all_mutations_without_credentials() {
    let cases: Vec<(Vec<&str>, &str, &str)> = vec![
        (
            vec!["project", "create", "demo"],
            "POST",
            "/api/v2/projects",
        ),
        (
            vec!["project", "rename", "1", "renamed"],
            "PATCH",
            "/api/v2/projects/1",
        ),
        (
            vec!["project", "archive", "1"],
            "PATCH",
            "/api/v2/projects/1",
        ),
        (
            vec!["project", "unarchive", "1"],
            "PATCH",
            "/api/v2/projects/1",
        ),
        (
            vec!["project", "delete", "1"],
            "DELETE",
            "/api/v2/projects/1",
        ),
        (
            vec!["group", "create", "g", "--project", "1"],
            "POST",
            "/api/v2/projects/1/groups",
        ),
        (
            vec!["group", "rename", "2", "g2"],
            "PATCH",
            "/api/v2/groups/2",
        ),
        (vec!["group", "delete", "2"], "DELETE", "/api/v2/groups/2"),
        (
            vec!["run", "move", "3", "--group", "2"],
            "PATCH",
            "/api/v2/runs/3",
        ),
        (vec!["run", "rename", "3", "r2"], "PATCH", "/api/v2/runs/3"),
        (vec!["run", "star", "3"], "PATCH", "/api/v2/runs/3"),
        (vec!["run", "unstar", "3"], "PATCH", "/api/v2/runs/3"),
        (
            vec![
                "run",
                "list",
                "--page-size",
                "25",
                "--after",
                "3",
                "--project",
                "1",
            ],
            "GET",
            "/api/v2/runs?project_id=1&page_size=25&after=3",
        ),
        (
            vec![
                "key",
                "create",
                "reader",
                "--project",
                "1",
                "--scopes",
                "read,private",
            ],
            "POST",
            "/api/v2/keys",
        ),
        (vec!["key", "revoke", "2"], "DELETE", "/api/v2/keys/2"),
        (
            vec!["share", "create", "--runs", "3", "--metrics", "ms"],
            "POST",
            "/api/v2/shares",
        ),
        (
            vec!["share", "revoke", "abc"],
            "DELETE",
            "/api/v2/shares/abc",
        ),
    ];
    for (mut args, method, path) in cases {
        args.extend([
            "--server",
            "http://127.0.0.1:1",
            "--json",
            "--dry-run",
            "--request-id",
            "test-1",
        ]);
        let v = output(&args);
        assert_eq!(v["schema"], 1);
        assert_eq!(v["ok"], true);
        assert_eq!(v["data"]["method"], method);
        assert_eq!(v["data"]["path"], path);
        assert_eq!(v["data"]["validated"], false);
    }
}
#[test]
fn preview_dry_run_does_not_check_permissions_or_contact_server() {
    let v = output(&[
        "share",
        "preview",
        "--runs",
        "1",
        "--metrics",
        "ms",
        "--args",
        "batch",
        "--include-names",
        "--server",
        "http://127.0.0.1:1",
        "--dry-run",
        "--json",
    ]);
    assert_eq!(v["data"]["validated"], false);
    assert_eq!(v["data"]["method"], "POST");
    assert_eq!(v["data"]["path"], "/api/v2/shares");
    assert_eq!(v["data"]["body"]["include_names"], true);
}

#[test]
fn request_ids_reject_spaces_before_contacting_server() {
    let too_long = "x".repeat(129);
    for id in [
        " ",
        "two words",
        " leading",
        "trailing ",
        "",
        "tab\tkey",
        "日本語",
        &too_long,
    ] {
        let o = cli(&[
            "project",
            "create",
            "demo",
            "--request-id",
            id,
            "--server",
            "http://127.0.0.1:1",
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
        assert!(!o.status.success(), "accepted request ID {id:?}");
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(v["error"]["code"], "invalid_input");
    }
    let id = "!".repeat(128);
    assert_eq!(
        output(&[
            "project",
            "create",
            "demo",
            "--request-id",
            &id,
            "--server",
            "http://127.0.0.1:1",
            "--dry-run",
            "--json"
        ])["ok"],
        true
    );
}

#[test]
fn import_stdin_preserves_private_fields() {
    let mut c = cli(&[
        "import",
        "--project",
        "1",
        "--group",
        "2",
        "--server",
        "http://127.0.0.1:1",
        "--json",
        "--dry-run",
    ]);
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = json!({"name":"r","args":{},"metrics":{"ms":1},"profile":{"schema":1,"events":[]},"evidence":{"checks":[]}});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["data"]["body"]["runs"][0], input);
}
#[test]
fn json_errors_do_not_wait_or_expose_tokens() {
    for args in [
        vec!["project", "list", "--json"],
        vec![
            "project",
            "list",
            "--server",
            "https://user:secret@example.test",
            "--json",
        ],
        vec![
            "project",
            "list",
            "--server",
            "http://example.test",
            "--json",
        ],
    ] {
        let o = cli(&args)
            .env("PROF_TOKEN", "super-secret")
            .output()
            .unwrap();
        assert!(!o.status.success());
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"]["code"], "invalid_input");
        assert!(!String::from_utf8_lossy(&o.stdout).contains("super-secret"));
    }
}
fn server(status: &str, body: Value) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let status = status.to_owned();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let n = stream.read(&mut buffer).unwrap();
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..n]);
            if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..end]);
                let len = headers
                    .lines()
                    .find_map(|s| {
                        s.to_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|n| n.parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if bytes.len() >= end + 4 + len {
                    break;
                }
            }
        }
        let body = body.to_string();
        write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        String::from_utf8(bytes).unwrap()
    });
    (address, handle)
}
#[test]
fn metric_preview_only_reads_the_selected_run() {
    let (address, handle) = server(
        "200 OK",
        json!({"project_id":1,
        "run":{"name":"example","args":{},"metrics":{"ms":10}}}),
    );
    let o = cli(&[
        "share",
        "preview",
        "--runs",
        "1",
        "--metrics",
        "ms",
        "--server",
        &address,
        "--json",
    ])
    .env("PROF_TOKEN", "fixture-token")
    .output()
    .unwrap();
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["data"]["permission_validated"], false);
    assert!(
        handle
            .join()
            .unwrap()
            .starts_with("GET /api/v2/runs/1 HTTP/1.1")
    );
}

#[test]
fn actual_http_auth_idempotency_and_json_output() {
    let (address, handle) = server(
        "201 Created",
        json!({"id":7,"name":"demo","archived":false}),
    );
    let o = cli(&[
        "project",
        "create",
        "demo",
        "--server",
        &address,
        "--request-id",
        "setup-demo",
        "--json",
    ])
    .env("PROF_TOKEN", "fixture-token")
    .output()
    .unwrap();
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["data"]["id"], 7);
    let request = handle.join().unwrap();
    assert!(request.starts_with("POST /api/v2/projects HTTP/1.1"));
    assert!(request.contains("authorization: Bearer fixture-token"));
    assert!(request.contains("idempotency-key: setup-demo"));
    assert!(request.ends_with("{\"name\":\"demo\"}"));
}
#[test]
fn forbidden_and_conflict_are_stable_errors() {
    for (status, code) in [("403 Forbidden", "forbidden"), ("409 Conflict", "conflict")] {
        let (address, handle) = server(status, json!({"error":"private echoed input"}));
        let o = cli(&["run", "show", "1", "--server", &address, "--json"])
            .env("PROF_TOKEN", "fixture-token")
            .output()
            .unwrap();
        assert!(!o.status.success());
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(v["error"]["code"], code);
        assert_eq!(v["error"]["retryable"], false);
        assert!(!String::from_utf8_lossy(&o.stdout).contains("private echoed"));
        handle.join().unwrap();
    }
}
#[test]
fn key_file_is_supported_and_ambiguous_credentials_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("key");
    std::fs::write(&key, "fixture-token\n").unwrap();
    let (address, handle) = server("200 OK", json!([]));
    let o = cli(&["key", "list", "--server", &address, "--json"])
        .env("PROF_KEY_FILE", &key)
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(
        handle
            .join()
            .unwrap()
            .contains("authorization: Bearer fixture-token")
    );
    let o = cli(&["key", "list", "--server", "http://127.0.0.1:1", "--json"])
        .env("PROF_KEY_FILE", &key)
        .env("PROF_TOKEN", "fixture-token")
        .output()
        .unwrap();
    assert!(!o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["error"]["code"], "invalid_input");
}

struct ServerProcess(std::process::Child);
impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
fn real_server_complete_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    let mut server = ServerProcess(
        cli(&[
            "serve",
            "--port",
            &port.to_string(),
            "--data-dir",
            dir.path().join("db").to_str().unwrap(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap(),
    );
    let address = format!("http://127.0.0.1:{port}");
    let key = dir.path().join("db/admin.key");
    for _ in 0..100 {
        if key.exists() && std::net::TcpStream::connect(format!("127.0.0.1:{port}")).is_ok() {
            break;
        }
        assert!(server.0.try_wait().unwrap().is_none(), "server exited");
        thread::sleep(std::time::Duration::from_millis(20));
    }
    let invoke = |args: &[&str]| -> Value {
        let o = cli(args)
            .args(["--json", "--server", &address])
            .env("PROF_KEY_FILE", &key)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{args:?}: {} {}",
            String::from_utf8_lossy(&o.stderr),
            String::from_utf8_lossy(&o.stdout)
        );
        serde_json::from_slice::<Value>(&o.stdout).unwrap()["data"].clone()
    };
    assert_eq!(invoke(&["auth", "status"])["admin"], true);
    assert_eq!(invoke(&["capabilities"])["runs"], true);
    let project =
        invoke(&["project", "create", "cli-demo", "--request-id", "project-1"])["id"].to_string();
    assert_eq!(
        invoke(&["project", "create", "cli-demo", "--request-id", "project-1"])["id"].to_string(),
        project
    );
    let group = invoke(&["group", "create", "initial", "--project", &project])["id"].to_string();
    let group2 = invoke(&["group", "create", "moved", "--project", &project])["id"].to_string();
    let file = dir.path().join("run.json");
    let run = json!({"name":"example","args":{"batch":2},"metrics":{"ms":10},"profile":{"schema":1,"mode":"spans","events":[],"duration_ns":10,"dropped":0,"series":[],"sources":{}},"evidence":{"check":"ok"}});
    std::fs::write(&file, run.to_string()).unwrap();
    let id = invoke(&[
        "import",
        file.to_str().unwrap(),
        "--project",
        &project,
        "--group",
        &group,
    ])["ids"][0]
        .to_string();
    assert_eq!(
        invoke(&["run", "show", &id])["run"]["profile"],
        run["profile"]
    );
    assert_eq!(invoke(&["run", "star", &id])["starred"], true);
    assert_eq!(
        invoke(&["run", "move", &id, "--group", &group2])["group_id"].to_string(),
        group2
    );
    invoke(&["group", "delete", &group]);
    invoke(&["project", "rename", &project, "renamed"]);
    assert_eq!(invoke(&["project", "show", &project])["name"], "renamed");
    let preview = invoke(&["share", "preview", "--runs", &id, "--metrics", "ms"]);
    let issued = invoke(&["share", "create", "--runs", &id, "--metrics", "ms"]);
    let shared = cli(&["share", "read", "--server", &address, "--json"])
        .env("PROF_TOKEN", issued["token"].as_str().unwrap())
        .output()
        .unwrap();
    assert!(shared.status.success());
    let shared: Value = serde_json::from_slice(&shared.stdout).unwrap();
    assert_eq!(shared["data"]["snapshot"], preview["snapshot"]);
    assert!(
        shared["data"]["snapshot"]["runs"][0]
            .get("profile")
            .is_none()
    );
    let share_id = issued["link"]["id"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| issued["link"]["id"].to_string());
    invoke(&["share", "revoke", &share_id]);
    let reader = invoke(&[
        "key",
        "create",
        "reader",
        "--project",
        &project,
        "--scopes",
        "read",
    ]);
    let o = cli(&["run", "show", &id, "--server", &address, "--json"])
        .env("PROF_TOKEN", reader["token"].as_str().unwrap())
        .output()
        .unwrap();
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(v["data"]["run"].get("profile").is_none());
    let o = cli(&["run", "star", &id, "--server", &address, "--json"])
        .env("PROF_TOKEN", reader["token"].as_str().unwrap())
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&o.stdout).unwrap()["error"]["code"],
        "forbidden"
    );
    let scoped = |args: &[&str]| {
        cli(args)
            .args(["--server", &address, "--json"])
            .env("PROF_TOKEN", reader["token"].as_str().unwrap())
            .output()
            .unwrap()
    };
    for args in [
        vec!["export", "--project", &project],
        vec!["export", "--project", &project, "--runs-only"],
    ] {
        let o = scoped(&args);
        assert!(o.status.success());
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        let row = &v["data"][0];
        let exported = if row.get("run").is_some() {
            &row["run"]
        } else {
            row
        };
        assert_eq!(exported["args"], json!({}));
        assert_eq!(exported["name"], "example");
        assert!(exported.get("profile").is_none());
        assert!(exported.get("evidence").is_none());
    }
    let o = scoped(&["share", "preview", "--runs", &id, "--metrics", "ms"]);
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["data"]["permission_validated"], false);
    assert_eq!(v["data"]["snapshot"]["runs"][0]["name"], "Run 1");
    let shares_before = invoke(&["share", "list"]);
    let mut failures = Vec::new();
    for extra in [vec!["--include-names"], vec!["--args", "batch"]] {
        let mut args = vec!["share", "preview", "--runs", &id, "--metrics", "ms"];
        args.extend(extra);
        let o = scoped(&args);
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        if o.status.success()
            || v["error"]["message"] != "argument or name preview requires private permission"
        {
            failures.push(format!("{args:?}: {v}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let private = invoke(&[
        "share",
        "preview",
        "--runs",
        &id,
        "--metrics",
        "ms",
        "--args",
        "batch",
        "--include-names",
    ]);
    assert_eq!(private["snapshot"]["runs"][0]["name"], "example");
    assert_eq!(private["snapshot"]["runs"][0]["args"], json!({"batch":2}));
    assert_eq!(private["permission_validated"], false);
    assert_eq!(invoke(&["share", "list"]), shares_before);
    invoke(&["key", "revoke", &reader["id"].to_string()]);
    assert_eq!(
        invoke(&["export", "--project", &project])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let saved = invoke(&["export", "--project", &project]);
    let plain = invoke(&["export", "--project", &project, "--runs-only"]);
    assert_eq!(plain, json!([run]));
    for (i, data) in [
        saved.clone(),
        json!({"runs":saved}),
        json!({"schema":1,"ok":true,"data":saved}),
        plain,
    ]
    .into_iter()
    .enumerate()
    {
        // Run names are unique per project, including across groups.
        let target = invoke(&["project", "create", &format!("target-{i}")])["id"].to_string();
        let dst = invoke(&["group", "create", "copy", "--project", &target])["id"].to_string();
        std::fs::write(&file, data.to_string()).unwrap();
        let arg = file.to_str().unwrap();
        let compare = output(&[
            "compare",
            "--input",
            arg,
            "--x",
            "args.batch",
            "--y",
            "metrics.ms",
            "--json",
        ]);
        assert_eq!(compare["points"].as_array().unwrap().len(), 1);
        if i < 3 {
            assert_eq!(compare["points"][0]["id"], id);
        } else {
            assert!(
                compare["points"][0]["id"]
                    .as_str()
                    .unwrap()
                    .starts_with('R')
            );
        }
        assert_eq!(
            output(&["hotspots", "--input", arg, "--json"])["mode"],
            "spans"
        );
        let copied =
            invoke(&["import", arg, "--project", &target, "--group", &dst])["ids"][0].to_string();
        let loaded = invoke(&["run", "show", &copied]);
        assert_eq!(loaded["run"], run);
        assert_eq!(loaded["group"], "copy");
        assert_eq!(loaded["starred"], false);
        assert_ne!(copied, id);
    }
}

#[test]
fn refuse_error_or_partial_exports() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.json");
    let data = json!([{"name":"demo","args":{"n":1},"metrics":{"value":10}}]);
    for bad in [
        json!({"schema":1,"ok":false,"data":data}),
        json!({"schema":2,"ok":true,"data":data}),
        json!({"schema":1,"ok":true,"data":data,"error":{}}),
        json!({"schema":1,"ok":true,"data":{"runs":data,"next_after":1}}),
        json!({"runs":data,"next_after":1}),
    ] {
        std::fs::write(&path, bad.to_string()).unwrap();
        let arg = path.to_str().unwrap();
        for args in [
            vec![
                "import",
                arg,
                "--dry-run",
                "--server",
                "http://127.0.0.1:1",
                "--project",
                "1",
                "--group",
                "1",
                "--json",
            ],
            vec![
                "compare",
                "--input",
                arg,
                "--x",
                "args.n",
                "--y",
                "metrics.value",
            ],
        ] {
            let result = cli(&args).output().unwrap();
            assert!(!result.status.success());
        }
    }
}
