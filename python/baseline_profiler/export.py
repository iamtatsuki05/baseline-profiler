#!/usr/bin/env python3
"""Export selected metrics to an offline W&B run or a local MLflow store."""

import argparse
import contextlib
import heapq
import importlib
import json
import math
import os
import sys
import tempfile
from pathlib import Path

MAX_SAFE_INTEGER = 9007199254740991


def _finite_number(value):
    try:
        return (
            not isinstance(value, bool) and isinstance(value, (int, float)) and math.isfinite(value)
        )
    except OverflowError:
        return False


def _text(value):
    return isinstance(value, str) and all(character.isprintable() for character in value)


def _summary_metrics(data, names):
    if not isinstance(data, dict) or not isinstance(data.get("metrics"), dict):
        raise ValueError("input must be a Run JSON object with a metrics object")
    if len(names) != len(set(names)):
        raise ValueError("duplicate metric selections are invalid")
    result = {}
    for name in names:
        if name not in data["metrics"]:
            raise ValueError(f"metric not found: {name}")
        value = data["metrics"][name]
        if not _finite_number(value):
            raise ValueError(f"metric must be a finite number: {name}")
        result[name] = value
    return result


def selected_metrics(input_path, names):
    if not names:
        raise ValueError("select at least one metric")
    data = json.loads(Path(input_path).read_text(encoding="utf-8"))
    return _summary_metrics(data, names)


def selected_data(input_path, names, selectors):
    """Return only explicitly selected summary values and ordered series point arrays."""
    if not names and not selectors:
        raise ValueError("select at least one metric or series")
    data = json.loads(Path(input_path).read_text(encoding="utf-8"))
    metrics = _summary_metrics(data, names)
    if not selectors:
        return metrics, []
    selections = [tuple(selector) for selector in selectors]
    if any(len(selector) != 2 for selector in selections) or len(selections) != len(
        set(selections)
    ):
        raise ValueError("select each series by a unique name and device pair")
    profile = data.get("profile")
    if not isinstance(profile, dict) or not isinstance(profile.get("series"), list):
        raise ValueError("input must have a profile.series array")
    wanted = set(selections)
    found = {}
    for series in profile["series"]:
        if not isinstance(series, dict):
            raise ValueError("profile.series entries must be objects")
        name, device = series.get("name"), series.get("device")
        if not isinstance(name, str) or not isinstance(device, str):
            raise ValueError("series names and devices must be strings")
        identity = (name, device)
        if identity not in wanted:
            continue
        if identity in found:
            raise ValueError(f"ambiguous series selection: {name}, {device}")
        unit = series.get("unit")
        if not name or not all(_text(text) and "*" not in text for text in (name, device, unit)):
            raise ValueError(
                "selected series names, devices and units must be printable strings without '*'"
            )
        points = series.get("points")
        if not isinstance(points, list) or not points:
            raise ValueError(f"selected series must contain points: {name}, {device}")
        previous = -1
        for point in points:
            if not isinstance(point, list) or len(point) != 2:
                raise ValueError("series points must be [relative_ns, value] pairs")
            timestamp, value = point
            if (
                isinstance(timestamp, bool)
                or not isinstance(timestamp, int)
                or not previous <= timestamp <= MAX_SAFE_INTEGER
                or timestamp < 0
            ):
                raise ValueError("series timestamps must be ordered nonnegative JSON-safe integers")
            if not _finite_number(value):
                raise ValueError("series values must be finite numbers")
            previous = timestamp
        if "duration_ns" in profile:
            duration = profile["duration_ns"]
            if (
                isinstance(duration, bool)
                or not isinstance(duration, int)
                or not 0 <= duration <= MAX_SAFE_INTEGER
                or previous > duration
            ):
                raise ValueError("selected series timestamps must be within profile.duration_ns")
        found[identity] = {
            "name": name,
            "device": device,
            "unit": unit,
            "key": f"series/{name}/{device} [{unit}]",
            "points": points,
        }
    missing = wanted - found.keys()
    if missing:
        raise ValueError(f"series not found: {sorted(missing)}")
    return metrics, [found[identity] for identity in selections]


def _validate_wandb_keys(metrics, series):
    keys = set(metrics)
    if any(not _text(key) or not key or key.startswith("_") or key == "elapsed_ns" for key in keys):
        raise ValueError("W&B metric names must be printable and cannot use reserved keys")
    for item in series:
        if item["key"] in keys:
            raise ValueError(f"W&B metric name collision: {item['key']}")
        keys.add(item["key"])


def series_preview(series):
    return [
        {
            "name": item["name"],
            "device": item["device"],
            "unit": item["unit"],
            "key": item["key"],
            "point_count": len(item["points"]),
            "start_ns": item["points"][0][0],
            "end_ns": item["points"][-1][0],
        }
        for item in series
    ]


def _series_rows(series):
    heap = [(item["points"][0][0], index, 0) for index, item in enumerate(series)]
    heapq.heapify(heap)
    while heap:
        timestamp = heap[0][0]
        row = {"elapsed_ns": timestamp}
        pending = []
        while heap and heap[0][0] == timestamp:
            _, index, offset = heapq.heappop(heap)
            item = series[index]
            row[item["key"]] = item["points"][offset][1]
            offset += 1
            if offset < len(item["points"]):
                pending.append((item["points"][offset][0], index, offset))
        # Reinsert after the row so repeated observations from one series are retained.
        for point in pending:
            heapq.heappush(heap, point)
        yield row


