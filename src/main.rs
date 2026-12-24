mod capture;
mod inspect;
mod monitor;
mod qa;

use clap::{Parser, Subcommand};
use std::error::Error;

#[derive(Parser)]
#[command(
    name = "prof",
    version,
    about = "Capture, compare and replay performance evidence"
)]
struct Cli {
    /// Capture Python calls instead of sampling. Only valid before python.
    #[arg(long)]
    trace: bool,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Capture a Python script. Put profiler options before the script path.
    Python(capture::CaptureArgs),
    /// Inspect recorded QA candidates.
    Qa {
        #[command(subcommand)]
        command: qa::QaCommand,
    },
    #[command(flatten)]
    Inspect(inspect::InspectCommand),
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    if cli.trace && !matches!(cli.command, Command::Python(_)) {
        return Err("--trace requires python".into());
    }
    match cli.command {
        Command::Python(args) => {
            let code = capture::run(args, cli.trace)?;
            if code != 0 {
                std::process::exit(code)
            }
            Ok(())
        }
        Command::Inspect(command) => inspect::run(command),
        Command::Qa { command } => qa::run(command),
    }
}
