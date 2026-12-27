use crate::{
    api,
    model::{Batch, ShareRequest},
    store::{self, Store},
};
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use tempfile::TempDir;
use tower::ServiceExt;

fn init() -> (TempDir, Store, String) {
    let parent = tempfile::tempdir().unwrap();
    let directory = parent.path().join("data");
    let db = Store::open(&directory).unwrap();
    let key = directory.join("admin.key");
    #[cfg(unix)]
    assert_eq!(
        std::fs::metadata(&key).unwrap().permissions().mode() & 0o077,
        0
    );
    let token = std::fs::read_to_string(key).unwrap().trim().to_owned();
    (parent, db, token)
}
async fn call(db: &Store, verb: &str, path: &str, key: &str, body: Value, expected: u16) -> Value {
    let mut req = Request::builder()
        .uri(format!("/api/v1/{path}"))
        .method(verb)
        .header("Content-Type", "application/json");
    if !key.is_empty() {
        req = req.header("Authorization", format!("Bearer {key}"))
    }
    let response = api::router(db.clone())
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), expected, "{verb} {path}");
    assert_eq!(response.headers()["cache-control"], "no-store");
    if expected != 200 && expected != 201 {
        return Value::Null;
    }
    serde_json::from_slice(&to_bytes(response.into_body(), 2_000_000).await.unwrap()).unwrap()
}
fn run() -> Value {
    json!({"name":"private-id","args":{"codec":"avif","token":"private-secret","fast":true},"metrics":{"latency_ms":15.25,"internal":99},"context":{"input_id":"private-input"},"status":"succeeded"})
}
fn example() -> Value {
    json!({"project":"private-project","group":"private-group","runs":[run()]})
}
fn share() -> Value {
    json!({"title":"Compare","ttl_hours":1,"run_ids":[1],"metrics":["latency_ms"],"args":["codec"]})
}

#[tokio::test]
async fn only_explicit_fields_survive_restart_and_revocation() {
    let (temp, db, admin) = init();
    call(&db, "GET", "runs", "", Value::Null, 401).await;
    call(&db, "GET", "shares", "wrong", Value::Null, 401).await;
    call(&db, "GET", "shared", &admin, Value::Null, 404).await;
    let mut payload = example();
    payload["runs"][0]["profile"] =
        json!({"gpu_observation":{"status":"retrying","error_count":2,"reason":"timeout"}});
    call(&db, "POST", "runs", &admin, payload, 201).await;
    let created = call(&db, "POST", "shares", &admin, share(), 201).await;
    let token = created["token"].as_str().unwrap();
    assert_eq!(token.len(), 64);
    let id = created["link"]["id"].as_i64().unwrap();
    drop(db);
    let db = Store::open(&temp.path().join("data")).unwrap();
    let result = call(&db, "GET", "shared", token, Value::Null, 200).await;
    assert_eq!(
        result["snapshot"],
        json!({"title":"Compare","schema":1,"runs":[{"name":"Run 1","args":{"codec":"avif"},"metrics":{"latency_ms":15.25}}]})
    );
    for (method, path) in [
        ("GET", "runs"),
        ("POST", "runs"),
        ("POST", "shares"),
        ("GET", "shares"),
        ("DELETE", "shares/1"),
    ] {
        call(&db, method, path, token, Value::Null, 401).await;
    }
    let list = call(&db, "GET", "shares", &admin, Value::Null, 200).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains(token));
    call(
        &db,
        "DELETE",
        &format!("shares/{id}"),
        &admin,
        Value::Null,
        204,
    )
    .await;
    call(&db, "GET", "shared", token, Value::Null, 404).await;
    assert_eq!(
        call(&db, "GET", "shares", &admin, Value::Null, 200).await,
        json!([])
    );
}

