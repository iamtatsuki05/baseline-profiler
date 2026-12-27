use crate::model::{Batch, Run, SavedRun, ShareRequest, Snapshot};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
#[cfg(windows)]
pub(crate) mod windows;

fn private_options() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options.read(true);
    options
}

fn private(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if fs::symlink_metadata(path)?.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "use a private workspace directory and key (0700/0600)",
        ));
    }
    #[cfg(windows)]
    windows::check_private(path)?;
    Ok(())
}

fn create_directory(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    #[cfg(windows)]
    windows::create_private_dir(dir)?;
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    path: Arc<PathBuf>,
    admin: [u8; 32],
    _lock: Arc<fs::File>,
}
#[derive(Debug)]
pub enum Error {
    Invalid,
    Missing,
    Conflict,
    Internal,
    Forbidden,
    Unauthorized,
    SecretIssued,
}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
            Self::Conflict
        } else {
            Self::Internal
        }
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Internal
    }
}
#[derive(Serialize)]
pub struct Link {
    pub id: i64,
    pub title: String,
    pub expires_at: i64,
    pub count: i64,
}
#[derive(Serialize)]
pub struct Created {
    pub link: Link,
    pub token: String,
}
#[derive(Serialize)]
pub struct Shared {
    pub expires_at: i64,
    pub snapshot: Snapshot,
}
pub(crate) fn random_key() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| io::Error::other("random source unavailable"))?;
    Ok(bytes.iter().map(|x| format!("{x:02x}")).collect())
}
pub(crate) fn digest(s: &str) -> [u8; 32] {
    Sha256::digest(s.as_bytes()).into()
}
fn now() -> Result<i64, Error> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_secs() as i64)
        .map_err(|_| Error::Internal)
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        create_directory(dir)?;
        let info = fs::symlink_metadata(dir)?;
        if !info.is_dir() {
            return Err("use a dedicated, private data directory (0700)".into());
        }
        private(dir)?;
        for name in ["workspace.lock", "workspace.sqlite"] {
            match fs::symlink_metadata(dir.join(name)) {
                Ok(info) if !info.is_file() => {
                    return Err("workspace files must be regular files".into());
                }
                Ok(_) => {
                    #[cfg(windows)]
                    private(&dir.join(name))?;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        let lock = private_options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("workspace.lock"))?;
        lock.try_lock()
            .map_err(|_| "workspace is already open; stop the server before migration")?;
        let key_file = dir.join("admin.key");
        match private_options()
            .create_new(true)
            .write(true)
            .open(&key_file)
        {
            Ok(mut file) => writeln!(file, "{}", random_key()?)?,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
        let info = fs::symlink_metadata(&key_file)?;
        if !info.is_file() {
            return Err("admin.key must be a private regular file".into());
        }
        private(&key_file)?;
        let s = fs::read_to_string(key_file)?;
        let key = s.trim();
        if key.len() != 64 || !key.bytes().all(|x| x.is_ascii_hexdigit()) {
            return Err("invalid admin.key".into());
        }
        let path = dir.join("workspace.sqlite");
        let conn = Connection::open(&path)?;
        #[cfg(windows)]
        private(&path)?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let tables: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )?;
        match (version, tables) {
            (0, 0) => {
                conn.execute_batch(include_str!("schema.sql"))?;
                conn.pragma_update(None, "user_version", 2)?;
            }
            (2, _) => {
                validate_schema(&conn)?;
            }
            (0, _) => {
                return Err("legacy database requires explicit prof migrate --data-dir DIR".into());
            }
            _ => return Err("unsupported database schema version".into()),
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS runs_summary ON runs(id,name,
             json_extract(payload,'$.args'),json_extract(payload,'$.metrics'),
             json_extract(payload,'$.status'),json_type(payload,'$.profile.qa'))",
        )?;
        Ok(Store {
            path: Arc::new(path),
            admin: digest(key),
            _lock: Arc::new(lock),
        })
    }
    pub fn authorized(&self, key: &str) -> bool {
        self.admin.ct_eq(&digest(key)).into()
    }
    pub async fn query<R: Send + 'static>(
        &self,
        op: impl FnOnce(&mut Connection, i64) -> Result<R, Error> + Send + 'static,
    ) -> Result<R, Error> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let mut conn = Connection::open_with_flags(
                path.as_path(),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
            )?;
            conn.busy_timeout(std::time::Duration::from_secs(5))?;
            conn.execute_batch("PRAGMA foreign_keys=ON;")?;
            op(&mut conn, now()?)
        })
        .await
        .map_err(|_| Error::Internal)?
    }
}
#[cfg(test)]
pub fn insert(db: &mut Connection, batch: Batch) -> Result<Vec<i64>, Error> {
    insert_with_limit(db, batch, 4_194_304)
}
pub fn insert_with_limit(
    db: &mut Connection,
    batch: Batch,
    limit: usize,
) -> Result<Vec<i64>, Error> {
    if !batch.valid_with_limit(limit) {
        return Err(Error::Invalid);
    }
    let tx = db.transaction()?;
    let (project_id, group_id) = ensure_membership(&tx, &batch.project, &batch.group)?;
    let mut ids = Vec::new();
    for run in batch.runs {
        tx.execute(
            "INSERT INTO runs(project,group_name,name,payload) VALUES(?1,?2,?3,?4)",
            params![
                batch.project,
                batch.group,
                run.name,
                serde_json::to_string(&run)?
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO run_meta(run_id,project_id,group_id) VALUES(?1,?2,?3)",
            params![id, project_id, group_id],
        )?;
        ids.push(id);
    }
    tx.commit()?;
    Ok(ids)
}
fn read_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<SavedRun> {
    let payload: String = row.get(3)?;
    let run: Run = serde_json::from_str(&payload).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(SavedRun {
        id: row.get(0)?,
        project: row.get(1)?,
        group: row.get(2)?,
        run,
    })
}
pub fn runs(db: &mut Connection) -> Result<Vec<SavedRun>, Error> {
    let mut query = db.prepare("SELECT id,project,group_name,payload FROM runs ORDER BY id")?;
    Ok(query.query_map([], read_run)?.collect::<Result<_, _>>()?)
}
pub fn create(db: &mut Connection, at: i64, mut request: ShareRequest) -> Result<Created, Error> {
    if !request.valid() {
        return Err(Error::Invalid);
    }
    let mut project = None;
    let mut selected = std::mem::take(&mut request.runs);
    for id in &request.run_ids {
        let run = db
            .query_row(
                "SELECT id,project,group_name,json_remove(payload,'$.context','$.profile','$.evidence') FROM runs WHERE id=?1",
                [id],
                read_run,
            )
            .optional()?
            .ok_or(Error::Missing)?;
        if project.as_ref().is_some_and(|p| p != &run.project) {
            return Err(Error::Invalid);
        }
        project = Some(run.project);
        selected.push(run.run);
    }
    let snapshot = request.project(selected).ok_or(Error::Invalid)?;
    let token = random_key().map_err(|_| Error::Internal)?;
    let expires_at = at + i64::from(request.ttl_hours) * 3600;
    let count = snapshot.runs.len() as i64;
    let body = serde_json::to_string(&snapshot)?;
    if body.len() > 1_048_576 {
        return Err(Error::Invalid);
    }
    let tx = db.transaction()?;
    tx.execute("DELETE FROM shares WHERE expires_at<=?1", [at])?;
    tx.execute(
        "INSERT INTO shares(key_hash,title,expires_at,run_count,payload) VALUES(?1,?2,?3,?4,?5)",
        params![digest(&token), snapshot.title, expires_at, count, body],
    )?;
    let id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(Created {
        link: Link {
            id,
            title: snapshot.title,
            expires_at,
            count,
        },
        token,
    })
}
pub fn links(db: &mut Connection, at: i64) -> Result<Vec<Link>, Error> {
    let mut query = db.prepare(
        "SELECT id,title,expires_at,run_count FROM shares WHERE expires_at>?1 ORDER BY id DESC",
    )?;
    Ok(query
        .query_map([at], |r| {
            Ok(Link {
                id: r.get(0)?,
                title: r.get(1)?,
                expires_at: r.get(2)?,
                count: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}
pub fn revoke(db: &mut Connection, id: i64) -> Result<(), Error> {
    if db.execute("DELETE FROM shares WHERE id=?1", [id])? == 0 {
        return Err(Error::Missing);
    }
    Ok(())
}
pub fn shared(db: &mut Connection, at: i64, token: &str) -> Result<Shared, Error> {
    let (expires_at, body): (i64, String) = db
        .query_row(
            "SELECT expires_at,payload FROM shares WHERE key_hash=?1 AND expires_at>?2",
            params![digest(token), at],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Error::Missing)?;
    Ok(Shared {
        expires_at,
        snapshot: serde_json::from_str(&body)?,
    })
}

fn validate_schema(conn: &Connection) -> Result<(), Box<dyn std::error::Error>> {
    for sql in [
        "SELECT id,project,group_name,name,payload FROM runs LIMIT 0",
        "SELECT id,key_hash,title,expires_at,run_count,payload FROM shares LIMIT 0",
        "SELECT id,name,archived FROM projects LIMIT 0",
        "SELECT id,project_id,name FROM groups LIMIT 0",
        "SELECT run_id,project_id,group_id,starred FROM run_meta LIMIT 0",
        "SELECT id,name,project_id,scopes,key_hash,revoked FROM api_keys LIMIT 0",
        "SELECT share_id,project_id FROM share_projects LIMIT 0",
        "SELECT principal,request_key,method,path,body_hash,status,response,secret FROM requests LIMIT 0",
    ] {
        conn.prepare(sql)?;
    }
    Ok(())
}
fn ensure_membership(conn: &Connection, project: &str, group: &str) -> Result<(i64, i64), Error> {
    conn.execute(
        "INSERT INTO projects(name) VALUES(?1) ON CONFLICT(name) DO NOTHING",
        [project],
    )?;
    let (pid, archived): (i64, bool) = conn.query_row(
        "SELECT id,archived FROM projects WHERE name=?1",
        [project],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if archived {
        return Err(Error::Invalid);
    }
    conn.execute(
        "INSERT INTO groups(project_id,name) VALUES(?1,?2) ON CONFLICT(project_id,name) DO NOTHING",
        params![pid, group],
    )?;
    let gid = conn.query_row(
        "SELECT id FROM groups WHERE project_id=?1 AND name=?2",
        params![pid, group],
        |r| r.get(0),
    )?;
    Ok((pid, gid))
}
impl Store {
    pub fn migrate(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let info = fs::symlink_metadata(dir)?;
        if !info.is_dir() {
            return Err("use a private data directory (0700)".into());
        }
        private(dir)?;
        for name in ["workspace.lock", "workspace.sqlite"] {
            match fs::symlink_metadata(dir.join(name)) {
                Ok(info) if !info.is_file() => {
                    return Err("workspace files must be regular files".into());
                }
                Ok(_) => {
                    #[cfg(windows)]
                    private(&dir.join(name))?;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        let lock = private_options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("workspace.lock"))?;
        lock.try_lock()
            .map_err(|_| "workspace is already open; stop the server before migration")?;
        let path = dir.join("workspace.sqlite");
        let mut conn =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 2 {
            return validate_schema(&conn);
        }
        if version != 0 {
            return Err("unsupported database schema version".into());
        }
        let tables: Vec<String> = conn.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?.query_map([], |r| r.get(0))?.collect::<Result<_,_>>()?;
        if tables != ["runs", "shares"] {
            return Err("unexpected legacy schema".into());
        }
        conn.prepare("SELECT id,project,group_name,name,payload FROM runs LIMIT 0")?;
        conn.prepare("SELECT id,key_hash,title,expires_at,run_count,payload FROM shares LIMIT 0")?;
        for (table, expected) in [
            (
                "runs",
                vec!["id", "project", "group_name", "name", "payload"],
            ),
            (
                "shares",
                vec![
                    "id",
                    "key_hash",
                    "title",
                    "expires_at",
                    "run_count",
                    "payload",
                ],
            ),
        ] {
            let columns: Vec<String> = conn
                .prepare(&format!("PRAGMA table_info({table})"))?
                .query_map([], |r| r.get(1))?
                .collect::<Result<_, _>>()?;
            if columns != expected {
                return Err("unexpected legacy table structure".into());
            }
        }
        let backup = dir.join("workspace.v1-backup.sqlite");
        if backup.exists() {
            return Err("migration backup already exists".into());
        }
        conn.execute(
            "VACUUM INTO ?1",
            [backup.to_str().ok_or("invalid backup path")?],
        )?;
        #[cfg(unix)]
        fs::set_permissions(&backup, fs::Permissions::from_mode(0o600))?;
        private(&backup)?;
        let check = Connection::open(&backup)?;
        let integrity: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if integrity != "ok" {
            return Err("backup integrity check failed".into());
        }
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Exclusive)?;
        // Schema changes and membership backfill commit together; existing payloads and shares are untouched.
        tx.execute_batch(&include_str!("schema.sql").replace("PRAGMA journal_mode=WAL;", ""))?;
        tx.execute_batch("INSERT INTO projects(name) SELECT DISTINCT project FROM runs ORDER BY project;
        INSERT INTO groups(project_id,name) SELECT DISTINCT p.id,r.group_name FROM runs r JOIN projects p ON p.name=r.project;
        INSERT INTO run_meta(run_id,project_id,group_id) SELECT r.id,p.id,g.id FROM runs r JOIN projects p ON p.name=r.project JOIN groups g ON g.project_id=p.id AND g.name=r.group_name;
        PRAGMA user_version=2;")?;
        let count: i64 = tx.query_row(
            "SELECT (SELECT count(*) FROM runs)-(SELECT count(*) FROM run_meta)",
            [],
            |r| r.get(0),
        )?;
        if count != 0 {
            return Err("migration count mismatch".into());
        }
        tx.commit()?;
        validate_schema(&conn)
    }
}