def log_wandb(run, input_path, *, metrics=(), series=()):
    """Append selected data to a caller-owned W&B Run, which may be online."""
    values, traces = selected_data(input_path, metrics, series)
    _validate_wandb_keys(values, traces)
    _log_wandb(run, values, traces, prefix="profiler/")


def _log_wandb(run, metrics, series, *, prefix):
    step = 0

    def log(row):
        nonlocal step
        if prefix:
            # Let the active run own its step counter.
            run.log({prefix + key: value for key, value in row.items()})
        else:
            run.log(row, step=step)
            step += 1

    if metrics:
        log(metrics)
        run.summary.update({prefix + key: value for key, value in metrics.items()})
    if series:
        axis = prefix + "elapsed_ns"
        run.define_metric(axis)
        for item in series:
            run.define_metric(prefix + item["key"], step_metric=axis)
        for row in _series_rows(series):
            log(row)


def export_metrics(provider, metrics, output_dir, name, project, series=()):
    """Write a CLI export in a standalone process. Use log_wandb within an application."""
    if provider not in ("wandb", "mlflow"):
        raise ValueError("provider must be wandb or mlflow")
    if provider == "mlflow" and series:
        raise ValueError("series export is only supported for wandb")
    if provider == "wandb":
        _validate_wandb_keys(metrics, series)
    output = Path(output_dir).resolve()
    if provider == "wandb":
        with _offline_context(), contextlib.redirect_stdout(sys.stderr):
            wandb = importlib.import_module("wandb")
            if wandb.run is not None:
                raise ValueError("finish the active W&B run before exporting")
            output.mkdir(parents=True, exist_ok=True)
            # Offline is forced even if the surrounding shell requests online mode.
            run = wandb.init(
                project=project,
                name=name,
                mode="offline",
                dir=str(output),
                settings=wandb.Settings(
                    disable_git=True,
                    disable_code=True,
                    x_disable_stats=True,
                    x_disable_meta=True,
                    disable_job_creation=True,
                    console="off",
                ),
            )
            try:
                _log_wandb(run, metrics, series, prefix="")
                result = {"run_id": run.id, "directory": run.dir}
            except BaseException:
                run.finish(exit_code=1)
                raise
            else:
                run.finish()
    else:
        output.mkdir(parents=True, exist_ok=True)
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
    result = {
        "schema": 1,
        "provider": provider,
        "mode": "local",
        "metrics": sorted(metrics),
        **result,
    }
    if series:
        result["series"] = series_preview(series)
    return result


@contextlib.contextmanager
def _offline_context():
    # The SDK reads sweep IDs, service handles and config-defaults.yaml even
    # with mode="offline". Do not change the context for log_wandb.
    original = {k: v for k, v in os.environ.items() if k.upper().startswith("WANDB_")}
    cwd = Path.cwd()
    argv = sys.argv
    with tempfile.TemporaryDirectory(prefix="prof-wandb-") as scratch:
        try:
            for key in original:
                del os.environ[key]
            os.environ.update(WANDB_MODE="offline", WANDB_CONFIG_DIR=scratch)
            sys.argv = argv[:1]
            os.chdir(scratch)
            yield
        finally:
            sys.argv = argv
            os.chdir(cwd)
            for key in list(os.environ):
                if key.upper().startswith("WANDB_"):
                    del os.environ[key]
            os.environ.update(original)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("provider", choices=["wandb", "mlflow"])
    parser.add_argument("--input", required=True, type=Path)
    parser.add_argument(
        "--metric", action="append", default=[], help="Repeat to select summary metrics"
    )
    parser.add_argument(
        "--series",
        nargs=2,
        action="append",
        default=[],
        metavar=("NAME", "DEVICE"),
        help="Repeat to select W&B time series by exact name and device",
    )
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument(
        "--name", required=True, help="Explicit export alias; original run names are not copied"
    )
    parser.add_argument("--project", required=True, help="Local project/experiment name")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Print selected values and series counts/timing without importing optional packages",
    )
    _emit(parser.parse_args(argv))


def _emit(args):
    try:
        if args.provider == "mlflow" and args.series:
            raise ValueError("--series is only supported for wandb")
        metrics, series = selected_data(args.input, args.metric, args.series)
        if args.provider == "wandb":
            _validate_wandb_keys(metrics, series)
        if args.dry_run:
            result = {
                "schema": 1,
                "provider": args.provider,
                "mode": "dry_run",
                "metrics": metrics,
                "name": args.name,
                "project": args.project,
            }
            if series:
                result["series"] = series_preview(series)
        else:
            try:
                result = export_metrics(
                    args.provider, metrics, args.output_dir, args.name, args.project, series
                )
            except ImportError:
                raise
            except Exception as error:
                # SDK exceptions can contain connection details and secrets.
                raise ValueError(
                    f"{args.provider} export failed ({type(error).__name__})"
                ) from None
    except (ValueError, KeyError, OSError, ImportError) as error:
        print(f"export failed: {error}", file=sys.stderr)
        raise SystemExit(2) from None
    print(json.dumps(result, allow_nan=False))
