use crate::{
    model::{Run, ShareRequest, text},
    store::{Error, Store, digest, random_key},
};
use axum::{
    Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

// Force the covering expressions instead of rowid lookups that parse full payloads.
pub(crate) const RUN_SUMMARY_QUERY: &str =
    "SELECT r.id,m.project_id,m.group_id,p.name,g.name,m.starred,r.name,
     CASE WHEN ?5 THEN json_extract(r.payload,'$.args') ELSE '{}' END,
     json_extract(r.payload,'$.metrics'),json_extract(r.payload,'$.status'),
     CASE WHEN ?5 THEN json_type(r.payload,'$.profile.qa')='object' ELSE 0 END
     FROM run_meta m JOIN runs r INDEXED BY runs_summary ON r.id=m.run_id
     JOIN projects p ON p.id=m.project_id JOIN groups g ON g.id=m.group_id
     WHERE (?1 IS NULL OR m.project_id=?1) AND (?2 IS NULL OR m.project_id=?2)
     AND (?3 IS NULL OR m.group_id=?3) AND m.run_id>?4 ORDER BY m.run_id LIMIT ?6";

const NON_PRIVATE_RUN_PAYLOAD: &str =
    "json_set(json_remove(payload,'$.context','$.profile','$.evidence'),'$.args',json('{}'))";

struct RunMetadata {
    id: i64,
    project_id: i64,
    group_id: i64,
    project: String,
    group: String,
    starred: bool,
}

impl RunMetadata {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            project_id: row.get(1)?,
            group_id: row.get(2)?,
            project: row.get(3)?,
            group: row.get(4)?,
            starred: row.get(5)?,
        })
    }

    fn into_json(self, run: Value) -> Value {
        json!({
            "id": self.id,
            "project_id": self.project_id,
            "group_id": self.group_id,
            "project": self.project,
            "group": self.group,
            "starred": self.starred,
            "run": run,
        })
    }
}

struct RunSummary {
    metadata: RunMetadata,
    name: String,
    args: String,
    metrics: String,
    status: Option<String>,
    has_qa: bool,
}

impl RunSummary {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            metadata: RunMetadata::from_row(row)?,
            name: row.get(6)?,
            args: row.get(7)?,
            metrics: row.get(8)?,
            status: row.get(9)?,
            has_qa: row.get::<_, Option<bool>>(10)?.unwrap_or(false),
        })
    }

    fn into_json(self) -> Result<Value, Error> {
        let mut run = json!({
            "name": self.name,
            "args": serde_json::from_str::<Value>(&self.args)?,
            "metrics": serde_json::from_str::<Value>(&self.metrics)?,
        });
        if let Some(status) = self.status {
            run["status"] = json!(status);
        }
        let mut output = self.metadata.into_json(run);
        output["has_qa"] = json!(self.has_qa);
        Ok(output)
    }
}

#[derive(Default)]
struct RunListQuery {
    project_id: Option<i64>,
    group_id: Option<i64>,
    page_size: Option<i64>,
    after: Option<i64>,
}

impl RunListQuery {
    fn parse(query: &str) -> Result<Self, Error> {
        let mut parsed = Self::default();
        for pair in query.split('&').filter(|s| !s.is_empty()) {
            let (key, value) = pair.split_once('=').ok_or(Error::Invalid)?;
            match key {
                "project_id" if parsed.project_id.is_none() => {
                    parsed.project_id = Some(id(value)?);
                }
                "group_id" if parsed.group_id.is_none() => {
                    parsed.group_id = Some(id(value)?);
                }
                "page_size" if parsed.page_size.is_none() => {
                    let size = id(value)?;
                    if size > 100 {
                        return Err(Error::Invalid);
                    }
                    parsed.page_size = Some(size);
                }
                "after" if parsed.after.is_none() => parsed.after = Some(id(value)?),
                _ => return Err(Error::Invalid),
            }
        }
        if parsed.after.is_some() && parsed.page_size.is_none() {
            return Err(Error::Invalid);
        }
        Ok(parsed)
    }
}

