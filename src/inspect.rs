use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, error::Error, fs::File, io::Read, path::PathBuf};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const SUMMARY_COVERAGE: &str = "Hotspots use the collector summary of completed calls across the capture, including calls omitted from the retained timeline. Incomplete calls and lost transitions limit coverage. Calls, explain, and source resolve use retained events only; absent parents or children do not establish root or leaf calls. Dropped counts omitted timeline transitions, including intentional compaction and lost transitions, not omitted calls. Inclusive durations overlap and are not wall time or CPU utilization. Uninstrumented native/GPU work is not reconstructed.";
const MAX_INPUT: u64 = 64 * 1024 * 1024;
const COVERAGE: &str = "Recorded events only; missing native/GPU work and dropped events are not reconstructed. Inclusive times can overlap and must not be summed as wall time. Self time subtracts recorded direct children on the same thread, not CPU utilization.";

#[derive(Debug, Args)]
pub struct Input {
    /// Local Run JSON, array of runs, or server rows containing `run`.
    #[arg(long)]
    input: PathBuf,
    /// Zero-based run index in an array or `runs` wrapper.
    #[arg(long, default_value_t = 0)]
    run_index: usize,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Subcommand)]
pub enum InspectCommand {
    /// Rank recorded functions by duration (sample count in sample mode).
    Hotspots {
        #[command(flatten)]
        input: Input,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
    },
    /// List recorded call events in chronological order.
    Calls {
        #[command(flatten)]
        input: Input,
        /// Restrict the list to direct children of this event.
        #[arg(long)]
        parent: Option<u64>,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
    },
    /// Inspect one event and its recorded relationships.
    Explain {
        #[command(flatten)]
        input: Input,
        #[arg(long)]
        event: u64,
    },
    /// Resolve recorded locations or explicitly show captured source text.
    Source {
        #[command(subcommand)]
        command: SourceCommand,
    },
    /// List async task lifetimes and the time spent inside and outside polls.
    Tasks {
        #[command(flatten)]
        input: Input,
        /// Return a single task by ID.
        #[arg(long)]
        task: Option<u64>,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
    },
    /// Summarize recorded system time series; does not sample the current host.
    System {
        #[command(flatten)]
        input: Input,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
    },
}

#[derive(Debug, Subcommand)]
pub enum SourceCommand {
    /// Show only source captured in this profile, never read a host path.
    Show {
        #[command(flatten)]
        input: Input,
        #[arg(long)]
        file: String,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        line: u32,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=200))]
        lines: u32,
    },
    /// Resolve an event's callsite and definition without showing source bodies.
    Resolve {
        #[command(flatten)]
        input: Input,
        #[arg(long)]
        event: u64,
    },
}

#[derive(Debug, Deserialize)]
struct Profile {
    schema: u32,
    duration_ns: u64,
    mode: String,
    events: Vec<Event>,
    collector: Option<String>,
    summary: Option<Summary>,
    sample_summary: Option<SampleSummary>,
    tasks: Option<Vec<Task>>,
    task_summary: Option<TaskCounts>,
    sources: BTreeMap<String, String>,
    series: Vec<Series>,
    gpu_observation: Option<crate::monitor::GpuObservation>,
    dropped: u64,
}

#[derive(Debug, Deserialize)]
struct SampleSummary {
    total_frames: u64,
    functions: Vec<ObservedFunction>,
}

#[derive(Debug, Deserialize)]
struct ObservedFunction {
    name: String,
    file: String,
    line: u32,
    recorded_count: u64,
}

#[derive(Debug, Deserialize)]
struct Summary {
    total_calls: u64,
    incomplete_calls: u64,
    threads: u64,
    lost_transitions: u64,
    functions: Vec<FunctionSummary>,
}

#[derive(Debug, Deserialize)]
struct FunctionSummary {
    name: String,
    file: String,
    line: u32,
    recorded_count: u64,
    inclusive_ns: u64,
    self_ns: u64,
}

#[derive(Debug, Deserialize, Serialize)]
struct TaskCounts {
    total_tasks: u64,
    completed: u64,
    cancelled: u64,
    panicked: u64,
}

