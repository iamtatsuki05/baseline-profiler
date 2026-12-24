use clap::{Args, Subcommand};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    error::Error,
    path::{Path, PathBuf},
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Args)]
pub struct NotifyArgs {
    #[command(subcommand)]
    command: NotifyCommand,
}

#[derive(Subcommand)]
enum NotifyCommand {
    /// Inspect the exact Slack text and approval digest. No network or state writes.
    Preview(MessageArgs),
    /// Explicitly send an approved message. Never retries automatically.
    Send {
        #[command(flatten)]
        message: MessageArgs,
        #[arg(long)]
        request_id: String,
        /// Digest printed by preview; binds both text and destination environment name.
        #[arg(long)]
        approve: String,
        /// Required for a real send. A dry run needs no secret or opt-in.
        #[arg(long)]
        allow_send: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long, default_value = ".prof")]
        data_dir: PathBuf,
    },
    /// Read a local delivery record without resolving secrets or contacting Slack.
    Status {
        #[arg(long)]
        request_id: String,
        #[arg(long, default_value = ".prof")]
        data_dir: PathBuf,
    },
}

#[derive(Args)]
struct MessageArgs {
    /// JSON containing only alias, change, evidence and next strings.
    #[arg(long)]
    input: PathBuf,
    /// Environment variable on this CLI host containing the Slack webhook URL.
    #[arg(long)]
    webhook_env: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    alias: String,
    change: String,
    evidence: String,
    next: String,
}

#[derive(Serialize)]
struct Delivery {
    schema: u8,
    request_id: String,
    approval: String,
    state: String,
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}

fn preview(args: &MessageArgs) -> Result<(String, String)> {
    if !identifier(&args.webhook_env) || args.webhook_env.starts_with(|c: char| c.is_ascii_digit())
    {
        return Err("invalid webhook environment name".into());
    }
    let data = std::fs::read(&args.input)?;
    if data.len() > 16_384 {
        return Err("notification input exceeds 16 KiB".into());
    }
    let message: Message = serde_json::from_slice(&data)?;
    let fields = [
        &message.alias,
        &message.change,
        &message.evidence,
        &message.next,
    ];
    if fields
        .iter()
        .any(|s| s.trim().is_empty() || s.len() > 1000 || s.chars().any(char::is_control))
    {
        return Err(
            "notification fields must be nonempty single-line strings of at most 1000 bytes".into(),
        );
    }
    let text = format!(
        "{} | {}\nEvidence: {}\nNext: {}",
        message.alias, message.change, message.evidence, message.next
    );
    let digest: String = Sha256::digest(serde_json::to_vec(&(&args.webhook_env, &text))?)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((text, digest))
}

fn open_state(dir: &Path) -> Result<Connection> {
    std::fs::create_dir_all(dir)?;
    let db = Connection::open(dir.join("notifications.sqlite3"))?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS deliveries (request_id TEXT PRIMARY KEY, approval TEXT NOT NULL, state TEXT NOT NULL)")?;
    Ok(db)
}

fn delivery(db: &Connection, id: &str) -> Result<Option<Delivery>> {
    Ok(db
        .query_row(
            "SELECT approval,state FROM deliveries WHERE request_id=?1",
            [id],
            |r| {
                Ok(Delivery {
                    schema: 1,
                    request_id: id.into(),
                    approval: r.get(0)?,
                    state: r.get(1)?,
                })
            },
        )
        .optional()?)
}

fn reserve(db: &Connection, id: &str, approval: &str) -> Result<bool> {
    let changed = db.execute(
        "INSERT OR IGNORE INTO deliveries VALUES (?1,?2,'unknown')",
        params![id, approval],
    )?;
    if changed == 0 && delivery(db, id)?.is_some_and(|d| d.approval != approval) {
        return Err("request_id conflict: approval differs from the recorded delivery".into());
    }
    Ok(changed == 1)
}

