use super::Result;
use clap::Subcommand;
use serde_json::Value;
use std::{ffi::OsString, path::PathBuf, process::Command};

#[derive(Debug, Subcommand)]
pub enum Target {
    /// Write selected local readings to a new offline Weights & Biases run.
    #[command(
        after_help = "Local export only. Omit workspace options (--server, --group, --request-id and --runs-only). Use --dry-run to preview the selection without loading W&B."
    )]
    Wandb {
        /// Single Run JSON file, never a workspace query.
        #[arg(long)]
        input: PathBuf,
        /// Explicit export alias. Does not copy the original name.
        #[arg(long)]
        name: String,
        #[arg(long)]
        project: String,
        #[arg(long)]
        output_dir: PathBuf,
        /// Select a numeric summary by name. Repeat for more values.
        #[arg(long)]
        metric: Vec<String>,
        /// Select a time series by exact name and device. Repeat for more series.
        #[arg(long, value_names=["NAME", "DEVICE"], num_args=2)]
        series: Vec<String>,
        /// Python interpreter with the optional wandb SDK. Preview needs only Python.
        #[arg(long, default_value = if cfg!(windows) { "python" } else { "python3" })]
        python: OsString,
    },
}

impl Target {
    pub(super) fn run(&self, dry_run: bool) -> Result<Value> {
        let Self::Wandb {
            input,
            name,
            project,
            output_dir,
            metric,
            series,
            python,
        } = self;
        let mut command = Command::new(python);
        command
            .args([
                "-I",
                "-B",
                "-c",
                include_str!("../../python/baseline_profiler/export.py"),
                "wandb",
            ])
            .arg("--input")
            .arg(input)
            .arg("--output-dir")
            .arg(output_dir)
            .arg(format!("--name={name}"))
            .arg(format!("--project={project}"));
        for key in metric {
            command.arg(format!("--metric={key}"));
        }
        for selector in series.as_chunks::<2>().0 {
            command.arg("--series").args(selector);
        }
        if dry_run {
            command.arg("--dry-run");
        }
        let output = command.output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(stderr
                .lines()
                .last()
                .unwrap_or("W&B export failed")
                .to_owned()
                .into());
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    }
}