#[derive(Debug, Deserialize, Serialize)]
struct Task {
    id: u64,
    parent: Option<u64>,
    name: String,
    file: String,
    line: u32,
    start_ns: u64,
    duration_ns: u64,
    busy_ns: u64,
    polls: u64,
    state: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct Event {
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    complete: Option<bool>,
    id: u64,
    parent: Option<u64>,
    name: String,
    file: String,
    line: u32,
    start_ns: u64,
    duration_ns: u64,
    thread: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    definition_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    definition_line: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct Series {
    name: String,
    unit: String,
    device: String,
    points: Vec<(u64, f64)>,
}

fn parse(bytes: &[u8], index: usize) -> Result<Profile> {
    let value: Value = serde_json::from_slice(bytes)?;
    let mut rows = crate::model::run_entries(value)?;
    let row = rows.get_mut(index).ok_or("run index is out of range")?;
    let run = if row.get("run").is_some() {
        &mut row["run"]
    } else {
        row
    };
    let profile: Profile = serde_json::from_value(
        run.get_mut("profile")
            .ok_or("selected run has no profile")?
            .take(),
    )?;
    validate(&profile)?;
    Ok(profile)
}

fn validate_parents<T>(
    rows: &[T],
    id: impl Fn(&T) -> u64,
    parent: impl Fn(&T) -> Option<u64>,
) -> Result<BTreeMap<u64, usize>> {
    let mut ids = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        if ids.insert(id(row), i).is_some() {
            return Err("duplicate ID".into());
        }
    }
    let mut visited = vec![0u8; rows.len()];
    for start in 0..rows.len() {
        let mut path = Vec::new();
        let mut current = Some(start);
        while let Some(i) = current {
            match visited[i] {
                2 => break,
                1 => return Err("cyclic parent relationship".into()),
                _ => {}
            }
            visited[i] = 1;
            path.push(i);
            current = parent(&rows[i])
                .map(|id| ids.get(&id).copied().ok_or("unknown parent ID"))
                .transpose()?;
        }
        for i in path {
            visited[i] = 2;
        }
    }
    Ok(ids)
}

fn validate(profile: &Profile) -> Result<()> {
    if profile.schema != 1 || !matches!(profile.mode.as_str(), "trace" | "sample" | "spans") {
        return Err("unsupported profile schema or mode".into());
    }
    if let Some(summary) = &profile.summary {
        validate_summary(profile, summary)?;
    }
    if let Some(samples) = &profile.sample_summary {
        if profile.mode != "sample"
            || profile.collector.as_deref() != Some("python-current-frames")
            || samples.total_frames > MAX_SAFE_INTEGER
            || profile.summary.is_some()
        {
            return Err("invalid sample summary collector or totals".into());
        }
        let mut keys = std::collections::BTreeSet::new();
        let mut remaining = samples.total_frames;
        for f in &samples.functions {
            if f.line == 0
                || f.recorded_count == 0
                || f.recorded_count > remaining
                || f.name.len() > 4096
                || f.file.len() > 4096
                || !keys.insert((&f.name, &f.file, f.line))
            {
                return Err("invalid observed function".into());
            }
            remaining -= f.recorded_count;
        }
        let retained = profile
            .events
            .iter()
            .filter(|e| matches!(e.kind.as_deref(), None | Some("sample")))
            .count();
        if remaining != 0 || retained as u64 > samples.total_frames {
            return Err("sample totals do not match observations".into());
        }
    }
    validate_parents(&profile.events, |e| e.id, |e| e.parent)?;
    let tasks = profile.tasks.as_deref().unwrap_or_default();
    let task_ids = validate_parents(tasks, |t| t.id, |t| t.parent)?;
    if let Some(s) = &profile.task_summary {
        let retained = |status: &str| tasks.iter().filter(|t| t.state == status).count() as u64;
        if profile.collector.as_deref() != Some("rust-instrumented")
            || profile.mode != "spans"
            || s.total_tasks > MAX_SAFE_INTEGER
            || s.completed
                .checked_add(s.cancelled)
                .and_then(|n| n.checked_add(s.panicked))
                != Some(s.total_tasks)
            || retained("completed") > s.completed
            || retained("panicked") > s.panicked
            || retained("cancelled") > s.cancelled
        {
            return Err("invalid async task counts".into());
        }
    }
    for task in tasks {
        if !matches!(task.state.as_str(), "completed" | "cancelled" | "panicked")
            || task.line == 0
            || task.name.len() > 4096
            || task.file.len() > 4096
            || task.busy_ns > task.duration_ns
            || (task.polls == 0 && task.busy_ns != 0)
            || task
                .start_ns
                .checked_add(task.duration_ns)
                .is_none_or(|end| end > profile.duration_ns)
        {
            return Err("invalid task record".into());
        }
    }
    for event in &profile.events {
        if event.name.len() > 4096
            || event.file.len() > 4096
            || event
                .definition_file
                .as_ref()
                .is_some_and(|file| file.len() > 4096)
            || event.line == 0
            || event.definition_line == Some(0)
            || event
                .start_ns
                .checked_add(event.duration_ns)
                .is_none_or(|end| end > profile.duration_ns)
        {
            return Err("invalid event line or time interval".into());
        }
        if let Some(id) = event.task_id {
            let task = &tasks[*task_ids.get(&id).ok_or("unknown task ID")?];
            if event.start_ns < task.start_ns
                || event.start_ns + event.duration_ns > task.start_ns + task.duration_ns
            {
                return Err("event lies outside its task".into());
            }
        }
    }
    if let Some(gpu) = &profile.gpu_observation
        && (gpu.error_count > MAX_SAFE_INTEGER
            || gpu
                .last_success_ns
                .is_some_and(|t| t > profile.duration_ns || t > MAX_SAFE_INTEGER))
    {
        return Err("invalid GPU observation timestamp or count".into());
    }
    for series in &profile.series {
        if series.name.len() > 4096
            || series.unit.len() > 4096
            || series.device.len() > 4096
            || series
                .points
                .iter()
                .any(|(time, value)| *time > profile.duration_ns || !value.is_finite())
        {
            return Err("invalid system series point".into());
        }
    }
    Ok(())
}

fn validate_summary(profile: &Profile, summary: &Summary) -> Result<()> {
    if !matches!(
        (profile.collector.as_deref(), profile.mode.as_str()),
        (Some("rust-llvm" | "python-sys.setprofile"), "trace")
            | (
                Some("rust-instrumented" | "rust-explicit-spans" | "python-explicit-spans"),
                "spans"
            )
    ) {
        return Err("unsupported summary collector or mode".into());
    }
    if [
        summary.total_calls,
        summary.incomplete_calls,
        summary.threads,
        summary.lost_transitions,
        profile.dropped,
        profile.duration_ns,
    ]
    .into_iter()
    .any(|value| value > MAX_SAFE_INTEGER)
        || summary.lost_transitions > profile.dropped
        || (summary.total_calls > 0 && summary.threads == 0)
        || summary.threads > summary.total_calls
        || profile.events.len() as u64 > summary.total_calls
    {
        return Err("invalid summary totals or unsafe integer".into());
    }
    let mut completed = 0u64;
    let mut keys = std::collections::BTreeSet::new();
    for function in &summary.functions {
        if function.name.len() > 4096
            || function.file.len() > 4096
            || function.line == 0
            || function.recorded_count == 0
            || [
                function.recorded_count,
                function.inclusive_ns,
                function.self_ns,
            ]
            .into_iter()
            .any(|value| value > MAX_SAFE_INTEGER)
            || function.self_ns > function.inclusive_ns
            || !keys.insert((&function.name, &function.file, function.line))
        {
            return Err("invalid summary function".into());
        }
        completed = completed
            .checked_add(function.recorded_count)
            .ok_or("summary call count overflow")?;
    }
    if completed.checked_add(summary.incomplete_calls) != Some(summary.total_calls) {
        return Err("summary completed and incomplete counts do not equal total_calls".into());
    }
    let retained_threads: std::collections::BTreeSet<_> =
        profile.events.iter().map(|event| event.thread).collect();
    let retained_incomplete = profile
        .events
        .iter()
        .filter(|event| event.complete == Some(false))
        .count() as u64;
    if retained_threads.len() as u64 > summary.threads
        || retained_incomplete > summary.incomplete_calls
        || profile.events.len() as u64 - retained_incomplete > completed
    {
        return Err("retained timeline exceeds summary counts".into());
    }
    Ok(())
}

fn load(input: &Input) -> Result<Profile> {
    let mut bytes = Vec::new();
    File::open(&input.input)?
        .take(MAX_INPUT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT {
        return Err("input exceeds 64 MiB limit".into());
    }
    parse(&bytes, input.run_index)
}

fn event(profile: &Profile, id: u64) -> Result<&Event> {
    profile
        .events
        .iter()
        .find(|event| event.id == id)
        .ok_or_else(|| format!("event {id} was not recorded").into())
}

fn self_times(profile: &Profile) -> BTreeMap<u64, u64> {
    let mut children: BTreeMap<u64, Vec<&Event>> = BTreeMap::new();
    for event in &profile.events {
        if let Some(parent) = event.parent {
            children.entry(parent).or_default().push(event);
        }
    }
    profile
        .events
        .iter()
        .map(|event| {
            let end = event.start_ns + event.duration_ns;
            let mut ranges: Vec<_> = children
                .get(&event.id)
                .into_iter()
                .flatten()
                .filter(|child| child.thread == event.thread)
                .map(|child| {
                    (
                        child.start_ns.max(event.start_ns),
                        (child.start_ns + child.duration_ns).min(end),
                    )
                })
                .filter(|(start, end)| start < end)
                .collect();
            ranges.sort_unstable();
            let mut cursor = event.start_ns;
            let mut covered = 0;
            for (start, end) in ranges {
                covered += end.saturating_sub(start.max(cursor));
                cursor = cursor.max(end);
            }
            (event.id, event.duration_ns - covered)
        })
        .collect()
}

fn base(profile: &Profile, command: &str) -> Value {
    let mut out = json!({"command":command,"schema":1,"mode":profile.mode,"duration_ns":profile.duration_ns,
        "recorded_events":profile.events.len(),"dropped_events":profile.dropped,"coverage":COVERAGE});
    if let Some(summary) = &profile.summary {
        out["coverage"] = json!(SUMMARY_COVERAGE);
        out["capture_counts"] = json!({
            "total_calls":summary.total_calls,
            "completed_calls":summary.total_calls-summary.incomplete_calls,
            "incomplete_calls":summary.incomplete_calls,
            "threads":summary.threads,
            "lost_transitions":summary.lost_transitions,
            "retained_timeline_events":profile.events.len(),
            "omitted_timeline_transitions":profile.dropped
        });
    }
    if let Some(summary) = &profile.task_summary {
        out["task_summary"] = json!(summary);
    }
    if let Some(samples) = &profile.sample_summary {
        out["capture_counts"] = json!({
            "total_frames":samples.total_frames,
            "retained_timeline_events":profile.events.len()
        });
        out["coverage"] = json!(
            "Observed frames across the run. Frame counts are neither invocations nor measured durations. The timeline can be compacted."
        );
    }
    out
}

fn hotspots(profile: &Profile, limit: usize) -> Value {
    let mut groups: BTreeMap<(&str, &str, u32), (u64, u128, u128)> = BTreeMap::new();
    let mut omitted = 0;
    if let Some(summary) = &profile.summary {
        for function in &summary.functions {
            groups.insert(
                (&function.name, &function.file, function.line),
                (
                    function.recorded_count,
                    function.inclusive_ns as u128,
                    function.self_ns as u128,
                ),
            );
        }
        omitted = summary.incomplete_calls as usize;
    } else if let Some(samples) = &profile.sample_summary {
        for f in &samples.functions {
            groups.insert((&f.name, &f.file, f.line), (f.recorded_count, 0, 0));
        }
    } else {
        let own = self_times(profile);
        for event in &profile.events {
            if event.complete == Some(false)
                || (profile.mode == "sample"
                    && !matches!(event.kind.as_deref(), None | Some("sample")))
            {
                omitted += 1;
                continue;
            }
            let (file, line) = event
                .definition_file
                .as_deref()
                .zip(event.definition_line)
                .unwrap_or((&event.file, event.line));
            let group = groups.entry((&event.name, file, line)).or_default();
            group.0 += 1;
            group.1 += event.duration_ns as u128;
            group.2 += own[&event.id] as u128;
        }
    }
    let mut rows: Vec<_> = groups.into_iter().collect();
    rows.sort_by(|a, b| {
        if profile.mode == "sample" {
            b.1.0.cmp(&a.1.0).then(a.0.cmp(&b.0))
        } else {
            b.1.1.cmp(&a.1.1).then(a.0.cmp(&b.0))
        }
    });
    let mut out = base(profile, "hotspots");
    out["ranking"] = json!(if profile.mode == "sample" {
        "sample_count"
    } else {
        "inclusive_ns"
    });
    out["aggregation_source"] = json!(if profile.summary.is_some() {
        "summary"
    } else if profile.sample_summary.is_some() {
        "sample_summary"
    } else {
        "retained_events"
    });
    out["count_meaning"] = json!(if profile.summary.is_some() {
        "Completed calls in the collector summary, including calls omitted from the retained timeline."
    } else if profile.mode == "sample" {
        "Recorded samples, not invocation count. Zero sample durations do not measure elapsed function time."
    } else {
        "Recorded call or span events, not unrecorded invocations."
    });
    out["excluded_events"] = json!(omitted);
    out["total_groups"] = json!(rows.len());
    out["truncated"] = json!(rows.len() > limit);
    out["rows"] = Value::Array(rows.into_iter().take(limit).map(|((name,file,line),(count,inclusive,own))| {
        json!({"name":name,"file":file,"line":line,"recorded_count":count,"inclusive_ns":(profile.mode!="sample").then(||inclusive.to_string()),"self_ns":(profile.summary.is_some() || (profile.mode!="sample" && profile.dropped==0 && omitted==0)).then(||own.to_string())})
    }).collect());
    out
}

fn resolve(profile: &Profile, event: &Event) -> Value {
    json!({"event":event.id,"callsite":{"file":event.file,"line":event.line,"captured":profile.sources.contains_key(&event.file)},
        "definition":event.definition_file.as_ref().map(|file| json!({"file":file,"line":event.definition_line,"captured":profile.sources.contains_key(file)}))})
}

fn report(command: &InspectCommand, profile: &Profile) -> Result<Value> {
    Ok(match command {
        InspectCommand::Hotspots { limit, .. } => hotspots(profile, *limit as usize),
        InspectCommand::Calls { parent, limit, .. } => {
            if let Some(id) = parent {
                event(profile, *id)?;
            }
            let mut rows: Vec<_> = profile
                .events
                .iter()
                .filter(|event| parent.is_none() || event.parent == *parent)
                .collect();
            rows.sort_by_key(|event| (event.start_ns, event.id));
            let mut out = base(profile, "calls");
            out["total_matches"] = json!(rows.len());
            out["truncated"] = json!(rows.len() > *limit as usize);
            out["events"] = json!(rows.into_iter().take(*limit as usize).collect::<Vec<_>>());
            out
        }
        InspectCommand::Explain { event: id, .. } => {
            let selected = event(profile, *id)?;
            let children: Vec<_> = profile
                .events
                .iter()
                .filter(|e| e.parent == Some(*id))
                .map(|e| e.id)
                .collect();
            let mut out = base(profile, "explain");
            out["event"] = json!(selected);
            out["self_ns"] = json!(
                (profile.mode != "sample"
                    && profile.dropped == 0
                    && !profile.events.iter().any(|e| e.complete == Some(false)))
                .then(|| self_times(profile)[id])
            );
            out["parent_event"] = selected
                .parent
                .map(|id| event(profile, id).map(|e| json!(e)))
                .transpose()?
                .unwrap_or(Value::Null);
            out["child_count"] = json!(children.len());
            out["child_ids"] = json!(children.iter().take(100).collect::<Vec<_>>());
            out["children_truncated"] = json!(children.len() > 100);
            out["source"] = resolve(profile, selected);
            out
        }
        InspectCommand::Source {
            command: SourceCommand::Resolve { event: id, .. },
        } => {
            let mut out = base(profile, "source resolve");
            out["source"] = resolve(profile, event(profile, *id)?);
            out
        }
        InspectCommand::Source {
            command: SourceCommand::Show {
                file, line, lines, ..
            },
        } => {
            let source = profile
                .sources
                .get(file)
                .ok_or("source body was not captured for this file")?;
            let total = source.lines().count();
            if *line as usize > total {
                return Err("source line is out of range".into());
            }
            let mut out = base(profile, "source show");
            out["file"] = json!(file);
            out["total_lines"] = json!(total);
            out["lines"] = json!(source.lines().enumerate().skip(*line as usize - 1).take(*lines as usize)
                .map(|(i,text)| json!({"line":i+1,"text":text.chars().take(4096).collect::<String>(),"truncated":text.chars().count()>4096})).collect::<Vec<_>>());
            out
        }
        InspectCommand::Tasks { task, limit, .. } => {
            let tasks = profile.tasks.as_deref().unwrap_or_default();
            let mut first = BTreeMap::new();
            for event in &profile.events {
                if let Some(id) = event.task_id {
                    let when = (event.start_ns, event.id);
                    first
                        .entry(id)
                        .and_modify(|v: &mut (u64, u64)| *v = (*v).min(when))
                        .or_insert(when);
                }
            }
            let mut out = base(profile, "tasks");
            let rows = tasks
                .iter()
                .filter(|t| task.is_none_or(|id| id == t.id))
                .take(*limit as usize)
                .map(|t| {
                    let mut row = json!(t);
                    row["outside_poll_ns"] = json!(t.duration_ns - t.busy_ns);
                    row["first_event"] = json!(first.get(&t.id).map(|v| v.1));
                    row
                })
                .collect::<Vec<_>>();
            if task.is_some() && rows.is_empty() {
                return Err("unknown task ID".into());
            }
            let total = profile
                .task_summary
                .as_ref()
                .map_or(tasks.len() as u64, |s| s.total_tasks);
            out["total_tasks"] = json!(total);
            out["retained_tasks"] = json!(tasks.len());
            out["truncated"] = json!(task.is_none() && (rows.len() as u64) < total);
            out["tasks"] = Value::Array(rows);
            out["semantics"] = json!(
                "Poll time is inclusive elapsed time, not CPU time. Outside polls includes scheduling and suspension."
            );
            out
        }
        InspectCommand::System { limit, .. } => {
            let mut out = base(profile, "system");
            if let Some(observation) = &profile.gpu_observation {
                out["gpu_observation"] = json!(observation);
            }
            out["total_series"] = json!(profile.series.len());
            out["truncated"] = json!(profile.series.len() > *limit as usize);
            out["series"] = json!(profile.series.iter().take(*limit as usize).map(|s| {
                let min = s.points.iter().map(|p|p.1).reduce(f64::min);
                let max = s.points.iter().map(|p|p.1).reduce(f64::max);
                json!({"name":s.name,"unit":s.unit,"device":s.device,"points":s.points.len(),"min":min,"max":max,
                    "first_ns":s.points.iter().map(|p|p.0).min(),"last_ns":s.points.iter().map(|p|p.0).max()})
            }).collect::<Vec<_>>());
            out
        }
    })
}

pub fn run(command: InspectCommand) -> Result<()> {
    let input = match &command {
        InspectCommand::Hotspots { input, .. }
        | InspectCommand::Calls { input, .. }
        | InspectCommand::Explain { input, .. }
        | InspectCommand::Tasks { input, .. }
        | InspectCommand::System { input, .. } => input,
        InspectCommand::Source { command } => match command {
            SourceCommand::Show { input, .. } | SourceCommand::Resolve { input, .. } => input,
        },
    };
    let profile = load(input)?;
    let output = report(&command, &profile)?;
    if input.json {
        println!("{}", serde_json::to_string(&output)?);
    } else {
        println!("{}", serde_json::to_string_pretty(&output)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Value {
        json!({"profile":{"schema":1,"duration_ns":100,"mode":"trace","dropped":2,"sources":{"test.py":"SECRET_SOURCE\nreturn 1\n"},"series":[{"name":"rss","unit":"bytes","device":"process","points":[[10,3.0],[20,8.0]]}],"events":[
            {"id":1,"parent":null,"name":"outer","file":"test.py","line":1,"start_ns":0,"duration_ns":100,"thread":1},
            {"id":2,"parent":1,"name":"inner","file":"test.py","line":2,"start_ns":10,"duration_ns":40,"thread":1},
            {"id":3,"parent":1,"name":"inner","file":"test.py","line":2,"start_ns":30,"duration_ns":40,"thread":1},
            {"id":4,"parent":1,"name":"async","file":"test.py","line":2,"start_ns":0,"duration_ns":100,"thread":2}
        ]}})
    }
    fn profile(value: Value) -> Result<Profile> {
        parse(&serde_json::to_vec(&value)?, 0)
    }
    fn input() -> Input {
        Input {
            input: PathBuf::new(),
            run_index: 0,
            json: true,
        }
    }
    fn summary_fixture() -> Value {
        let mut value = fixture();
        value["profile"]["collector"] = json!("rust-llvm");
        value["profile"]["dropped"] = json!(100);
        value["profile"]["summary"] = json!({
            "total_calls":21,"incomplete_calls":1,"threads":2,"lost_transitions":3,
            "functions":[
                {"name":"not_retained","file":"main.rs","line":8,"recorded_count":15,"inclusive_ns":900,"self_ns":600},
                {"name":"outer","file":"test.py","line":1,"recorded_count":5,"inclusive_ns":500,"self_ns":100}
            ]
        });
        value
    }

    #[test]
    fn summary_hotspots_include_calls_absent_from_timeline() {
        let p = profile(summary_fixture()).unwrap();
        let out = hotspots(&p, 1);
        assert_eq!(out["aggregation_source"], "summary");
        assert_eq!(out["ranking"], "inclusive_ns");
        assert_eq!(out["rows"][0]["name"], "not_retained");
        assert_eq!(out["rows"][0]["recorded_count"], 15);
        assert_eq!(out["rows"][0]["inclusive_ns"], "900");
        assert_eq!(out["rows"][0]["self_ns"], "600");
        assert_eq!(out["total_groups"], 2);
        assert_eq!(out["truncated"], true);
        assert_eq!(out["capture_counts"]["completed_calls"], 20);
        let calls = report(
            &InspectCommand::Calls {
                input: input(),
                parent: None,
                limit: 50,
            },
            &p,
        )
        .unwrap();
        assert_eq!(calls["total_matches"], 4);
        assert_eq!(calls["capture_counts"]["total_calls"], 21);
        assert_eq!(calls["capture_counts"]["omitted_timeline_transitions"], 100);
        assert_eq!(calls["capture_counts"]["lost_transitions"], 3);
        let explained = report(
            &InspectCommand::Explain {
                input: input(),
                event: 1,
            },
            &p,
        )
        .unwrap();
        assert!(explained["self_ns"].is_null());
    }

    #[test]
    fn rejects_inconsistent_and_unsafe_summaries() {
        let valid = summary_fixture();
        for (key, value) in [
            ("total_calls", json!(20)),
            ("incomplete_calls", json!(0)),
            ("threads", json!(1)),
            ("threads", json!(0)),
            ("lost_transitions", json!(101)),
            ("total_calls", json!(MAX_SAFE_INTEGER + 1)),
            ("incomplete_calls", json!(-1)),
            ("threads", json!(1.5)),
        ] {
            let mut broken = valid.clone();
            broken["profile"]["summary"][key] = value;
            assert!(profile(broken).is_err(), "{key}");
        }
        for (key, value) in [
            ("recorded_count", json!(0)),
            ("recorded_count", json!(u64::MAX)),
            ("inclusive_ns", json!(MAX_SAFE_INTEGER + 1)),
            ("self_ns", json!(901)),
            ("line", json!(0)),
        ] {
            let mut broken = valid.clone();
            broken["profile"]["summary"]["functions"][0][key] = value;
            assert!(profile(broken).is_err(), "{key}");
        }
        for (key, value) in [("collector", json!("python")), ("mode", json!("sample"))] {
            let mut broken = valid.clone();
            broken["profile"][key] = value;
            assert!(profile(broken).is_err(), "{key}");
        }
        let mut duplicate = valid;
        let function = duplicate["profile"]["summary"]["functions"][0].clone();
        duplicate["profile"]["summary"]["functions"]
            .as_array_mut()
            .unwrap()
            .push(function);
        duplicate["profile"]["summary"]["total_calls"] = json!(36);
        assert!(profile(duplicate).is_err());
    }

    #[test]
    fn empty_summary_and_legacy_trace_are_supported() {
        let mut value = summary_fixture();
        value["profile"]["events"] = json!([]);
        value["profile"]["summary"] = json!({"total_calls":0,"incomplete_calls":0,"threads":0,"lost_transitions":0,"functions":[]});
        assert!(
            hotspots(&profile(value).unwrap(), 20)["rows"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let legacy = hotspots(&profile(fixture()).unwrap(), 20);
        assert_eq!(legacy["aggregation_source"], "retained_events");
        assert!(legacy["rows"][0]["self_ns"].is_null());
        assert!(legacy.get("capture_counts").is_none());
    }

    #[test]
    fn task_reports_validate_bounds_and_preserve_links() {
        let mut v = fixture();
        v["profile"]["tasks"] = json!([{"id":7,"parent":null,"name":"job","file":"main.rs","line":8,"start_ns":5,"duration_ns":85,"busy_ns":50,"polls":1,"state":"completed"}]);
        v["profile"]["events"][1]["task_id"] = json!(7);
        let p = profile(v.clone()).unwrap();
        let result = report(
            &InspectCommand::Tasks {
                input: input(),
                task: Some(7),
                limit: 1,
            },
            &p,
        )
        .unwrap();
        assert_eq!(result["tasks"][0]["outside_poll_ns"], 35);
        assert_eq!(result["tasks"][0]["first_event"], 2);
        let result = report(
            &InspectCommand::Explain {
                input: input(),
                event: 2,
            },
            &p,
        )
        .unwrap();
        assert_eq!(result["event"]["task_id"], 7);
        for (key, n) in [
            ("duration_ns", 97),
            ("busy_ns", 86),
            ("start_ns", 11),
            ("parent", 7),
            ("parent", 0),
            ("polls", 0),
        ] {
            let mut broken = v.clone();
            broken["profile"]["tasks"][0][key] = json!(n);
            assert!(profile(broken).is_err(), "{key}");
        }
        v["profile"]["events"][1]["task_id"] = json!(8);
        assert!(profile(v).is_err());
    }

    #[test]
    fn self_time_uses_same_thread_union() {
        let p = profile(fixture()).unwrap();
        assert_eq!(self_times(&p)[&1], 40);
        let out = hotspots(&p, 1);
        assert_eq!(out["truncated"], true);
        assert_eq!(out["dropped_events"], 2);
    }
    #[test]
    fn accepts_documented_wrappers_and_selection() {
        let run = fixture();
        for v in [
            run.clone(),
            json!([run.clone()]),
            json!({"run":run.clone()}),
            json!({"runs":[{"id":1,"run":run.clone()}]}),
        ] {
            assert_eq!(profile(v).unwrap().events.len(), 4);
        }
        assert!(parse(&serde_json::to_vec(&json!([run])).unwrap(), 1).is_err());
    }
    #[test]
    fn rejects_invalid_graph_and_intervals() {
        for kind in 0..4 {
            let mut v = fixture();
            match kind {
                0 => v["profile"]["events"][0]["parent"] = json!(2),
                1 => v["profile"]["events"][0]["parent"] = json!(999),
                2 => v["profile"]["events"][0]["duration_ns"] = json!(101),
                _ => v["profile"]["events"][1]["id"] = json!(1),
            }
            assert!(profile(v).is_err());
        }
    }
    #[test]
    fn source_is_only_returned_by_explicit_show() {
        let p = profile(fixture()).unwrap();
        for command in [
            InspectCommand::Hotspots {
                input: input(),
                limit: 20,
            },
            InspectCommand::Calls {
                input: input(),
                parent: None,
                limit: 50,
            },
            InspectCommand::Explain {
                input: input(),
                event: 1,
            },
            InspectCommand::Source {
                command: SourceCommand::Resolve {
                    input: input(),
                    event: 1,
                },
            },
            InspectCommand::System {
                input: input(),
                limit: 50,
            },
        ] {
            assert!(
                !report(&command, &p)
                    .unwrap()
                    .to_string()
                    .contains("SECRET_SOURCE")
            );
        }
        let show = InspectCommand::Source {
            command: SourceCommand::Show {
                input: input(),
                file: "test.py".into(),
                line: 1,
                lines: 1,
            },
        };
        assert!(
            report(&show, &p)
                .unwrap()
                .to_string()
                .contains("SECRET_SOURCE")
        );
        let missing = InspectCommand::Source {
            command: SourceCommand::Show {
                input: input(),
                file: "/etc/passwd".into(),
                line: 1,
                lines: 1,
            },
        };
        assert!(report(&missing, &p).is_err());
    }
    #[test]
    fn sample_totals_are_used_without_inventing_durations() {
        let mut v = summary_fixture();
        let p = &mut v["profile"];
        p.as_object_mut().unwrap().remove("summary");
        p["mode"] = json!("sample");
        p["collector"] = json!("python-current-frames");
        p["sample_summary"] = json!({"total_frames":100,"functions":[
            {"name":"worker","file":"main.py","line":2,"recorded_count":100}
        ]});
        let result = hotspots(&profile(v.clone()).unwrap(), 10);
        assert_eq!(result["aggregation_source"], "sample_summary");
        assert_eq!(result["rows"][0]["recorded_count"], 100);
        assert!(result["rows"][0]["self_ns"].is_null());
        assert!(result["rows"][0]["inclusive_ns"].is_null());
        v["profile"]["sample_summary"]["total_frames"] = json!(101);
        assert!(profile(v).is_err());
    }

    #[test]
    fn sample_ranking_excludes_spans_and_incomplete_events() {
        let mut value = fixture();
        value["profile"]["mode"] = json!("sample");
        value["profile"]["events"][0]["kind"] = json!("span");
        value["profile"]["events"][1]["complete"] = json!(false);
        let out = hotspots(&profile(value).unwrap(), 20);
        assert_eq!(out["excluded_events"], 2);
        assert!(out["rows"][0]["self_ns"].is_null());
        assert!(out["rows"][0]["inclusive_ns"].is_null());
    }
    #[test]
    fn samples_rank_by_frequency_without_claiming_invocations() {
        let mut value = fixture();
        value["profile"]["mode"] = json!("sample");
        for event in value["profile"]["events"].as_array_mut().unwrap() {
            event["duration_ns"] = json!(0);
        }
        let out = hotspots(&profile(value).unwrap(), 20);
        assert_eq!(out["ranking"], "sample_count");
        assert_eq!(out["rows"][0]["name"], "inner");
        assert_eq!(out["rows"][0]["recorded_count"], 2);
    }
    #[test]
    fn system_reports_gpu_failure_without_series_and_rejects_future_success() {
        let mut value = fixture();
        value["profile"]["series"] = json!([]);
        value["profile"]["gpu_observation"] =
            json!({"status":"retrying", "error_count":2, "reason":"timeout"});
        let p = profile(value.clone()).unwrap();
        let out = report(
            &InspectCommand::System {
                input: input(),
                limit: 50,
            },
            &p,
        )
        .unwrap();
        assert_eq!(out["gpu_observation"], value["profile"]["gpu_observation"]);
        assert_eq!(out["total_series"], 0);
        value["profile"]["gpu_observation"]["last_success_ns"] = json!(101);
        assert!(profile(value).is_err());
    }

    #[test]
    fn calls_filter_and_system_summary() {
        let p = profile(fixture()).unwrap();
        let calls = report(
            &InspectCommand::Calls {
                input: input(),
                parent: Some(1),
                limit: 1,
            },
            &p,
        )
        .unwrap();
        assert_eq!(calls["total_matches"], 3);
        assert_eq!(calls["events"].as_array().unwrap().len(), 1);
        let system = report(
            &InspectCommand::System {
                input: input(),
                limit: 50,
            },
            &p,
        )
        .unwrap();
        assert_eq!(system["series"][0]["max"], 8.0);
        assert!(event(&p, 999).is_err());
    }
}