fn webhook_url(secret: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(secret).map_err(|_| "invalid Slack webhook URL")?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("hooks.slack.com" | "hooks.slack-gov.com")
        )
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.path().starts_with("/services/")
        || url.path().split('/').count() != 5
        || url.path().split('/').skip(2).any(str::is_empty)
    {
        return Err("expected an HTTPS Slack Incoming Webhook URL".into());
    }
    Ok(url)
}

async fn deliver(client: &reqwest::Client, url: reqwest::Url, text: &str) -> &'static str {
    let payload = serde_json::json!({
        "text": text, "mrkdwn": false, "link_names": false,
        "unfurl_links": false, "unfurl_media": false
    });
    match client.post(url).json(&payload).send().await {
        Ok(response) if response.status().is_success() => match response.text().await {
            Ok(body) if body.trim() == "ok" => "delivered",
            _ => "unknown",
        },
        Ok(_) => "rejected",
        Err(_) => "unknown",
    }
}

pub async fn run(args: NotifyArgs) -> Result<()> {
    match args.command {
        NotifyCommand::Preview(message) => {
            let (text, approval) = preview(&message)?;
            println!(
                "{}",
                serde_json::json!({"schema":1,"webhook_env":message.webhook_env,"text":text,"approval":approval,"sent":false})
            );
        }
        NotifyCommand::Status {
            request_id,
            data_dir,
        } => {
            let db = Connection::open_with_flags(
                data_dir.join("notifications.sqlite3"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            let record = delivery(&db, &request_id)?.ok_or("unknown request_id")?;
            println!("{}", serde_json::to_string(&record)?);
        }
        NotifyCommand::Send {
            message,
            request_id,
            approve,
            allow_send,
            dry_run,
            data_dir,
        } => {
            if !identifier(&request_id) {
                return Err("invalid request_id".into());
            }
            let (text, approval) = preview(&message)?;
            if approve != approval {
                return Err(
                    "approval mismatch: preview the current text and destination again".into(),
                );
            }
            if dry_run {
                println!(
                    "{}",
                    serde_json::json!({"schema":1,"request_id":request_id,"approval":approval,"text":text,"webhook_env":message.webhook_env,"state":"dry_run","sent":false})
                );
                return Ok(());
            }
            if !allow_send {
                return Err("sending requires --allow-send; use --dry-run to inspect".into());
            }
            let secret = std::env::var(&message.webhook_env)
                .map_err(|_| "webhook environment variable is unavailable")?;
            let url = webhook_url(&secret)?;
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(15))
                .build()?;
            let db = open_state(&data_dir)?;
            if reserve(&db, &request_id, &approval)? {
                // Commit the uncertain state before I/O: a crash must never cause an automatic resend.
                let state = deliver(&client, url, &text).await;
                db.execute(
                    "UPDATE deliveries SET state=?2 WHERE request_id=?1",
                    params![request_id, state],
                )?;
            }
            let record = delivery(&db, &request_id)?.ok_or("delivery record missing")?;
            println!("{}", serde_json::to_string(&record)?);
            if record.state != "delivered" {
                return Err("delivery not confirmed; inspect status and do not retry with a new ID without checking Slack".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reservation_survives_reopen_and_rejects_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let db = open_state(dir.path()).unwrap();
        assert!(reserve(&db, "event-1", "digest").unwrap());
        drop(db);
        let db = open_state(dir.path()).unwrap();
        assert!(!reserve(&db, "event-1", "digest").unwrap());
        assert!(reserve(&db, "event-1", "different").is_err());
        assert_eq!(delivery(&db, "event-1").unwrap().unwrap().state, "unknown");
    }
    #[test]
    fn webhook_accepts_only_slack_https_without_credentials() {
        assert!(webhook_url("https://hooks.slack.com/services/A/B/C").is_ok());
        for bad in [
            "http://hooks.slack.com/services/A/B/C",
            "https://example.com/services/A/B/C",
            "https://secret@hooks.slack.com/services/A/B/C",
            "https://hooks.slack.com/services/A/B/C?token=secret",
        ] {
            assert!(webhook_url(bad).is_err());
        }
    }
    #[test]
    fn approval_binds_destination_and_rejects_extra_fields() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("message.json");
        std::fs::write(&input, r#"{"alias":"demo","change":"completed","evidence":"12 checks passed","next":"prof run list"}"#).unwrap();
        let mut args = MessageArgs {
            input: input.clone(),
            webhook_env: "PROF_SLACK_TEAM".into(),
        };
        let (_, first) = preview(&args).unwrap();
        args.webhook_env = "PROF_SLACK_OTHER".into();
        assert_ne!(first, preview(&args).unwrap().1);
        std::fs::write(
            input,
            r#"{"alias":"demo","change":"ok","evidence":"ok","next":"ok","profile":{}}"#,
        )
        .unwrap();
        assert!(preview(&args).is_err());
    }
    #[tokio::test]
    async fn dry_run_does_not_resolve_secret_or_create_state() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("notice.json");
        std::fs::write(
            &input,
            r#"{"alias":"demo","change":"completed","evidence":"checks passed","next":"inspect"}"#,
        )
        .unwrap();
        let message = MessageArgs {
            input,
            webhook_env: "PROF_TEST_UNCONFIGURED_WEBHOOK_290749".into(),
        };
        let (_, approve) = preview(&message).unwrap();
        let data_dir = dir.path().join("must-not-exist");
        run(NotifyArgs {
            command: NotifyCommand::Send {
                message,
                request_id: "demo-1".into(),
                approve,
                allow_send: false,
                dry_run: true,
                data_dir: data_dir.clone(),
            },
        })
        .await
        .unwrap();
        assert!(!data_dir.exists());
    }

    #[tokio::test]
    async fn send_requires_explicit_opt_in_before_resolving_secret() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("notice.json");
        std::fs::write(
            &input,
            r#"{"alias":"demo","change":"completed","evidence":"checks passed","next":"inspect"}"#,
        )
        .unwrap();
        let message = MessageArgs {
            input,
            webhook_env: "PROF_TEST_UNCONFIGURED_WEBHOOK_290749".into(),
        };
        let (_, approve) = preview(&message).unwrap();
        let data_dir = dir.path().join("must-not-exist");
        let error = run(NotifyArgs {
            command: NotifyCommand::Send {
                message,
                request_id: "demo-1".into(),
                approve,
                allow_send: false,
                dry_run: false,
                data_dir: data_dir.clone(),
            },
        })
        .await
        .unwrap_err();
        assert!(error.to_string().contains("--allow-send"));
        assert!(!data_dir.exists());
    }
    #[tokio::test]
    async fn local_receiver_checks_payload_and_delivery_states() {
        use std::io::{Read, Write};
        for (response, expected) in [
            (
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                "delivered",
            ),
            (
                "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nRetry-After: 60\r\nConnection: close\r\n\r\n",
                "rejected",
            ),
            (
                "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nhuh",
                "unknown",
            ),
            ("", "unknown"),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let receiver = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                let mut byte = [0; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let headers = String::from_utf8(request).unwrap();
                let length: usize = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|s| s.trim().parse().unwrap())
                    })
                    .unwrap();
                let mut body = vec![0; length];
                stream.read_exact(&mut body).unwrap();
                let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(payload["text"], "reviewed notice");
                assert_eq!(payload["mrkdwn"], false);
                assert_eq!(payload["unfurl_links"], false);
                stream.write_all(response.as_bytes()).unwrap();
            });
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap();
            let state = deliver(
                &client,
                format!("http://{address}/test").parse().unwrap(),
                "reviewed notice",
            )
            .await;
            receiver.join().unwrap();
            assert_eq!(state, expected);
        }
    }
}
