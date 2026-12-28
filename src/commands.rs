mod export;

use clap::{Args, Subcommand};
use reqwest::{Client, Method, Url};
use serde_json::{Value, json};
use std::{
    error::Error,
    fmt,
    io::{self, IsTerminal, Read},
    path::PathBuf,
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Args, Debug, Clone, Default)]
pub struct Connection {
    /// Server origin, or PROF_SERVER. No implicit local server.
    #[arg(long, global = true)]
    pub server: Option<String>,
    /// Print one versioned JSON object, including operation failures.
    #[arg(long, global = true)]
    pub json: bool,
    /// Print request only. Does not contact server or validate permissions.
    #[arg(long, global = true)]
    pub dry_run: bool,
    /// Mutation idempotency key; changed input with the same key conflicts.
    #[arg(long, global = true)]
    pub request_id: Option<String>,
}
#[derive(Subcommand, Debug)]
pub enum ServerCommand {
    /// Create and organize projects. IDs remain stable after rename.
    Project {
        #[command(flatten)]
        connection: Connection,
        #[command(subcommand)]
        command: ProjectCommand,
    },
    /// Create and organize groups within projects.
    Group {
        #[command(flatten)]
        connection: Connection,
        #[command(subcommand)]
        command: GroupCommand,
    },
    /// Record a Python command and its workers, or manage saved runs.
    #[command(
        override_usage = "prof [--trace] run [CAPTURE OPTIONS] -- <COMMAND> [ARGS]...\n       prof run [WORKSPACE OPTIONS] <SUBCOMMAND>",
        after_help = "prof run -- pytest tests/\nprof --trace run --output workers.json -- uvicorn app:api --workers 2\nprof run list --project 1 --json"
    )]
    Run {
        #[command(flatten, next_help_heading = "Workspace options")]
        connection: Connection,
        #[command(subcommand)]
        command: Option<RunCommand>,
        #[command(flatten, next_help_heading = "Capture options")]
        capture: crate::launch::Args,
    },
    /// Import Runs or a complete prof export from a file or stdin.
    #[command(
        after_help = "Example: prof import run.json --project 1 --group 2 --json\nExample: cat runs.json | prof import --project 1 --group 2 --request-id batch-1 --json"
    )]
    Import {
        #[command(flatten)]
        connection: Connection,
        #[arg(default_value = "-")]
        file: PathBuf,
        #[arg(long)]
        project: u64,
        #[arg(long)]
        group: u64,
    },
    /// Manage scoped keys. Creation displays a token exactly once.
    Key {
        #[command(flatten)]
        connection: Connection,
        #[command(subcommand)]
        command: KeyCommand,
    },
    /// Preview or issue limited snapshots. Profile and evidence stay private.
    Share {
        #[command(flatten)]
        connection: Connection,
        #[command(subcommand)]
        command: ShareCommand,
    },
    /// Inspect the authenticated identity, never the credential.
    Auth {
        #[command(flatten)]
        connection: Connection,
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// Query server capabilities and current permissions.
    Capabilities {
        #[command(flatten)]
        connection: Connection,
    },
    /// Export private workspace JSON or send selected local metrics to an offline run.
    Export {
        #[command(subcommand)]
        target: Option<export::Target>,
        #[command(flatten)]
        connection: Connection,
        /// Emit only the Run objects, without workspace IDs, grouping or stars.
        #[arg(long)]
        runs_only: bool,
        #[arg(long)]
        project: Option<u64>,
        #[arg(long)]
        group: Option<u64>,
    },
}
#[derive(Subcommand, Debug)]
pub enum ProjectCommand {
    List,
    Show {
        id: u64,
    },
    Create {
        name: String,
    },
    Rename {
        id: u64,
        name: String,
    },
    Archive {
        id: u64,
    },
    Unarchive {
        id: u64,
    },
    /// Remove an empty project; nonempty projects are rejected.
    Delete {
        id: u64,
    },
}
#[derive(Subcommand, Debug)]
pub enum GroupCommand {
    List {
        #[arg(long)]
        project: u64,
    },
    Create {
        name: String,
        #[arg(long)]
        project: u64,
    },
    Rename {
        id: u64,
        name: String,
    },
    /// Remove an empty group; nonempty groups are rejected.
    Delete {
        id: u64,
    },
}
#[derive(Subcommand, Debug)]
pub enum RunCommand {
    List {
        #[arg(long)]
        project: Option<u64>,
        #[arg(long)]
        group: Option<u64>,
        /// Return one summary page instead of all full records (1..=100).
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=100))]
        page_size: Option<u64>,
        /// Continue a summary page after this run ID.
        #[arg(long, requires = "page_size", value_parser = clap::value_parser!(u64).range(1..))]
        after: Option<u64>,
    },
    Show {
        id: u64,
    },
    Move {
        id: u64,
        #[arg(long)]
        group: u64,
    },
    Rename {
        id: u64,
        name: String,
    },
    Star {
        id: u64,
    },
    Unstar {
        id: u64,
    },
}
#[derive(Subcommand, Debug)]
pub enum KeyCommand {
    List,
    Create {
        name: String,
        #[arg(long)]
        project: u64,
        #[arg(long,value_delimiter=',',required=true,value_parser=["read","write","share","private"])]
        scopes: Vec<String>,
    },
    Revoke {
        id: u64,
    },
}
#[derive(Args, Debug)]
pub struct ShareSelection {
    #[arg(long, value_delimiter = ',', required = true)]
    runs: Vec<u64>,
    #[arg(long, value_delimiter = ',', required = true)]
    metrics: Vec<String>,
    #[arg(long, value_delimiter = ',')]
    args: Vec<String>,
    #[arg(long)]
    include_names: bool,
    #[arg(long, default_value = "Run comparison")]
    title: String,
    #[arg(long,default_value_t=24,value_parser=clap::value_parser!(u32).range(1..=720))]
    ttl_hours: u32,
}
#[derive(Subcommand, Debug)]
pub enum ShareCommand {
    /// Read selected runs without issuing a link. With --dry-run, show the proposed creation request.
    Preview(ShareSelection),
    Create(ShareSelection),
    List,
    /// Read using a share token in PROF_TOKEN or PROF_KEY_FILE.
    Read,
    Revoke {
        id: String,
    },
}
#[derive(Subcommand, Debug)]
pub enum AuthCommand {
    Status,
}
#[derive(Debug)]
struct Failure {
    code: &'static str,
    message: String,
    status: Option<u16>,
    retryable: bool,
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl Error for Failure {}
fn invalid(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(Failure {
        code: "invalid_input",
        message: message.into(),
        status: None,
        retryable: false,
    })
}
struct Request {
    method: Method,
    path: String,
    body: Option<Value>,
}
impl Request {
    fn new(method: Method, path: impl Into<String>, body: Option<Value>) -> Self {
        Self {
            method,
            path: path.into(),
            body,
        }
    }
    fn get(path: impl Into<String>) -> Self {
        Self::new(Method::GET, path, None)
    }
}
fn runs_path(project: Option<u64>, group: Option<u64>) -> String {
    let mut query = Vec::new();
    if let Some(id) = project {
        query.push(format!("project_id={id}"));
    }
    if let Some(id) = group {
        query.push(format!("group_id={id}"));
    }
    if query.is_empty() {
        "/api/v2/runs".into()
    } else {
        format!("/api/v2/runs?{}", query.join("&"))
    }
}
fn selection_body(s: &ShareSelection) -> Value {
    json!({"title":s.title,"ttl_hours":s.ttl_hours,"run_ids":s.runs,"metrics":s.metrics,"args":s.args,"include_names":s.include_names})
}
fn input_runs(path: &PathBuf) -> Result<Value> {
    let mut input = String::new();
    if path.as_os_str() == "-" {
        if io::stdin().is_terminal() {
            return Err(invalid("provide a JSON file or pipe JSON to stdin"));
        }
        io::stdin()
            .take(65 * 1024 * 1024 + 1)
            .read_to_string(&mut input)?;
    } else {
        std::fs::File::open(path)?
            .take(65 * 1024 * 1024 + 1)
            .read_to_string(&mut input)?;
    }
    if input.len() > 65 * 1024 * 1024 {
        return Err(invalid("import exceeds 65 MiB"));
    }
    let value: Value =
        serde_json::from_str(&input).map_err(|e| invalid(format!("invalid JSON: {e}")))?;
    let mut rows = crate::model::run_entries(value).map_err(invalid)?;
    if rows.is_empty() || rows.len() > 100 {
        return Err(invalid("import requires 1 to 100 runs"));
    }
    for row in &mut rows {
        if row.get("run").is_some() {
            if row.get("name").is_some()
                || !row["id"].is_u64()
                || !row["project"].is_string()
                || !row["group"].is_string()
            {
                return Err(invalid("invalid saved run in export"));
            }
            *row = row["run"].take();
        }
        if !row.is_object() {
            return Err(invalid("each run must be an object"));
        }
    }
    Ok(Value::Array(rows))
}
fn origin(c: &Connection) -> Result<Url> {
    let raw = c
        .server
        .clone()
        .or_else(|| std::env::var("PROF_SERVER").ok())
        .ok_or_else(|| invalid("set --server URL or PROF_SERVER"))?;
    let url = Url::parse(&raw).map_err(|_| invalid("server must be an absolute HTTP(S) origin"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err(invalid(
            "server must be an HTTP(S) origin without credentials, path, query, or fragment",
        ));
    }
    if url.scheme() == "http"
        && !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    {
        return Err(invalid(
            "remote servers require HTTPS; use an SSH tunnel for local HTTP",
        ));
    }
    Ok(url)
}
struct Http {
    client: Client,
    origin: Url,
    token: String,
}
impl Http {
    fn new(origin: Url) -> Result<Self> {
        let token = match (
            std::env::var_os("PROF_KEY_FILE"),
            std::env::var_os("PROF_TOKEN"),
        ) {
            (Some(_), Some(_)) => {
                return Err(invalid("set only one of PROF_KEY_FILE or PROF_TOKEN"));
            }
            (Some(path), None) => std::fs::read_to_string(path)?.trim().to_owned(),
            (None, Some(token)) => token
                .into_string()
                .map_err(|_| invalid("PROF_TOKEN must be UTF-8"))?,
            _ => {
                return Err(invalid(
                    "set PROF_KEY_FILE or PROF_TOKEN; credentials are never command arguments",
                ));
            }
        };
        if token.is_empty() || token.chars().any(char::is_control) {
            return Err(invalid(
                "credential is empty or contains control characters",
            ));
        }
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self {
            client,
            origin,
            token,
        })
    }
    async fn send(&self, request: Request, request_id: Option<&str>) -> Result<Value> {
        let mut builder = self
            .client
            .request(request.method, self.origin.join(&request.path)?)
            .bearer_auth(&self.token);
        if let Some(body) = request.body {
            builder = builder.json(&body);
        }
        if let Some(id) = request_id {
            builder = builder.header("Idempotency-Key", id);
        }
        let response = builder.send().await.map_err(|e| {
            Box::new(Failure {
                code: "connection_failed",
                message: e.without_url().to_string(),
                status: None,
                retryable: true,
            }) as Box<dyn Error>
        })?;
        let status = response.status();
        let bytes = response.bytes().await?;
        if !status.is_success() {
            let code = match status.as_u16() {
                400 | 413 | 422 => "invalid_input",
                401 => "unauthorized",
                403 => "forbidden",
                404 => "not_found",
                409 => "conflict",
                429 => "rate_limited",
                500..=599 => "server_error",
                _ => "http_error",
            };
            // Error bodies may echo private request data, so expose only status.
            return Err(Box::new(Failure {
                code,
                message: format!("server returned HTTP {}", status.as_u16()),
                status: Some(status.as_u16()),
                retryable: status.is_server_error() || status.as_u16() == 429,
            }));
        }
        if bytes.is_empty() {
            return Ok(json!({"completed":true}));
        }
        serde_json::from_slice(&bytes).map_err(|_| invalid("server returned invalid JSON"))
    }
}
pub async fn run(command: ServerCommand) -> Result<()> {
    let c = match &command {
        ServerCommand::Project { connection, .. }
        | ServerCommand::Group { connection, .. }
        | ServerCommand::Run { connection, .. }
        | ServerCommand::Import { connection, .. }
        | ServerCommand::Key { connection, .. }
        | ServerCommand::Share { connection, .. }
        | ServerCommand::Auth { connection, .. }
        | ServerCommand::Capabilities { connection }
        | ServerCommand::Export { connection, .. } => connection.clone(),
    };
    match execute(command, &c).await {
        Ok(data) => {
            let value = if c.json {
                let mut envelope = json!({"schema":1,"ok":true});
                envelope["data"] = data;
                envelope
            } else {
                data
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
            Ok(())
        }
        Err(error) => {
            if c.json {
                let detail = match error.downcast_ref::<Failure>() {
                    Some(f) => {
                        json!({"code":f.code,"message":f.message,"status":f.status,"retryable":f.retryable})
                    }
                    None => {
                        json!({"code":"local_error","message":error.to_string(),"retryable":false})
                    }
                };
                println!("{}", json!({"schema":1,"ok":false,"error":detail}));
            }
            Err(error)
        }
    }
}
async fn execute(command: ServerCommand, c: &Connection) -> Result<Value> {
    if let ServerCommand::Export {
        target: Some(target),
        runs_only,
        project,
        group,
        ..
    } = &command
    {
        if *runs_only
            || project.is_some()
            || group.is_some()
            || c.server.is_some()
            || c.request_id.is_some()
        {
            return Err(invalid(
                "workspace options cannot be combined with a local metrics export",
            ));
        }
        return target.run(c.dry_run);
    }
    let origin = origin(c)?;
    if let Some(id) = &c.request_id
        && (id.is_empty() || id.len() > 128 || !id.bytes().all(|b| (33..=126).contains(&b)))
    {
        return Err(invalid(
            "request-id must contain 1 to 128 printable ASCII characters without spaces",
        ));
    }
    let runs_only = matches!(
        &command,
        ServerCommand::Export {
            runs_only: true,
            ..
        }
    );
    let mut project_show = None;
    let request = match command {
        ServerCommand::Project { command, .. } => match command {
            ProjectCommand::List => Request::get("/api/v2/projects"),
            ProjectCommand::Show { id } => {
                project_show = Some(id);
                Request::get("/api/v2/projects")
            }
            ProjectCommand::Create { name } => {
                Request::new(Method::POST, "/api/v2/projects", Some(json!({"name":name})))
            }
            ProjectCommand::Rename { id, name } => Request::new(
                Method::PATCH,
                format!("/api/v2/projects/{id}"),
                Some(json!({"name":name})),
            ),
            ProjectCommand::Archive { id } => Request::new(
                Method::PATCH,
                format!("/api/v2/projects/{id}"),
                Some(json!({"archived":true})),
            ),
            ProjectCommand::Unarchive { id } => Request::new(
                Method::PATCH,
                format!("/api/v2/projects/{id}"),
                Some(json!({"archived":false})),
            ),
            ProjectCommand::Delete { id } => {
                Request::new(Method::DELETE, format!("/api/v2/projects/{id}"), None)
            }
        },
        ServerCommand::Group { command, .. } => match command {
            GroupCommand::List { project } => {
                Request::get(format!("/api/v2/projects/{project}/groups"))
            }
            GroupCommand::Create { name, project } => Request::new(
                Method::POST,
                format!("/api/v2/projects/{project}/groups"),
                Some(json!({"name":name})),
            ),
            GroupCommand::Rename { id, name } => Request::new(
                Method::PATCH,
                format!("/api/v2/groups/{id}"),
                Some(json!({"name":name})),
            ),
            GroupCommand::Delete { id } => {
                Request::new(Method::DELETE, format!("/api/v2/groups/{id}"), None)
            }
        },
        ServerCommand::Run { command, .. } => match command
            .ok_or_else(|| invalid("run requires a server subcommand or -- COMMAND"))?
        {
            RunCommand::List {
                project,
                group,
                page_size,
                after,
            } => {
                let mut path = runs_path(project, group);
                if let Some(size) = page_size {
                    path.push(if path.contains('?') { '&' } else { '?' });
                    path.push_str(&format!("page_size={size}"));
                    if let Some(id) = after {
                        path.push_str(&format!("&after={id}"));
                    }
                }
                Request::get(path)
            }
            RunCommand::Show { id } => Request::get(format!("/api/v2/runs/{id}")),
            RunCommand::Move { id, group } => Request::new(
                Method::PATCH,
                format!("/api/v2/runs/{id}"),
                Some(json!({"group_id":group})),
            ),
            RunCommand::Rename { id, name } => Request::new(
                Method::PATCH,
                format!("/api/v2/runs/{id}"),
                Some(json!({"name":name})),
            ),
            RunCommand::Star { id } => Request::new(
                Method::PATCH,
                format!("/api/v2/runs/{id}"),
                Some(json!({"starred":true})),
            ),
            RunCommand::Unstar { id } => Request::new(
                Method::PATCH,
                format!("/api/v2/runs/{id}"),
                Some(json!({"starred":false})),
            ),
        },
        ServerCommand::Import {
            file,
            project,
            group,
            ..
        } => Request::new(
            Method::POST,
            "/api/v2/runs",
            Some(json!({"project_id":project,"group_id":group,"runs":input_runs(&file)?})),
        ),
        ServerCommand::Key { command, .. } => match command {
            KeyCommand::List => Request::get("/api/v2/keys"),
            KeyCommand::Create {
                name,
                project,
                scopes,
            } => Request::new(
                Method::POST,
                "/api/v2/keys",
                Some(json!({"name":name,"project_id":project,"scopes":scopes})),
            ),
            KeyCommand::Revoke { id } => {
                Request::new(Method::DELETE, format!("/api/v2/keys/{id}"), None)
            }
        },
        ServerCommand::Share { command, .. } => match command {
            ShareCommand::List => Request::get("/api/v2/shares"),
            ShareCommand::Read => Request::get("/api/v1/shared"),
            ShareCommand::Preview(s) if !c.dry_run => {
                return preview_share(&Http::new(origin)?, s).await;
            }
            ShareCommand::Create(s) | ShareCommand::Preview(s) => {
                Request::new(Method::POST, "/api/v2/shares", Some(selection_body(&s)))
            }
            ShareCommand::Revoke { id } => {
                if id.is_empty()
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err(invalid("invalid share ID"));
                }
                Request::new(Method::DELETE, format!("/api/v2/shares/{id}"), None)
            }
        },
        ServerCommand::Auth { .. } => Request::get("/api/v2/auth/status"),
        ServerCommand::Capabilities { .. } => Request::get("/api/v2/capabilities"),
        ServerCommand::Export { project, group, .. } => Request::get(runs_path(project, group)),
    };
    if c.dry_run {
        return Ok(json!({
            "dry_run": true,
            "validated": false,
            "server": origin.as_str(),
            "method": request.method.as_str(),
            "path": request.path,
            "body": request.body,
            "request_id": c.request_id
        }));
    }
    let http = Http::new(origin)?;
    let mut value = http.send(request, c.request_id.as_deref()).await?;
    if runs_only {
        for row in value.as_array_mut().ok_or("expected server run array")? {
            if !row["run"].is_object() {
                return Err("missing Run in export".into());
            }
            *row = row["run"].take();
        }
    }
    if let Some(id) = project_show {
        return value
            .as_array()
            .and_then(|a| a.iter().find(|v| v["id"].as_u64() == Some(id)))
            .cloned()
            .ok_or_else(|| {
                Box::new(Failure {
                    code: "not_found",
                    message: "project not found".into(),
                    status: Some(404),
                    retryable: false,
                }) as Box<dyn Error>
            });
    }
    Ok(value)
}
async fn preview_share(http: &Http, s: ShareSelection) -> Result<Value> {
    if s.runs.is_empty()
        || s.runs.len() > 32
        || s.runs
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != s.runs.len()
    {
        return Err(invalid("share requires 1 to 32 unique run IDs"));
    }
    if !s.args.is_empty() || s.include_names {
        let capabilities = http
            .send(Request::get("/api/v2/capabilities"), None)
            .await?;
        if capabilities["private"].as_bool() != Some(true) {
            return Err(invalid(
                "argument or name preview requires private permission",
            ));
        }
    }
    let mut project = None;
    let mut runs = Vec::new();
    for (i, id) in s.runs.iter().enumerate() {
        let record = http
            .send(Request::get(format!("/api/v2/runs/{id}")), None)
            .await?;
        let pid = record["project_id"]
            .as_u64()
            .ok_or_else(|| invalid("server omitted project_id"))?;
        if project.is_some_and(|p| p != pid) {
            return Err(invalid("shared runs must belong to the same project"));
        }
        project = Some(pid);
        let run = &record["run"];
        let mut metrics = serde_json::Map::new();
        for key in &s.metrics {
            if let Some(v) = run["metrics"].get(key) {
                metrics.insert(key.clone(), v.clone());
            }
        }
        if metrics.is_empty() {
            return Err(invalid(format!(
                "run {id} has none of the selected metrics"
            )));
        }
        let mut args = serde_json::Map::new();
        for key in &s.args {
            if let Some(v) = run["args"].get(key) {
                args.insert(key.clone(), v.clone());
            }
        }
        let name = if s.include_names {
            run["name"]
                .as_str()
                .ok_or_else(|| invalid("server omitted run name"))?
                .to_owned()
        } else {
            format!("Run {}", i + 1)
        };
        runs.push(json!({"name":name,"args":args,"metrics":metrics}));
    }
    for key in &s.metrics {
        if !runs.iter().any(|run| run["metrics"].get(key).is_some()) {
            return Err(invalid(format!(
                "selected metric {key} is absent from every run"
            )));
        }
    }
    for key in &s.args {
        if !runs.iter().any(|run| run["args"].get(key).is_some()) {
            return Err(invalid(format!(
                "selected argument {key} is absent from every run"
            )));
        }
    }
    Ok(json!({
        "preview": true,
        "permission_validated": false,
        "title": s.title,
        "ttl_hours": s.ttl_hours,
        "snapshot": {"schema": 1, "title": s.title, "runs": runs}
    }))
}
