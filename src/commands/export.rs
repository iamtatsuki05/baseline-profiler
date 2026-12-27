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
        #[arg(long, value_names=["NAME", "DEVICE"], num_args=2, allow_hyphen_values=true)]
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
        if series.iter().any(|label| label.starts_with("--")) {
            return Err("--series requires both a name and a device before the next flag".into());
        }
        // Preserve paths as native arguments. Pass labels as data so the
        // Python command parser cannot reinterpret a device as an option.
        let request = serde_json::json!({
            "provider": "wandb", "project": project, "name": name, "metric": metric,
            "series": series.as_chunks::<2>().0, "dry_run": dry_run
        });
        let script = concat!(
            include_str!("../../python/baseline_profiler/export.py"),
            "\n_emit(argparse.Namespace(input=sys.argv[1], output_dir=sys.argv[2], **json.loads(sys.argv[3])))"
        );
        let output = Command::new(python)
            .args(["-I", "-B", "-c", script])
            .arg(input)
            .arg(output_dir)
            .arg(request.to_string())
            .output()?;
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
