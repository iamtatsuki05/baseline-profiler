mod agent;
mod api;
mod assets;
mod capture;
mod commands;
mod inspect;
mod launch;
mod metadata;
mod model;
mod monitor;
mod native;
mod notify;
mod qa;
mod store;
#[cfg(test)]
mod tests;
mod torchrun;
mod v2;

use clap::{Parser, Subcommand};
use std::{error::Error, net::Ipv4Addr, path::PathBuf};

#[derive(Parser)]
#[command(
    name = "prof",
    version,
    about = "Capture, compare and replay performance evidence"
)]
struct Cli {
    /// Capture Python calls instead of sampling. Only valid before run, python or torchrun.
    #[arg(long)]
    trace: bool,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Start a loopback workspace. Use a TLS proxy for remote access.
    Serve {
        /// Maximum profile size accepted per run, in MiB.
        #[arg(long, default_value_t=4, value_parser=clap::value_parser!(u32).range(4..=64))]
        max_profile_mib: u32,
        #[arg(long, default_value_t = 8787)]
        port: u16,
        #[arg(long, default_value = ".prof")]
        data_dir: PathBuf,
    },
    /// Back up and migrate a stopped v1 workspace.
    Migrate {
        #[arg(long, default_value = ".prof")]
        data_dir: PathBuf,
    },
    /// View a private Run file in the browser without registering it.
    View {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value_t = 0)]
        port: u16,
    },
    /// Capture a Python script. Put profiler options before the script path.
    Python(capture::CaptureArgs),
    /// Capture each torchrun worker without changing the training script.
    Torchrun(torchrun::Args),
    #[command(hide = true)]
    TorchrunWorker(torchrun::WorkerArgs),
    /// Trace a Cargo program and the Rust dependencies compiled with it.
    Cargo(native::Args),
    /// Inspect recorded QA candidates.
    Qa {
        #[command(subcommand)]
        command: qa::QaCommand,
    },
    /// Preview or explicitly send a Slack notification.
    Notify(notify::NotifyArgs),
    #[command(flatten)]
    Server(commands::ServerCommand),
    #[command(flatten)]
    Inspect(inspect::InspectCommand),
    #[command(flatten)]
    Agent(agent::AgentCommand),
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<(), Box<dyn Error>> {
    if let Some(code) = native::internal()? {
        std::process::exit(code);
    }
    let cli = Cli::parse();
    if cli.trace
        && !matches!(
            cli.command,
            Command::Python(_)
                | Command::Torchrun(_)
                | Command::TorchrunWorker(_)
                | Command::Server(commands::ServerCommand::Run { command: None, .. })
        )
    {
        return Err("--trace requires run, python or torchrun".into());
    }
    match cli.command {
        Command::Torchrun(args) => std::process::exit(torchrun::run(args, cli.trace)?),
        Command::TorchrunWorker(args) => std::process::exit(torchrun::worker(args, cli.trace)?),
        Command::Cargo(args) => std::process::exit(native::run(args)?),
        Command::Python(args) => {
            let code = capture::run(args, cli.trace)?;
            if code != 0 {
                std::process::exit(code)
            }
            Ok(())
        }
        Command::Migrate { data_dir } => store::Store::migrate(&data_dir),
        Command::View { input, port } => assets::view(input, port).await,
        Command::Server(commands::ServerCommand::Run {
            connection,
            command,
            capture,
        }) => {
            if command.is_some() {
                if capture.supplied() {
                    return Err(
                        "capture options cannot be used with a run server subcommand".into(),
                    );
                }
                commands::run(commands::ServerCommand::Run {
                    connection,
                    command,
                    capture,
                })
                .await
            } else {
                if connection.json
                    || connection.dry_run
                    || connection.server.is_some()
                    || connection.request_id.is_some()
                {
                    return Err("server options cannot be used with local capture".into());
                }
                std::process::exit(launch::run(capture, cli.trace)?);
            }
        }
        Command::Server(command) => commands::run(command).await,
        Command::Inspect(command) => inspect::run(command),
        Command::Agent(command) => agent::run(command),
        Command::Qa { command } => qa::run(command),
        Command::Notify(args) => notify::run(args).await,
        Command::Serve {
            port,
            data_dir,
            max_profile_mib,
        } => {
            let db = store::Store::open(&data_dir)?;
            let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
            eprintln!(
                "prof  http://{}\nAdmin key file  {}",
                listener.local_addr()?,
                data_dir.join("admin.key").display()
            );
            serve(
                listener,
                api::router_with_limit(
                    db,
                    api::ProfileLimit(max_profile_mib as usize * 1024 * 1024),
                ),
            )
            .await
        }
    }
}
async fn serve(listener: tokio::net::TcpListener, app: axum::Router) -> Result<(), Box<dyn Error>> {
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