#[tokio::test]
async fn expiry_boundary_and_inline_snapshots() {
    let (_dir, db, _) = init();
    db.query(|conn, _| {
        let req: ShareRequest = serde_json::from_value(
            json!({"runs":[run()],"title":"one","ttl_hours":1,"metrics":["internal"]}),
        )
        .unwrap();
        let link = store::create(conn, 100, req)?;
        assert_eq!(link.link.expires_at, 3700);
        let snapshot = store::shared(conn, 3699, &link.token)?.snapshot;
        assert!(snapshot.runs[0].args.is_empty());
        assert_eq!(snapshot.runs[0].name, "Run 1");
        assert!(store::runs(conn)?.is_empty());
        assert!(matches!(
            store::shared(conn, 3700, &link.token),
            Err(store::Error::Missing)
        ));
        assert!(store::links(conn, 3700)?.is_empty());
        Ok(())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn invalid_or_ambiguous_selection_is_rejected() {
    let (_dir, db, key) = init();
    call(&db, "POST", "runs", &key, example(), 201).await;
    let mut other = example();
    other["project"] = json!("other");
    call(&db, "POST", "runs", &key, other, 201).await;
    for (field, value) in [
        ("run_ids", json!([])),
        ("run_ids", json!([1, 1])),
        ("run_ids", json!([1, 2])),
        ("metrics", json!([])),
        ("metrics", json!(["missing"])),
        ("args", json!(["unknown"])),
        ("ttl_hours", json!(0)),
        ("ttl_hours", json!(721)),
        ("runs", json!([run()])),
    ] {
        let mut input = share();
        input[field] = value;
        call(&db, "POST", "shares", &key, input, 400).await;
    }
    let mut bad = share();
    bad["run_ids"] = json!([999]);
    call(&db, "POST", "shares", &key, bad, 404).await;
    for (field, value) in [
        ("args", json!({"x":[1]})),
        ("metrics", json!({"latency":"hello"})),
        ("source", json!("content")),
    ] {
        let mut input = example();
        input["runs"][0][field] = value;
        call(&db, "POST", "runs", &key, input, 422).await;
    }
}

#[tokio::test]
async fn imports_are_atomic_and_support_existing_run_format() {
    let (_dir, db, key) = init();
    let data: Vec<Value> =
        serde_json::from_str(include_str!("../examples/image-batch.json")).unwrap();
    let batch: Batch =
        serde_json::from_value(json!({"runs":data,"project":"images","group":"test"})).unwrap();
    db.query(move |conn, _| {
        assert_eq!(store::insert(conn, batch)?.len(), 15);
        Ok(())
    })
    .await
    .unwrap();
    let duplicate = json!({"project":"images","group":"more","runs":[run(),data[0]]});
    call(&db, "POST", "runs", &key, duplicate, 409).await;
    let runs = call(&db, "GET", "runs", &key, Value::Null, 200).await;
    assert_eq!(runs.as_array().unwrap().len(), 15);
    assert_eq!(runs[0]["run"], data[0]);
    let request = json!({"run_ids":[2,1],"metrics":["elapsed_s"],"args":["workers"],"include_names":true,"title":"batch","ttl_hours":24});
    let res = call(&db, "POST", "shares", &key, request, 201).await;
    let reader = call(
        &db,
        "GET",
        "shared",
        res["token"].as_str().unwrap(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(reader["snapshot"]["runs"][0]["name"], data[1]["name"]);
    assert_eq!(reader["snapshot"]["runs"][1]["name"], data[0]["name"]);
}

#[tokio::test]
async fn number_boundaries_and_body_limit() {
    let (_dir, db, key) = init();
    for (field, n) in [
        ("args", 9_007_199_254_740_993_i64),
        ("metrics", -9_007_199_254_740_992),
    ] {
        let mut bad = example();
        bad["runs"][0][field]["large"] = json!(n);
        call(&db, "POST", "runs", &key, bad, 400).await;
    }
    let mut big = example();
    big["runs"][0]["name"] = json!("x".repeat(16_777_217));
    call(&db, "POST", "runs", &key, big, 413).await;
    let mut ok = example();
    ok["runs"][0]["args"] = json!({"job":"9007199254740993","big":9007199254740991_i64});
    call(&db, "POST", "runs", &key, ok.clone(), 201).await;
    let mut input = share();
    input["args"] = json!(["job", "big"]);
    let created = call(&db, "POST", "shares", &key, input, 201).await;
    let result = call(
        &db,
        "GET",
        "shared",
        created["token"].as_str().unwrap(),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(result["snapshot"]["runs"][0]["args"], ok["runs"][0]["args"]);
}

#[cfg(unix)]
#[test]
fn refuse_exposed_storage_and_key() {
    let (temp, _, _) = init();
    let dir = temp.path().join("data");
    let key = dir.join("admin.key");
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(Store::open(&dir).is_err());
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Store::open(&dir).is_err());
}

async fn v2(
    db: &Store,
    method: &str,
    path: &str,
    key: &str,
    body: Value,
    request_id: Option<&str>,
    status: u16,
) -> Value {
    let mut req = Request::builder()
        .method(method)
        .uri(format!("/api/v2/{path}"))
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {key}"));
    if let Some(id) = request_id {
        req = req.header("Idempotency-Key", id);
    }
    let res = api::router(db.clone())
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let actual = res.status().as_u16();
    let bytes = to_bytes(res.into_body(), 20_000_000).await.unwrap();
    assert_eq!(
        actual,
        status,
        "{method} {path}: {}",
        String::from_utf8_lossy(&bytes)
    );
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    }
}
async fn setup_v2(db: &Store, key: &str) -> (i64, i64) {
    let p = v2(
        db,
        "POST",
        "projects",
        key,
        json!({"name":"project"}),
        None,
        201,
    )
    .await["id"]
        .as_i64()
        .unwrap();
    let g = v2(
        db,
        "POST",
        &format!("projects/{p}/groups"),
        key,
        json!({"name":"group"}),
        None,
        201,
    )
    .await["id"]
        .as_i64()
        .unwrap();
    (p, g)
}

#[tokio::test]
async fn v2_private_fields_permissions_and_shares() {
    let (_temp, db, admin) = init();
    let (p, g) = setup_v2(&db, &admin).await;
    let mut data = run();
    data["profile"] = json!({"sources":{"a.py":"private source"}});
    data["evidence"] = json!({"secret":"private evidence"});
    v2(
        &db,
        "POST",
        "runs",
        &admin,
        json!({"project_id":p,"group_id":g,"runs":[data]}),
        None,
        201,
    )
    .await;
    let key = v2(
        &db,
        "POST",
        "keys",
        &admin,
        json!({"name":"reader","project_id":p,"scopes":["read","share"]}),
        None,
        201,
    )
    .await;
    let token = key["token"].as_str().unwrap();
    let view = v2(&db, "GET", "runs/1", token, Value::Null, None, 200).await;
    assert_eq!(view["run"]["args"], json!({}));
    for field in ["context", "profile", "evidence"] {
        assert!(view["run"].get(field).is_none());
    }
    let private = v2(&db, "GET", "runs/1", &admin, Value::Null, None, 200).await;
    assert_eq!(private["run"], data);
    v2(
        &db,
        "POST",
        "projects",
        token,
        json!({"name":"forbidden"}),
        None,
        403,
    )
    .await;
    v2(
        &db,
        "PATCH",
        "runs/1",
        token,
        json!({"starred":true}),
        None,
        403,
    )
    .await;
    call(&db, "GET", "runs", token, Value::Null, 401).await;
    v2(
        &db,
        "GET",
        "projects/999/groups",
        token,
        Value::Null,
        None,
        404,
    )
    .await;
    v2(&db, "POST", "shares", token, share(), None, 403).await;
    let mut s = share();
    s["args"] = json!([]);
    let created = v2(&db, "POST", "shares", token, s, None, 201).await;
    let public = call(
        &db,
        "GET",
        "shared",
        created["token"].as_str().unwrap(),
        Value::Null,
        200,
    )
    .await;
    for word in ["private", "profile", "evidence", "context", "sources"] {
        assert!(!public.to_string().contains(word));
    }
    v2(
        &db,
        "DELETE",
        &format!("keys/{}", key["id"]),
        &admin,
        Value::Null,
        None,
        204,
    )
    .await;
    v2(&db, "GET", "runs/1", token, Value::Null, None, 401).await;
}

#[tokio::test]
async fn v2_idempotency_atomicity_and_mutation() {
    let (_temp, db, admin) = init();
    let (p, g) = setup_v2(&db, &admin).await;
    let body = json!({"project_id":p,"group_id":g,"runs":[run()]});
    let first = v2(
        &db,
        "POST",
        "runs",
        &admin,
        body.clone(),
        Some("import-1"),
        201,
    )
    .await;
    assert_eq!(
        first,
        v2(
            &db,
            "POST",
            "runs",
            &admin,
            body.clone(),
            Some("import-1"),
            201
        )
        .await
    );
    let mut different = body.clone();
    different["runs"][0]["name"] = json!("different");
    v2(
        &db,
        "POST",
        "runs",
        &admin,
        different.clone(),
        Some("import-1"),
        409,
    )
    .await;
    different["runs"].as_array_mut().unwrap().push(run());
    v2(&db, "POST", "runs", &admin, different, None, 409).await;
    assert_eq!(
        v2(&db, "GET", "runs", &admin, Value::Null, None, 200)
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let moved = v2(
        &db,
        "PATCH",
        "runs/1",
        &admin,
        json!({"name":"renamed","starred":true}),
        Some("rename-1"),
        200,
    )
    .await;
    assert_eq!(moved["run"]["name"], "renamed");
    assert_eq!(moved["starred"], true);
    v2(
        &db,
        "PATCH",
        &format!("projects/{p}"),
        &admin,
        json!({"name":"new-project"}),
        None,
        200,
    )
    .await;
    v2(
        &db,
        "PATCH",
        &format!("groups/{g}"),
        &admin,
        json!({"name":"new-group"}),
        None,
        200,
    )
    .await;
    let legacy = call(&db, "GET", "runs", &admin, Value::Null, 200).await;
    assert_eq!(legacy[0]["project"], "new-project");
    assert_eq!(legacy[0]["group"], "new-group");
    v2(
        &db,
        "DELETE",
        &format!("groups/{g}"),
        &admin,
        Value::Null,
        None,
        409,
    )
    .await;
    let key_body = json!({"name":"private reader","project_id":p,"scopes":["read","private"]});
    let key = v2(
        &db,
        "POST",
        "keys",
        &admin,
        key_body.clone(),
        Some("key-1"),
        201,
    )
    .await;
    let replay = v2(&db, "POST", "keys", &admin, key_body, Some("key-1"), 409).await;
    assert_eq!(replay["error"], "secret_already_issued");
    assert!(
        !v2(&db, "GET", "keys", &admin, Value::Null, None, 200)
            .await
            .to_string()
            .contains(key["token"].as_str().unwrap())
    );
    assert!(
        v2(
            &db,
            "GET",
            "runs/1",
            key["token"].as_str().unwrap(),
            Value::Null,
            None,
            200
        )
        .await["run"]["context"]
            .is_object()
    );
    v2(
        &db,
        "PATCH",
        &format!("projects/{p}"),
        &admin,
        json!({"archived":true}),
        None,
        200,
    )
    .await;
    v2(&db, "POST", "runs", &admin, body, None, 400).await;
}

#[tokio::test]
async fn v2_cross_project_and_secret_replays() {
    let (_temp, db, admin) = init();
    let (p, g) = setup_v2(&db, &admin).await;
    v2(
        &db,
        "POST",
        "runs",
        &admin,
        json!({"project_id":p,"group_id":g,"runs":[run()]}),
        None,
        201,
    )
    .await;
    let p2 = v2(
        &db,
        "POST",
        "projects",
        &admin,
        json!({"name":"second"}),
        None,
        201,
    )
    .await["id"]
        .as_i64()
        .unwrap();
    let g2 = v2(
        &db,
        "POST",
        &format!("projects/{p2}/groups"),
        &admin,
        json!({"name":"second"}),
        None,
        201,
    )
    .await["id"]
        .as_i64()
        .unwrap();
    v2(
        &db,
        "POST",
        "runs",
        &admin,
        json!({"project_id":p2,"group_id":g2,"runs":[run()]}),
        None,
        201,
    )
    .await;
    let key = v2(
        &db,
        "POST",
        "keys",
        &admin,
        json!({"name":"writer","project_id":p,"scopes":["read","write","share"]}),
        None,
        201,
    )
    .await;
    let token = key["token"].as_str().unwrap();
    v2(&db, "GET", "runs/2", token, Value::Null, None, 404).await;
    v2(
        &db,
        "PATCH",
        "runs/2",
        token,
        json!({"name":"bad"}),
        None,
        404,
    )
    .await;
    v2(
        &db,
        "PATCH",
        "runs/1",
        token,
        json!({"group_id":g2}),
        None,
        404,
    )
    .await;
    assert_eq!(
        v2(&db, "GET", "runs", token, Value::Null, None, 200)
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let s = v2(&db, "POST", "shares", &admin, share(), Some("share-1"), 201).await;
    assert_eq!(
        v2(&db, "POST", "shares", &admin, share(), Some("share-1"), 409).await["error"],
        "secret_already_issued"
    );
    let sid = s["link"]["id"].as_i64().unwrap();
    v2(
        &db,
        "DELETE",
        &format!("shares/{sid}"),
        token,
        Value::Null,
        None,
        204,
    )
    .await;
    call(
        &db,
        "GET",
        "shared",
        s["token"].as_str().unwrap(),
        Value::Null,
        404,
    )
    .await;
}

#[tokio::test]
async fn migration_preserves_v1_and_blocks_live_store() {
    let (temp, db, admin) = init();
    assert!(Store::migrate(&temp.path().join("data")).is_err());
    call(&db, "POST", "runs", &admin, example(), 201).await;
    let link = call(&db, "POST", "shares", &admin, share(), 201).await;
    let prior = call(&db, "GET", "runs", &admin, Value::Null, 200).await;
    drop(db);
    let path = temp.path().join("data");
    let conn = rusqlite::Connection::open(path.join("workspace.sqlite")).unwrap();
    conn.execute_batch("DROP TABLE requests;DROP TABLE share_projects;DROP TABLE api_keys;DROP TABLE run_meta;DROP TABLE groups;DROP TABLE projects;PRAGMA user_version=0;").unwrap();
    drop(conn);
    assert!(Store::open(&path).is_err());
    Store::migrate(&path).unwrap();
    assert!(path.join("workspace.v1-backup.sqlite").exists());
    let db = Store::open(&path).unwrap();
    assert_eq!(
        prior,
        call(&db, "GET", "runs", &admin, Value::Null, 200).await
    );
    call(
        &db,
        "GET",
        "shared",
        link["token"].as_str().unwrap(),
        Value::Null,
        200,
    )
    .await;
    let projects = v2(&db, "GET", "projects", &admin, Value::Null, None, 200).await;
    assert_eq!(projects[0]["name"], "private-project");
    let upgraded = v2(&db, "GET", "runs/1", &admin, Value::Null, None, 200).await;
    assert_eq!(upgraded["run"], prior[0]["run"]);
}

#[tokio::test]
async fn v1_accepts_profiles_above_one_megabyte_within_model_limit() {
    let (_dir, db, key) = init();
    let mut record = run();
    record["profile"] = json!({"sources":{"main.rs":"x".repeat(1_200_000)}});
    call(
        &db,
        "POST",
        "runs",
        &key,
        json!({"project":"large","group":"batch","runs":[record]}),
        201,
    )
    .await;
    let stored = db.query(|conn, _| store::runs(conn)).await.unwrap();
    assert_eq!(
        stored[0].run.profile.as_ref().unwrap()["sources"]["main.rs"]
            .as_str()
            .unwrap()
            .len(),
        1_200_000
    );
    let mut too_big = run();
    too_big["profile"] = json!({"sources":{"main.rs":"x".repeat(4_194_304)}});
    call(
        &db,
        "POST",
        "runs",
        &key,
        json!({"project":"large","group":"batch","runs":[too_big]}),
        400,
    )
    .await;
    assert_eq!(
        db.query(|conn, _| store::runs(conn)).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn explicit_profile_budget_allows_large_runs_but_keeps_evidence_bounded() {
    let (_dir, db, key) = init();
    let request = |body: Value, path: &str| {
        Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {key}"))
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let run = json!({"name":"large","args":{},"metrics":{"time":1},
        "profile":{"source":"a".repeat(5*1024*1024)}});
    let batch = json!({"project":"large","group":"batch","runs":[run]});
    let default = api::router(db.clone())
        .oneshot(request(batch.clone(), "/api/v1/runs"))
        .await
        .unwrap();
    assert_eq!(default.status(), 400);
    let app = api::router_with_limit(db.clone(), api::ProfileLimit(8 * 1024 * 1024));
    let accepted = app
        .clone()
        .oneshot(request(batch.clone(), "/api/v1/runs"))
        .await
        .unwrap();
    assert_eq!(accepted.status(), 201);
    let mut evidence = batch;
    evidence["runs"][0]["evidence"] = evidence["runs"][0]["profile"].clone();
    let rejected = app
        .oneshot(request(evidence, "/api/v1/runs"))
        .await
        .unwrap();
    assert_eq!(rejected.status(), 400);
}

#[tokio::test]
async fn v2_summary_index_survives_reopen_and_payload_updates() {
    let (temp, db, admin) = init();
    let (p, g) = setup_v2(&db, &admin).await;
    let mut original = run();
    original["profile"] = json!({"sources":{"large.py":"x".repeat(1_048_576)},"qa":{}});
    v2(
        &db,
        "POST",
        "runs",
        &admin,
        json!({"project_id":p,"group_id":g,"runs":[original.clone()]}),
        None,
        201,
    )
    .await;
    let conn = rusqlite::Connection::open(temp.path().join("data/workspace.sqlite")).unwrap();
    let mut explain = conn
        .prepare(&format!("EXPLAIN {}", crate::v2::RUN_SUMMARY_QUERY))
        .unwrap();
    let ops: Vec<(String, i64, i64, Option<String>)> = explain
        .query_map(
            rusqlite::params![None::<i64>, p, None::<i64>, 0, true, 2],
            |r| Ok((r.get(1)?, r.get(2)?, r.get(3)?, r.get(5)?)),
        )
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        !ops.iter().any(|(op, _, _, detail)| op == "Function"
            && detail.as_ref().is_some_and(|v| v.starts_with("json_"))),
        "summary must read stored expressions"
    );
    let root: i64 = conn
        .query_row(
            "SELECT rootpage FROM sqlite_master WHERE name='runs'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for (_, cursor, _, _) in ops
        .iter()
        .filter(|(op, _, page, _)| op == "OpenRead" && *page == root)
    {
        assert!(
            !ops.iter()
                .any(|(op, source, _, _)| op == "Column" && source == cursor),
            "summary must not read the payload table"
        );
    }
    let before: String = conn
        .query_row("SELECT payload FROM runs WHERE id=1", [], |r| r.get(0))
        .unwrap();
    drop(explain);
    conn.execute_batch("DROP INDEX runs_summary").unwrap();
    drop(conn);
    drop(db);
    let db = Store::open(&temp.path().join("data")).unwrap();
    let conn = rusqlite::Connection::open(temp.path().join("data/workspace.sqlite")).unwrap();
    let after: String = conn
        .query_row("SELECT payload FROM runs WHERE id=1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before, after);
    v2(
        &db,
        "PATCH",
        "runs/1",
        &admin,
        json!({"name":"renamed","starred":true}),
        None,
        200,
    )
    .await;
    let page = v2(
        &db,
        "GET",
        "runs?page_size=1",
        &admin,
        Value::Null,
        None,
        200,
    )
    .await;
    assert_eq!(page["runs"][0]["run"]["name"], "renamed");
    assert_eq!(page["runs"][0]["run"]["metrics"], original["metrics"]);
    assert_eq!(page["runs"][0]["run"]["args"], original["args"]);
    assert_eq!(page["runs"][0]["starred"], true);
    assert_eq!(page["runs"][0]["has_qa"], true);
    let full = v2(&db, "GET", "runs/1", &admin, Value::Null, None, 200).await;
    assert_eq!(full["run"]["profile"], original["profile"]);
}

#[tokio::test]
async fn v2_summary_pages_preserve_permissions_and_full_records() {
    let (_temp, db, admin) = init();
    let (p, g) = setup_v2(&db, &admin).await;
    let other = v2(
        &db,
        "POST",
        "projects",
        &admin,
        json!({"name":"other"}),
        None,
        201,
    )
    .await["id"]
        .as_i64()
        .unwrap();
    let other_group = v2(
        &db,
        "POST",
        &format!("projects/{other}/groups"),
        &admin,
        json!({"name":"other"}),
        None,
        201,
    )
    .await["id"]
        .as_i64()
        .unwrap();
    let second_group = v2(
        &db,
        "POST",
        &format!("projects/{p}/groups"),
        &admin,
        json!({"name":"second"}),
        None,
        201,
    )
    .await["id"]
        .as_i64()
        .unwrap();
    let mut original = run();
    original["profile"] = json!({"sources":{"a.py":"private source"},"qa":{"examples":[]}});
    original["evidence"] = json!({"secret":"private evidence"});
    for (i, project, group) in [
        (1, p, g),
        (2, other, other_group),
        (3, p, second_group),
        (4, p, g),
    ] {
        let mut row = original.clone();
        row["name"] = json!(format!("run-{i}"));
        if i == 3 {
            row.as_object_mut().unwrap().remove("status");
        }
        v2(
            &db,
            "POST",
            "runs",
            &admin,
            json!({"project_id":project,"group_id":group,"runs":[row]}),
            None,
            201,
        )
        .await;
    }
    let first = v2(
        &db,
        "GET",
        &format!("runs?project_id={p}&page_size=2"),
        &admin,
        Value::Null,
        None,
        200,
    )
    .await;
    assert_eq!(first["total"], 3);
    assert_eq!(first["next_after"], 3);
    assert_eq!(
        first["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![1, 3]
    );
    assert_eq!(first["runs"][0]["run"]["args"], original["args"]);
    assert_eq!(first["runs"][0]["has_qa"], true);
    for field in ["profile", "evidence", "context"] {
        assert!(first["runs"][0]["run"].get(field).is_none());
    }
    let last = v2(
        &db,
        "GET",
        &format!("runs?project_id={p}&page_size=2&after=3"),
        &admin,
        Value::Null,
        None,
        200,
    )
    .await;
    assert_eq!(last["total"], 3);
    assert_eq!(last["runs"].as_array().unwrap().len(), 1);
    assert_eq!(last["runs"][0]["id"], 4);
    assert!(last["next_after"].is_null());
    let empty = v2(
        &db,
        "GET",
        &format!("runs?project_id={p}&page_size=2&after=4"),
        &admin,
        Value::Null,
        None,
        200,
    )
    .await;
    assert_eq!(empty["runs"], json!([]));
    assert_eq!(empty["total"], 3);
    assert!(empty["next_after"].is_null());
    let grouped = v2(
        &db,
        "GET",
        &format!("runs?group_id={g}&page_size=1"),
        &admin,
        Value::Null,
        None,
        200,
    )
    .await;
    assert_eq!(grouped["total"], 2);
    assert_eq!(grouped["next_after"], 1);
    let full = v2(
        &db,
        "GET",
        &format!("runs?project_id={p}"),
        &admin,
        Value::Null,
        None,
        200,
    )
    .await;
    assert_eq!(full.as_array().unwrap().len(), 3);
    assert_eq!(full[0]["run"]["profile"], original["profile"]);
    assert_eq!(full[0]["run"]["evidence"], original["evidence"]);
    for mask in 1..16 {
        let scopes: Vec<_> = ["read", "write", "share", "private"]
            .into_iter()
            .enumerate()
            .filter_map(|(bit, scope)| {
                if mask & (1 << bit) != 0 {
                    Some(scope)
                } else {
                    None
                }
            })
            .collect();
        let key = v2(
            &db,
            "POST",
            "keys",
            &admin,
            json!({"name":format!("key-{mask}"),"project_id":p,"scopes":scopes}),
            None,
            201,
        )
        .await;
        let token = key["token"].as_str().unwrap();
        let can_read = scopes.contains(&"read");
        let page = v2(
            &db,
            "GET",
            "runs?page_size=100",
            token,
            Value::Null,
            None,
            if can_read { 200 } else { 403 },
        )
        .await;
        if can_read {
            assert_eq!(page["total"], 3);
            assert_eq!(page["runs"].as_array().unwrap().len(), 3);
            let full = v2(&db, "GET", "runs", token, Value::Null, None, 200).await;
            assert_eq!(full.as_array().unwrap().len(), 3);
            for row in full.as_array().unwrap() {
                let detail = v2(
                    &db,
                    "GET",
                    &format!("runs/{}", row["id"]),
                    token,
                    Value::Null,
                    None,
                    200,
                )
                .await;
                assert_eq!(*row, detail);
                let rid = row["id"].as_i64().unwrap();
                let mut expected_run = if scopes.contains(&"private") {
                    original.clone()
                } else {
                    json!({
                        "name": "",
                        "args": {},
                        "metrics": original["metrics"],
                        "status": "succeeded",
                    })
                };
                expected_run["name"] = json!(format!("run-{rid}"));
                if rid == 3 {
                    expected_run.as_object_mut().unwrap().remove("status");
                }
                assert_eq!(
                    *row,
                    json!({
                        "id": rid,
                        "project_id": p,
                        "group_id": if rid == 3 { second_group } else { g },
                        "project": "project",
                        "group": if rid == 3 { "second" } else { "group" },
                        "starred": false,
                        "run": expected_run,
                    }),
                    "full record for scope mask {mask}"
                );
                if !scopes.contains(&"private") {
                    assert_eq!(row["run"]["args"], json!({}));
                    for field in ["profile", "evidence", "context"] {
                        assert!(row["run"].get(field).is_none());
                    }
                }
            }
            for row in page["runs"].as_array().unwrap() {
                let rid = row["id"].as_i64().unwrap();
                let mut expected_run = json!({
                    "name":format!("run-{rid}"),
                    "args":if scopes.contains(&"private") {original["args"].clone()} else {json!({})},
                    "metrics":original["metrics"]
                });
                if rid != 3 {
                    expected_run["status"] = json!("succeeded");
                }
                assert_eq!(
                    *row,
                    json!({
                        "id": rid,
                        "project_id": p,
                        "group_id": if rid == 3 { second_group } else { g },
                        "project": "project",
                        "group": if rid == 3 { "second" } else { "group" },
                        "starred": false,
                        "has_qa": scopes.contains(&"private"),
                        "run": expected_run,
                    }),
                    "summary record for scope mask {mask}"
                );
                for field in ["profile", "evidence", "context"] {
                    assert!(row["run"].get(field).is_none());
                }
                assert_eq!(
                    row["run"]["args"],
                    if scopes.contains(&"private") {
                        original["args"].clone()
                    } else {
                        json!({})
                    }
                );
            }
            for query in [
                format!("runs?project_id={other}&page_size=1"),
                format!("runs?group_id={other_group}&page_size=1"),
            ] {
                v2(&db, "GET", &query, token, Value::Null, None, 404).await;
            }
        } else {
            for path in ["runs", "runs/1", "runs?unknown=1"] {
                v2(&db, "GET", path, token, Value::Null, None, 403).await;
            }
        }
    }
    for query in [
        "runs?unknown=1",
        "runs?project_id=1&project_id=1",
        "runs?group_id=1&group_id=1",
        "runs?project_id",
        "runs?page_size=0",
        "runs?page_size=101",
        "runs?page_size=no",
        "runs?page_size=1&page_size=2",
        "runs?after=1",
        "runs?page_size=1&after=0",
        "runs?page_size=1&after=-1",
        "runs?page_size=1&after=1&after=2",
    ] {
        v2(&db, "GET", query, &admin, Value::Null, None, 400).await;
    }
    v2(
        &db,
        "GET",
        &format!("runs?project_id={p}&group_id={other_group}&page_size=1"),
        &admin,
        Value::Null,
        None,
        400,
    )
    .await;
}

#[tokio::test]
async fn v2_project_delete_cleans_only_its_revoked_keys() {
    let (_temp, db, admin) = init();
    let request = async |method, path: &str, body, status| {
        v2(
            &db,
            method,
            path,
            &admin,
            body,
            Some("project-lifecycle"),
            status,
        )
        .await
    };
    let mut projects = Vec::new();
    let mut keys = Vec::new();
    for name in ["delete", "keep"] {
        let p = v2(
            &db,
            "POST",
            "projects",
            &admin,
            json!({"name":name}),
            None,
            201,
        )
        .await["id"]
            .as_i64()
            .unwrap();
        projects.push(p);
        for name in ["revoked", "active"] {
            let key = v2(
                &db,
                "POST",
                "keys",
                &admin,
                json!({"name":name,"project_id":p,"scopes":["read","write"]}),
                None,
                201,
            )
            .await;
            if name == "revoked" {
                request("DELETE", &format!("keys/{}", key["id"]), Value::Null, 204).await;
            }
            keys.push(key);
        }
    }
    let path = format!("projects/{}", projects[0]);
    for key in [&keys[1], &keys[3]] {
        v2(
            &db,
            "DELETE",
            &path,
            key["token"].as_str().unwrap(),
            Value::Null,
            None,
            403,
        )
        .await;
    }
    request("DELETE", &path, Value::Null, 409).await;
    let rows = db
        .query(|conn, _| {
            Ok(conn.query_row("SELECT COUNT(*) FROM api_keys", [], |r| r.get::<_, i64>(0))?)
        })
        .await
        .unwrap();
    assert_eq!(rows, 4, "failed deletion must restore revoked metadata");
    request(
        "DELETE",
        &format!("keys/{}", keys[1]["id"]),
        Value::Null,
        204,
    )
    .await;
    for _ in 0..2 {
        request("DELETE", &path, Value::Null, 204).await;
    }
    v2(&db, "DELETE", &path, &admin, Value::Null, None, 404).await;
    let remaining = db
        .query(|conn, _| {
            let mut stmt =
                conn.prepare("SELECT id,project_id,revoked FROM api_keys ORDER BY id")?;
            Ok(stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap();
    assert_eq!(
        remaining,
        vec![
            (keys[2]["id"].as_i64().unwrap(), projects[1], 1),
            (keys[3]["id"].as_i64().unwrap(), projects[1], 0)
        ]
    );
    for (i, key) in keys.iter().enumerate() {
        v2(
            &db,
            "GET",
            "projects",
            key["token"].as_str().unwrap(),
            Value::Null,
            None,
            if i == 3 { 200 } else { 401 },
        )
        .await;
    }
}

#[tokio::test]
async fn v2_project_delete_rolls_back_revoked_keys_for_each_reference() {
    for blocker in ["group", "run", "share"] {
        let (_temp, db, admin) = init();
        let request = async |method, path: &str, body, status| {
            v2(&db, method, path, &admin, body, None, status).await
        };
        let (p, g) = setup_v2(&db, &admin).await;
        if blocker != "group" {
            request(
                "POST",
                "runs",
                json!({"project_id":p,"group_id":g,"runs":[run()]}),
                201,
            )
            .await;
        }
        let mut shared = None;
        if blocker == "share" {
            shared = Some(request("POST", "shares", share(), 201).await);
            // Isolate the share reference from the group and run deletion blockers.
            db.query(|conn, _| {
                conn.execute_batch("DELETE FROM run_meta; DELETE FROM runs; DELETE FROM groups;")?;
                Ok(())
            })
            .await
            .unwrap();
        }
        let key = request(
            "POST",
            "keys",
            json!({"name":"revoked","project_id":p,"scopes":["read"]}),
            201,
        )
        .await;
        request("DELETE", &format!("keys/{}", key["id"]), Value::Null, 204).await;
        request("DELETE", &format!("projects/{p}"), Value::Null, 409).await;
        let rows = db
            .query(|conn, _| {
                Ok(
                    conn.query_row("SELECT COUNT(*) FROM api_keys WHERE revoked=1", [], |r| {
                        r.get::<_, i64>(0)
                    })?,
                )
            })
            .await
            .unwrap();
        assert_eq!(
            rows, 1,
            "{blocker}-blocked deletion must restore revoked metadata"
        );
        let groups = request("GET", &format!("projects/{p}/groups"), Value::Null, 200).await;
        assert_eq!(
            groups.as_array().unwrap().len(),
            usize::from(blocker != "share")
        );
        let runs = request("GET", "runs", Value::Null, 200).await;
        assert_eq!(
            runs.as_array().unwrap().len(),
            usize::from(blocker == "run")
        );
        if let Some(shared) = shared {
            call(
                &db,
                "GET",
                "shared",
                shared["token"].as_str().unwrap(),
                Value::Null,
                200,
            )
            .await;
        }
    }
}

#[tokio::test]
async fn v2_get_reads_committed_state_while_writer_is_active() {
    let (temp, db, admin) = init();
    let (pid, _) = setup_v2(&db, &admin).await;
    let reader = v2(
        &db,
        "POST",
        "keys",
        &admin,
        json!({"name":"reader","project_id":pid,"scopes":["read"]}),
        None,
        201,
    )
    .await;
    let mut writer = rusqlite::Connection::open(temp.path().join("data/workspace.sqlite")).unwrap();
    let tx = writer
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    tx.execute("UPDATE projects SET name='uncommitted' WHERE id=?1", [pid])
        .unwrap();
    let project = v2(
        &db,
        "GET",
        "projects",
        reader["token"].as_str().unwrap(),
        Value::Null,
        Some("read-with-writer"),
        200,
    )
    .await;
    assert_eq!(project[0]["name"], "project");
    tx.rollback().unwrap();
    let requests = db
        .query(|conn, _| {
            Ok(conn.query_row("SELECT count(*) FROM requests", [], |row| {
                row.get::<_, i64>(0)
            })?)
        })
        .await
        .unwrap();
    assert_eq!(requests, 0);
}

#[tokio::test]
async fn v2_run_patch_preserves_write_scope_and_private_payload() {
    let (_temp, db, admin) = init();
    let (pid, gid) = setup_v2(&db, &admin).await;
    let mut original = run();
    original["profile"] = json!({"qa":{"note":"private"}});
    v2(
        &db,
        "POST",
        "runs",
        &admin,
        json!({"project_id":pid,"group_id":gid,"runs":[original.clone()]}),
        None,
        201,
    )
    .await;
    let writer = v2(
        &db,
        "POST",
        "keys",
        &admin,
        json!({"name":"writer","project_id":pid,"scopes":["write"]}),
        None,
        201,
    )
    .await;
    let token = writer["token"].as_str().unwrap();
    let patched = v2(
        &db,
        "PATCH",
        "runs/1",
        token,
        json!({"starred":true}),
        Some("star"),
        200,
    )
    .await;
    assert_eq!(patched["starred"], true);
    assert_eq!(patched["run"]["args"], json!({}));
    assert!(patched["run"].get("profile").is_none());
    assert!(patched["run"].get("context").is_none());
    let stored = v2(&db, "GET", "runs/1", &admin, Value::Null, None, 200).await;
    assert_eq!(stored["run"], original);
    assert_eq!(
        patched,
        v2(
            &db,
            "PATCH",
            "runs/1",
            token,
            json!({"starred":true}),
            Some("star"),
            200
        )
        .await
    );
    v2(&db, "PATCH", "runs/999", token, json!({}), None, 404).await;
    let reader = v2(
        &db,
        "POST",
        "keys",
        &admin,
        json!({"name":"reader","project_id":pid,"scopes":["read"]}),
        None,
        201,
    )
    .await;
    v2(
        &db,
        "PATCH",
        "runs/999",
        reader["token"].as_str().unwrap(),
        json!({}),
        None,
        403,
    )
    .await;
}
