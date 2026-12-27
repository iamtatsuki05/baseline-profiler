#!/usr/bin/env python3
"""Export selected summary metrics to an offline W&B run or a local MLflow store."""

import argparse
import importlib
import json
import math
from pathlib import Path


def selected_metrics(input_path, names):
    data = json.loads(Path(input_path).read_text(encoding="utf-8"))
    if not isinstance(data, dict) or not isinstance(data.get("metrics"), dict):
        raise ValueError("input must be a Run JSON object with a metrics object")
    if not names or len(names) != len(set(names)):
        raise ValueError("select at least one metric; duplicate selections are invalid")
    result = {}
    for name in names:
        if name not in data["metrics"]:
            raise ValueError(f"metric not found: {name}")
        value = data["metrics"][name]
        if (
            isinstance(value, bool)
            or not isinstance(value, (int, float))
            or not math.isfinite(value)
        ):
            raise ValueError(f"metric must be a finite number: {name}")
        result[name] = value
    return result


def export_metrics(provider, metrics, output_dir, name, project):
    output = Path(output_dir).resolve()
    output.mkdir(parents=True, exist_ok=True)
    if provider == "wandb":
        wandb = importlib.import_module("wandb")
        # Offline is forced even if the surrounding shell requests online mode.
        run = wandb.init(
            project=project,
            name=name,
            mode="offline",
            dir=str(output),
            settings=wandb.Settings(disable_git=True, disable_code=True),
        )
        try:
            run.log(metrics, step=0)
            run.summary.update(metrics)
            result = {"run_id": run.id, "directory": run.dir}
        finally:
            run.finish()
    elif provider == "mlflow":
        tracking = importlib.import_module("mlflow.tracking")
        # Supplying this URI avoids ambient tracking-server and registry configuration.
        client = tracking.MlflowClient(tracking_uri=output.as_uri(), registry_uri=output.as_uri())
        experiment = client.get_experiment_by_name(project)
        experiment_id = (
            experiment.experiment_id
            if experiment
            else client.create_experiment(
                project, artifact_location=(output / "artifacts").as_uri()
            )
        )
        run = client.create_run(experiment_id, tags={"mlflow.runName": name})
        try:
            for key, value in metrics.items():
                client.log_metric(run.info.run_id, key, value, step=0)
            client.set_terminated(run.info.run_id, status="FINISHED")
        except Exception:
            client.set_terminated(run.info.run_id, status="FAILED")
            raise
        result = {"run_id": run.info.run_id, "directory": str(output)}
    else:
        raise ValueError("provider must be wandb or mlflow")
    return {
        "schema": 1,
        "provider": provider,
        "mode": "local",
        "metrics": sorted(metrics),
        **result,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("provider", choices=["wandb", "mlflow"])
    parser.add_argument("--input", required=True, type=Path)
    parser.add_argument(
        "--metric", required=True, action="append", help="Repeat to explicitly select metrics"
    )
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument(
        "--name", required=True, help="Explicit export alias; original run names are not copied"
    )
    parser.add_argument("--project", required=True, help="Local project/experiment name")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Print selected values without importing optional packages",
    )
    args = parser.parse_args(argv)
    try:
        metrics = selected_metrics(args.input, args.metric)
        if args.dry_run:
            result = {
                "schema": 1,
                "provider": args.provider,
                "mode": "dry_run",
                "metrics": metrics,
                "name": args.name,
                "project": args.project,
            }
        else:
            result = export_metrics(
                args.provider, metrics, args.output_dir, args.name, args.project
            )
    except (ValueError, KeyError, OSError, ImportError) as error:
        parser.exit(2, f"export failed: {error}\n")
    print(json.dumps(result, allow_nan=False))


if __name__ == "__main__":
    main()