#[derive(Clone)]
struct Principal {
    id: String,
    project: Option<i64>,
    scopes: BTreeSet<String>,
}
impl Principal {
    fn admin(&self) -> bool {
        self.project.is_none()
    }
    fn can(&self, scope: &str) -> bool {
        self.admin() || self.scopes.contains(scope)
    }
    fn require(&self, scope: &str) -> Result<(), Error> {
        if self.can(scope) {
            Ok(())
        } else {
            Err(Error::Forbidden)
        }
    }
    fn workspace(&self) -> Result<(), Error> {
        if self.admin() {
            Ok(())
        } else {
            Err(Error::Forbidden)
        }
    }
    fn project(&self, db: &Connection, id: i64, write: bool) -> Result<(), Error> {
        if self.project.is_some_and(|p| p != id) {
            return Err(Error::Missing);
        }
        let archived: bool = db
            .query_row("SELECT archived FROM projects WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or(Error::Missing)?;
        if write && archived {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}
fn principal(db: &Connection, admin: bool, token: &str) -> Result<Principal, Error> {
    if admin {
        return Ok(Principal {
            id: "admin".into(),
            project: None,
            scopes: BTreeSet::new(),
        });
    }
    let (id, project, scopes): (i64, i64, String) = db
        .query_row(
            "SELECT id,project_id,scopes FROM api_keys WHERE key_hash=?1 AND revoked=0",
            [digest(token)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Error::Unauthorized)?;
    Ok(Principal {
        id: format!("key:{id}"),
        project: Some(project),
        scopes: serde_json::from_str(&scopes)?,
    })
}

pub async fn handle(
    State(store): State<Store>,
    axum::Extension(limit): axum::Extension<crate::api::ProfileLimit>,
    Path(path): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let result = async {
        let token = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|value| value.len() == 64)
            .ok_or(Error::Unauthorized)?
            .to_owned();
        let admin = store.authorized(&token);
        let key = headers
            .get("idempotency-key")
            .map(|value| value.to_str().map(str::to_owned).map_err(|_| Error::Invalid))
            .transpose()?;
        if key.as_ref().is_some_and(|key| {
            !(1..=128).contains(&key.len()) || !key.bytes().all(|byte| byte.is_ascii_graphic())
        }) {
            return Err(Error::Invalid);
        }
        let method = method.to_string();
        let query = uri.query().unwrap_or("").to_owned();
        let value = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).map_err(|_| Error::Invalid)?
        };

        store
            .query(move |conn, at| {
                let behavior = if method == "GET" {
                    rusqlite::TransactionBehavior::Deferred
                } else {
                    rusqlite::TransactionBehavior::Immediate
                };
                let tx = conn.transaction_with_behavior(behavior)?;
                let who = principal(&tx, admin, &token)?;
                let hash = key.as_ref().map(|_| digest(&value.to_string()));
                if let Some(key) = &key {
                    let previous = tx
                        .query_row(
                            "SELECT body_hash, status, response, secret FROM requests
                             WHERE principal=?1 AND request_key=?2 AND method=?3 AND path=?4",
                            params![who.id, key, method, path],
                            |row| Ok((
                                row.get::<_, Vec<u8>>(0)?,
                                row.get::<_, u16>(1)?,
                                row.get::<_, String>(2)?,
                                row.get::<_, bool>(3)?,
                            )),
                        )
                        .optional()?;
                    if let Some((previous_hash, status, response, secret)) = previous {
                        if Some(previous_hash.as_slice()) != hash.as_ref().map(|h| h.as_slice()) {
                            return Err(Error::Conflict);
                        }
                        if secret {
                            return Err(Error::SecretIssued);
                        }
                        return Ok((status, serde_json::from_str(&response)?));
                    }
                }

                let (status, output, secret) =
                    dispatch(&tx, at, &who, &method, &path, &query, (value, limit.0))?;
                if let Some(key) = key.filter(|_| method != "GET") {
                    let response = if secret { "null".into() } else { output.to_string() };
                    tx.execute(
                        "INSERT INTO requests(principal,request_key,method,path,body_hash,status,response,secret)
                         VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                        params![who.id, key, method, path, hash, status, response, secret],
                    )?;
                }
                tx.commit()?;
                Ok((status, output))
            })
            .await
    }.await;
    match result {
        Ok((204, _)) => StatusCode::NO_CONTENT.into_response(),
        Ok((status, value)) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Json(value),
        )
            .into_response(),
        Err(e) => e.into_response(),
    }
}
fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, Error> {
    serde_json::from_value(v).map_err(|_| Error::Invalid)
}
fn id(s: &str) -> Result<i64, Error> {
    s.parse()
        .ok()
        .filter(|v| *v > 0 && *v <= 9_007_199_254_740_991)
        .ok_or(Error::Invalid)
}
fn project_json(db: &Connection, id: i64) -> Result<Value, Error> {
    db.query_row("SELECT id,name,archived FROM projects WHERE id=?1",[id],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"archived":r.get::<_,bool>(2)?}))).optional()?.ok_or(Error::Missing)
}
fn group(db: &Connection, gid: i64) -> Result<(i64, String), Error> {
    db.query_row(
        "SELECT project_id,name FROM groups WHERE id=?1",
        [gid],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .ok_or(Error::Missing)
}
fn group_json(db: &Connection, gid: i64) -> Result<Value, Error> {
    let (pid, name) = group(db, gid)?;
    Ok(json!({"id":gid,"project_id":pid,"name":name}))
}
fn run_json(db: &Connection, who: &Principal, rid: i64) -> Result<Value, Error> {
    let (pid, gid, starred): (i64, i64, bool) = db
        .query_row(
            "SELECT project_id,group_id,starred FROM run_meta WHERE run_id=?1",
            [rid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Error::Missing)?;
    who.project(db, pid, false)?;
    let projection = if who.can("private") {
        "payload"
    } else {
        NON_PRIVATE_RUN_PAYLOAD
    };
    let sql = format!("SELECT {projection} FROM runs WHERE id=?1");
    let payload: String = db.query_row(&sql, [rid], |r| r.get(0))?;
    let run: Value = serde_json::from_str(&payload)?;
    Ok(json!({
        "id": rid,
        "project_id": pid,
        "group_id": gid,
        "project": project_json(db, pid)?["name"],
        "group": group(db, gid)?.1,
        "starred": starred,
        "run": run,
    }))
}
fn list_runs(db: &Connection, who: &Principal, query: &str) -> Result<Value, Error> {
    who.require("read")?;
    let RunListQuery {
        project_id: pid,
        group_id: gid,
        page_size,
        after,
    } = RunListQuery::parse(query)?;
    if let Some(p) = pid {
        who.project(db, p, false)?;
    }
    if let Some(g) = gid {
        let (p, _) = group(db, g)?;
        who.project(db, p, false)?;
        if pid.is_some_and(|pid| pid != p) {
            return Err(Error::Invalid);
        }
    }
    if let Some(size) = page_size {
        let total: i64 = db.query_row(
            "SELECT count(*) FROM run_meta WHERE (?1 IS NULL OR project_id=?1) AND (?2 IS NULL OR project_id=?2) AND (?3 IS NULL OR group_id=?3)",
            params![who.project, pid, gid],
            |r| r.get(0),
        )?;
        let mut stmt = db.prepare(RUN_SUMMARY_QUERY)?;
        let rows = stmt
            .query_map(
                params![
                    who.project,
                    pid,
                    gid,
                    after.unwrap_or(0),
                    who.can("private"),
                    size + 1
                ],
                RunSummary::from_row,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let has_more = rows.len() > size as usize;
        let runs = rows
            .into_iter()
            .take(size as usize)
            .map(RunSummary::into_json)
            .collect::<Result<Vec<_>, _>>()?;
        let next = if has_more {
            runs.last().map(|r| r["id"].clone())
        } else {
            None
        };
        Ok(json!({"runs":runs,"total":total,"next_after":next}))
    } else {
        let sql = format!(
            "SELECT r.id,m.project_id,m.group_id,p.name,g.name,m.starred,
             CASE WHEN ?4 THEN r.payload ELSE
             {NON_PRIVATE_RUN_PAYLOAD} END
             FROM run_meta m JOIN runs r ON r.id=m.run_id
             JOIN projects p ON p.id=m.project_id JOIN groups g ON g.id=m.group_id
             WHERE (?1 IS NULL OR m.project_id=?1) AND (?2 IS NULL OR m.project_id=?2)
             AND (?3 IS NULL OR m.group_id=?3) ORDER BY m.run_id",
        );
        let mut stmt = db.prepare(&sql)?;
        let rows = stmt.query_map(params![who.project, pid, gid, who.can("private")], |r| {
            Ok((RunMetadata::from_row(r)?, r.get::<_, String>(6)?))
        })?;
        let runs = rows
            .map(|row| {
                let (metadata, payload) = row?;
                let run: Value = serde_json::from_str(&payload)?;
                Ok(metadata.into_json(run))
            })
            .collect::<Result<_, Error>>()?;
        Ok(Value::Array(runs))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Name {
    name: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectPatch {
    name: Option<String>,
    archived: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunPatch {
    name: Option<String>,
    group_id: Option<i64>,
    starred: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    project_id: i64,
    group_id: i64,
    runs: Vec<Run>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyRequest {
    name: String,
    project_id: i64,
    scopes: BTreeSet<String>,
}
fn dispatch(
    db: &Connection,
    at: i64,
    who: &Principal,
    method: &str,
    path: &str,
    query: &str,
    (input, profile_limit): (Value, usize),
) -> Result<(u16, Value, bool), Error> {
    let parts: Vec<_> = path.split('/').collect();
    let mut status = 200;
    let mut secret = false;
    let output = match (method, parts.as_slice()) {
        ("GET", ["auth", "status"]) => {
            json!({"authenticated":true,"admin":who.admin(),"project_id":who.project,"scopes":if who.admin(){json!(["read","write","share","private","admin"])}else{json!(who.scopes)}})
        }
        ("GET", ["capabilities"]) => {
            json!({"schema":2,"projects":true,"groups":true,"runs":true,"sharing":true,"keys":who.admin(),"idempotency":true,"profile":true,"max_profile_bytes":profile_limit,"evidence":true,"read":who.can("read"),"write":who.can("write"),"share":who.can("share"),"private":who.can("private")})
        }
        ("GET", ["projects"]) => {
            who.require("read")?;
            let mut stmt =
                db.prepare("SELECT id FROM projects WHERE ?1 IS NULL OR id=?1 ORDER BY id")?;
            let ids = stmt
                .query_map([who.project], |r| r.get::<_, i64>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Value::Array(
                ids.into_iter()
                    .map(|id| project_json(db, id))
                    .collect::<Result<_, _>>()?,
            )
        }
        ("POST", ["projects"]) => {
            who.workspace()?;
            let n: Name = parse(input)?;
            if !text(&n.name, 100) {
                return Err(Error::Invalid);
            }
            db.execute("INSERT INTO projects(name) VALUES(?1)", [n.name])?;
            status = 201;
            project_json(db, db.last_insert_rowid())?
        }
        ("PATCH", ["projects", raw]) => {
            who.workspace()?;
            let pid = id(raw)?;
            who.project(db, pid, false)?;
            let p: ProjectPatch = parse(input)?;
            if p.name.is_none() && p.archived.is_none() {
                return Err(Error::Invalid);
            }
            if let Some(n) = p.name {
                if !text(&n, 100) {
                    return Err(Error::Invalid);
                }
                db.execute("UPDATE projects SET name=?1 WHERE id=?2", params![n, pid])?;
                db.execute("UPDATE runs SET project=?1 WHERE id IN(SELECT run_id FROM run_meta WHERE project_id=?2)",params![n,pid])?;
            }
            if let Some(a) = p.archived {
                db.execute(
                    "UPDATE projects SET archived=?1 WHERE id=?2",
                    params![a, pid],
                )?;
            }
            project_json(db, pid)?
        }
        ("DELETE", ["projects", raw]) => {
            who.workspace()?;
            let pid = id(raw)?;
            who.project(db, pid, false)?;
            db.execute(
                "DELETE FROM api_keys WHERE project_id=?1 AND revoked=1",
                [pid],
            )?;
            db.execute("DELETE FROM projects WHERE id=?1", [pid])?;
            status = 204;
            Value::Null
        }
        ("GET", ["projects", raw, "groups"]) => {
            who.require("read")?;
            let pid = id(raw)?;
            who.project(db, pid, false)?;
            let mut stmt = db.prepare("SELECT id FROM groups WHERE project_id=?1 ORDER BY id")?;
            let ids = stmt
                .query_map([pid], |r| r.get::<_, i64>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Value::Array(
                ids.into_iter()
                    .map(|id| group_json(db, id))
                    .collect::<Result<_, _>>()?,
            )
        }
        ("POST", ["projects", raw, "groups"]) => {
            who.require("write")?;
            let pid = id(raw)?;
            who.project(db, pid, true)?;
            let n: Name = parse(input)?;
            if !text(&n.name, 100) {
                return Err(Error::Invalid);
            }
            db.execute(
                "INSERT INTO groups(project_id,name) VALUES(?1,?2)",
                params![pid, n.name],
            )?;
            status = 201;
            group_json(db, db.last_insert_rowid())?
        }
        ("PATCH", ["groups", raw]) => {
            who.require("write")?;
            let gid = id(raw)?;
            let (pid, _) = group(db, gid)?;
            who.project(db, pid, true)?;
            let n: Name = parse(input)?;
            if !text(&n.name, 100) {
                return Err(Error::Invalid);
            }
            db.execute(
                "UPDATE groups SET name=?1 WHERE id=?2",
                params![n.name, gid],
            )?;
            db.execute("UPDATE runs SET group_name=?1 WHERE id IN(SELECT run_id FROM run_meta WHERE group_id=?2)",params![n.name,gid])?;
            group_json(db, gid)?
        }
        ("DELETE", ["groups", raw]) => {
            who.require("write")?;
            let gid = id(raw)?;
            who.project(db, group(db, gid)?.0, true)?;
            db.execute("DELETE FROM groups WHERE id=?1", [gid])?;
            status = 204;
            Value::Null
        }
        ("POST", ["runs"]) => {
            who.require("write")?;
            let r: Registration = parse(input)?;
            who.project(db, r.project_id, true)?;
            let (pid, gname) = group(db, r.group_id)?;
            who.project(db, pid, true)?;
            if pid != r.project_id {
                return Err(Error::Invalid);
            }
            if !(1..=100).contains(&r.runs.len())
                || !r.runs.iter().all(|run| run.valid_with_limit(profile_limit))
            {
                return Err(Error::Invalid);
            }
            let pname = project_json(db, pid)?["name"]
                .as_str()
                .ok_or(Error::Internal)?
                .to_owned();
            let mut ids = vec![];
            for run in r.runs {
                db.execute(
                    "INSERT INTO runs(project,group_name,name,payload) VALUES(?1,?2,?3,?4)",
                    params![pname, gname, run.name, serde_json::to_string(&run)?],
                )?;
                let rid = db.last_insert_rowid();
                db.execute(
                    "INSERT INTO run_meta(run_id,project_id,group_id) VALUES(?1,?2,?3)",
                    params![rid, pid, r.group_id],
                )?;
                ids.push(rid);
            }
            status = 201;
            json!({"ids":ids})
        }
        ("GET", ["runs"]) => list_runs(db, who, query)?,
        ("GET", ["runs", raw]) => {
            who.require("read")?;
            run_json(db, who, id(raw)?)?
        }
        ("PATCH", ["runs", raw]) => {
            who.require("write")?;
            let rid = id(raw)?;
            let pid: i64 = db
                .query_row(
                    "SELECT project_id FROM run_meta WHERE run_id=?1",
                    [rid],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(Error::Missing)?;
            who.project(db, pid, true)?;
            let p: RunPatch = parse(input)?;
            if p.name.is_none() && p.group_id.is_none() && p.starred.is_none() {
                return Err(Error::Invalid);
            }
            if let Some(gid) = p.group_id {
                let (target, name) = group(db, gid)?;
                who.project(db, target, true)?;
                if target != pid {
                    return Err(Error::Invalid);
                }
                db.execute(
                    "UPDATE run_meta SET group_id=?1 WHERE run_id=?2",
                    params![gid, rid],
                )?;
                db.execute(
                    "UPDATE runs SET group_name=?1 WHERE id=?2",
                    params![name, rid],
                )?;
            }
            if let Some(n) = p.name {
                if !text(&n, 128) {
                    return Err(Error::Invalid);
                }
                let body: String =
                    db.query_row("SELECT payload FROM runs WHERE id=?1", [rid], |r| r.get(0))?;
                let mut run: Run = serde_json::from_str(&body)?;
                run.name = n.clone();
                db.execute(
                    "UPDATE runs SET name=?1,payload=?2 WHERE id=?3",
                    params![n, serde_json::to_string(&run)?, rid],
                )?;
            }
            if let Some(s) = p.starred {
                db.execute(
                    "UPDATE run_meta SET starred=?1 WHERE run_id=?2",
                    params![s, rid],
                )?;
            }
            run_json(db, who, rid)?
        }
        ("POST", ["keys"]) => {
            who.workspace()?;
            let r: KeyRequest = parse(input)?;
            who.project(db, r.project_id, false)?;
            if !text(&r.name, 100)
                || r.scopes.is_empty()
                || r.scopes
                    .iter()
                    .any(|s| !matches!(s.as_str(), "read" | "write" | "share" | "private"))
            {
                return Err(Error::Invalid);
            }
            let token = random_key().map_err(|_| Error::Internal)?;
            db.execute(
                "INSERT INTO api_keys(name,project_id,scopes,key_hash) VALUES(?1,?2,?3,?4)",
                params![
                    r.name,
                    r.project_id,
                    serde_json::to_string(&r.scopes)?,
                    digest(&token)
                ],
            )?;
            status = 201;
            secret = true;
            json!({"id":db.last_insert_rowid(),"name":r.name,"project_id":r.project_id,"scopes":r.scopes,"token":token})
        }
        ("GET", ["keys"]) => {
            who.workspace()?;
            let mut stmt = db.prepare(
                "SELECT id,name,project_id,scopes FROM api_keys WHERE revoked=0 ORDER BY id",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Value::Array(rows.into_iter().map(|(id,name,pid,scopes)|Ok(json!({"id":id,"name":name,"project_id":pid,"scopes":serde_json::from_str::<Value>(&scopes)?}))).collect::<Result<_,Error>>()?)
        }
        ("DELETE", ["keys", raw]) => {
            who.workspace()?;
            if db.execute(
                "UPDATE api_keys SET revoked=1 WHERE id=?1 AND revoked=0",
                [id(raw)?],
            )? == 0
            {
                return Err(Error::Missing);
            }
            status = 204;
            Value::Null
        }
        ("POST", ["shares"]) => {
            who.require("share")?;
            let mut r: ShareRequest = parse(input)?;
            if !r.valid() || !r.runs.is_empty() {
                return Err(Error::Invalid);
            }
            if !r.args.is_empty() || r.include_names {
                who.require("private")?;
            }
            let mut pid = None;
            let mut selected = vec![];
            for rid in &r.run_ids {
                let p: i64 = db
                    .query_row(
                        "SELECT project_id FROM run_meta WHERE run_id=?1",
                        [rid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or(Error::Missing)?;
                who.project(db, p, false)?;
                if pid.is_some_and(|old| old != p) {
                    return Err(Error::Invalid);
                }
                pid = Some(p);
                let body: String =
                    db.query_row("SELECT json_remove(payload,'$.context','$.profile','$.evidence') FROM runs WHERE id=?1", [rid], |r| r.get(0))?;
                selected.push(serde_json::from_str(&body)?);
            }
            let snapshot = r
                .project(std::mem::take(&mut selected))
                .ok_or(Error::Invalid)?;
            r.runs.clear();
            let payload = serde_json::to_string(&snapshot)?;
            if payload.len() > 1_048_576 {
                return Err(Error::Invalid);
            }
            let token = random_key().map_err(|_| Error::Internal)?;
            let expires = at + i64::from(r.ttl_hours) * 3600;
            db.execute("INSERT INTO shares(key_hash,title,expires_at,run_count,payload) VALUES(?1,?2,?3,?4,?5)",params![digest(&token),snapshot.title,expires,snapshot.runs.len() as i64,payload])?;
            let sid = db.last_insert_rowid();
            db.execute(
                "INSERT INTO share_projects(share_id,project_id) VALUES(?1,?2)",
                params![sid, pid],
            )?;
            status = 201;
            secret = true;
            json!({"link":{"id":sid,"title":snapshot.title,"expires_at":expires,"count":snapshot.runs.len()},"token":token})
        }
        ("GET", ["shares"]) => {
            who.require("share")?;
            let mut stmt=db.prepare("SELECT s.id,title,expires_at,run_count FROM shares s LEFT JOIN share_projects p ON p.share_id=s.id WHERE expires_at>?1 AND (?2 IS NULL OR p.project_id=?2) ORDER BY s.id DESC")?;
            let rows=stmt.query_map(params![at,who.project],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"expires_at":r.get::<_,i64>(2)?,"count":r.get::<_,i64>(3)?})))?.collect::<Result<Vec<_>,_>>()?;
            Value::Array(rows)
        }
        ("DELETE", ["shares", raw]) => {
            who.require("share")?;
            let sid = id(raw)?;
            if !who.admin() {
                let pid: i64 = db
                    .query_row(
                        "SELECT project_id FROM share_projects WHERE share_id=?1",
                        [sid],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or(Error::Missing)?;
                who.project(db, pid, false)?;
            }
            if db.execute("DELETE FROM shares WHERE id=?1", [sid])? == 0 {
                return Err(Error::Missing);
            }
            status = 204;
            Value::Null
        }
        _ => return Err(Error::Missing),
    };
    Ok((status, output, secret))
}
