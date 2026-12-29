use clap::{Args, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::BTreeMap,
    error::Error,
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::PathBuf,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const SUMMARY_COVERAGE: &str = "Hotspots use the collector summary of completed calls across the capture, including calls omitted from the retained timeline. Incomplete calls and lost transitions limit coverage. Calls, explain, and source resolve use retained events only; absent parents or children do not establish root or leaf calls. Dropped counts omitted timeline transitions, including intentional compaction and lost transitions, not omitted calls. Inclusive durations overlap and are not wall time or CPU utilization. Uninstrumented native/GPU work is not reconstructed.";
const MAX_INPUT: u64 = 64 * 1024 * 1024;
const COVERAGE: &str = "Recorded events only; missing native/GPU work and dropped events are not reconstructed. Inclusive times can overlap and must not be summed as wall time. Self time subtracts recorded measured direct children on the same thread, not CPU utilization.";

#[derive(Debug, Args)]
pub struct Input {
    /// Local Run JSON, array of runs, or server rows containing `run`.
    #[arg(long)]
    input: PathBuf,
    /// Zero-based run index in an array or `runs` wrapper.
    #[arg(long, default_value_t = 0)]
    run_index: usize,
    /// Read one local Run directly with this size limit (1–512 MiB). Excludes arrays and wrappers.
    #[arg(long, conflicts_with = "run_index", value_parser = clap::value_parser!(u32).range(1..=512))]
    single_run_mib: Option<u32>,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum HotspotKind {
    Auto,
    Samples,
    Spans,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum HotspotSort {
    #[value(name = "self")]
    SelfTime,
    Inclusive,
    Count,
}

#[derive(Debug, Subcommand)]
pub enum InspectCommand {
    /// Rank recorded functions by duration (sample count in sample mode).
    Hotspots {
        #[command(flatten)]
        input: Input,
        #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=1000))]
        limit: u32,
        /// Select observed frames or measured spans in mixed captures.
        #[arg(long, value_enum, default_value = "auto")]
        kind: HotspotKind,
        /// Default: self for measured summaries, count for samples.
        #[arg(long, value_enum)]
        sort: Option<HotspotSort>,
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

// Flattened extras force Serde to parse unknown fields before discarding
// them. Skipping them directly can accept malformed UTF-8 or numbers.
#[derive(Debug, Deserialize)]
struct Profile {
    schema: u32,
    duration_ns: u64,
    mode: String,
    events: Vec<Event>,
    collector: Option<String>,
    summary: Option<Summary>,
    sample_summary: Option<SampleSummary>,
    span_summary: Option<Summary>,
    tasks: Option<Vec<Task>>,
    task_summary: Option<TaskCounts>,
    sources: BTreeMap<String, String>,
    series: Vec<Series>,
    #[serde(default, deserialize_with = "read_observation")]
    gpu_observation: Option<crate::monitor::GpuObservation>,
    dropped: u64,
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
}

#[derive(Debug, Deserialize)]
struct SampleSummary {
    total_frames: u64,
    functions: Vec<ObservedFunction>,
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
}

#[derive(Debug, Deserialize)]
struct ObservedFunction {
    name: String,
    file: String,
    line: u32,
    recorded_count: u64,
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
}

#[derive(Debug, Deserialize)]
struct Summary {
    total_calls: u64,
    incomplete_calls: u64,
    threads: u64,
    lost_transitions: u64,
    functions: Vec<FunctionSummary>,
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
}

#[derive(Debug, Deserialize)]
struct FunctionSummary {
    name: String,
    file: String,
    line: u32,
    recorded_count: u64,
    inclusive_ns: u64,
    self_ns: u64,
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
}

#[derive(Debug, Deserialize, Serialize)]
struct TaskCounts {
    total_tasks: u64,
    completed: u64,
    cancelled: u64,
    panicked: u64,
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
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
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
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
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
}

#[derive(Debug, Deserialize)]
struct Series {
    name: String,
    unit: String,
    device: String,
    points: Vec<(u64, f64)>,
    #[serde(flatten, skip_serializing)]
    _extra: serde::de::IgnoredAny,
}

fn read_observation<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<crate::monitor::GpuObservation>, D::Error> {
    serde_json::from_value(Value::deserialize(d)?).map_err(serde::de::Error::custom)
}

struct SingleProfile;

impl<'de> serde::de::Visitor<'de> for SingleProfile {
    type Value = Profile;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a single recording")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(
        self,
        mut fields: A,
    ) -> std::result::Result<Profile, A::Error> {
        use serde::de::Error;
        let mut profile = None;
        while let Some(key) = fields.next_key::<String>()? {
            match key.as_str() {
                "profile" => profile = Some(fields.next_value()?),
                // A sorted export puts the entire data array before its ok flag.
                "data" | "ok" | "runs" | "run" => {
                    return Err(A::Error::custom("wrapped recording"));
                }
                _ => {
                    // IgnoredAny can skip invalid numbers and malformed UTF-8.
                    fields.next_value::<Value>()?;
                }
            }
        }
        profile.ok_or_else(|| A::Error::missing_field("profile"))
    }
}

fn parse(bytes: &[u8], index: usize) -> Result<Profile> {
    // Skip the intermediate JSON tree for single runs. Other inputs still
    // need run_entries for envelope precedence and the original diagnostics.
    let mut json = serde_json::Deserializer::from_slice(bytes);
    if index == 0
        && let Ok(profile) = serde::Deserializer::deserialize_map(&mut json, SingleProfile)
    {
        json.end()?;
        validate(&profile)?;
        return Ok(profile);
    }
    let value: Value = serde_json::from_slice(bytes)?;
    let mut rows = crate::model::run_entries(value)?;
    let row = rows.get_mut(index).ok_or("run index is out of range")?;
    parse_row(row)
}

fn parse_row(row: &mut Value) -> Result<Profile> {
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
        validate_summary(profile, summary, false)?;
    }
    if let Some(summary) = &profile.span_summary {
        validate_summary(profile, summary, true)?;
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
            .filter(|e| is_sample(profile, e))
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

fn validate_summary(profile: &Profile, summary: &Summary, spans: bool) -> Result<()> {
    let events: Vec<_> = profile
        .events
        .iter()
        .filter(|e| !spans || e.kind.as_deref() == Some("span"))
        .collect();
    let valid_collector = if spans {
        profile.mode == "sample"
            && profile.collector.as_deref() == Some("python-current-frames")
            && profile.summary.is_none()
    } else {
        matches!(
            (profile.collector.as_deref(), profile.mode.as_str()),
            (Some("rust-llvm" | "python-sys.setprofile"), "trace")
                | (
                    Some("rust-instrumented" | "rust-explicit-spans" | "python-explicit-spans"),
                    "spans"
                )
        )
    };
    if !valid_collector {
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
        || events.len() as u64 > summary.total_calls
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
        events.iter().map(|event| event.thread).collect();
    let retained_incomplete = events
        .iter()
        .filter(|event| event.complete == Some(false))
        .count() as u64;
    if retained_threads.len() as u64 > summary.threads
        || retained_incomplete > summary.incomplete_calls
        || events.len() as u64 - retained_incomplete > completed
    {
        return Err("retained timeline exceeds summary counts".into());
    }
    Ok(())
}

struct BoundedInput<'a, R> {
    reader: R,
    remaining: &'a Cell<u64>,
}

impl<R: Read> Read for BoundedInput<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let length = bytes.len().min(self.remaining.get() as usize);
        if length == 0 && !bytes.is_empty() {
            if self.reader.read(&mut [0])? == 0 {
                return Ok(0);
            }
            return Err(io::Error::other("array element exceeds 64 MiB limit"));
        }
        let read = self.reader.read(&mut bytes[..length])?;
        self.remaining.set(self.remaining.get() - read as u64);
        Ok(read)
    }
}

fn read_array(reader: impl Read, index: usize, limit: u64) -> Result<Profile> {
    struct SelectedRow<'a> {
        index: usize,
        limit: u64,
        remaining: &'a Cell<u64>,
    }
    impl<'de> serde::de::Visitor<'de> for SelectedRow<'_> {
        type Value = Option<Value>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("an array of runs")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut rows: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut selected = None;
            let mut index = 0;
            loop {
                self.remaining.set(self.limit);
                let Some(row) = rows.next_element::<Value>()? else {
                    break;
                };
                if index == self.index {
                    selected = Some(row);
                }
                index += 1;
            }
            Ok(selected)
        }
    }
    let mut reader = BufReader::new(reader);
    let mut leading = 0;
    loop {
        match reader.fill_buf()?.first() {
            Some(b' ' | b'\t' | b'\r' | b'\n') if leading < limit => {
                reader.consume(1);
                leading += 1;
            }
            Some(b'[') => break,
            _ => {
                return Err(
                    "input exceeds 64 MiB limit; for one local Run, set --single-run-mib".into(),
                );
            }
        }
    }
    let remaining = Cell::new(limit);
    let mut deserializer = serde_json::Deserializer::from_reader(BoundedInput {
        reader,
        remaining: &remaining,
    });
    let mut row = serde::Deserializer::deserialize_seq(
        &mut deserializer,
        SelectedRow {
            index,
            limit,
            remaining: &remaining,
        },
    )?;
    remaining.set(limit);
    deserializer.end()?;
    parse_row(row.as_mut().ok_or("run index is out of range")?)
}

fn load(input: &Input) -> Result<Profile> {
    let file = File::open(&input.input)?;
    if let Some(mib) = input.single_run_mib {
        let limit = u64::from(mib) * 1024 * 1024;
        if file.metadata()?.len() > limit {
            return Err("input exceeds --single-run-mib limit".into());
        }
        return read_single(BufReader::new(file), limit);
    }
    if file.metadata()?.len() > MAX_INPUT {
        return read_array(file, input.run_index, MAX_INPUT);
    }
    let mut bytes = Vec::new();
    file.take(MAX_INPUT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT {
        return Err("input exceeds 64 MiB limit".into());
    }
    parse(&bytes, input.run_index)
}

fn read_single(reader: impl BufRead, limit: u64) -> Result<Profile> {
    // Decode points into the profile directly. A JSON value tree would allocate
    // another array for each observation in a long sensor recording.
    let mut bounded = reader.take(limit + 1);
    while matches!(
        bounded.fill_buf()?.first(),
        Some(b' ' | b'\t' | b'\r' | b'\n')
    ) {
        bounded.consume(1);
    }
    if bounded.fill_buf()?.first() != Some(&b'{') {
        return Err("--single-run-mib requires an unwrapped Run object".into());
    }
    let parsed = serde_json::from_reader::<_, crate::model::Run<Profile>>(&mut bounded);
    if bounded.limit() == 0 {
        return Err("input exceeds --single-run-mib limit".into());
    }
    let profile = parsed?.profile.ok_or("selected run has no profile")?;
    validate(&profile)?;
    Ok(profile)
}

fn event(profile: &Profile, id: u64) -> Result<&Event> {
    profile
        .events
        .iter()
        .find(|event| event.id == id)
        .ok_or_else(|| format!("event {id} was not recorded").into())
}

fn is_sample(profile: &Profile, event: &Event) -> bool {
    profile.mode == "sample" && matches!(event.kind.as_deref(), None | Some("sample"))
}

fn is_measured(profile: &Profile, event: &Event) -> bool {
    if profile.mode == "sample" {
        event.kind.as_deref() == Some("span")
    } else {
        event.kind.as_deref() != Some("sample")
    }
}

fn retained_self_available(profile: &Profile) -> bool {
    profile.dropped == 0
        && !profile
            .events
            .iter()
            .any(|event| is_measured(profile, event) && event.complete == Some(false))
}

fn self_times(profile: &Profile) -> BTreeMap<u64, u64> {
    let mut children: BTreeMap<u64, Vec<&Event>> = BTreeMap::new();
    for event in profile
        .events
        .iter()
        .filter(|event| is_measured(profile, event))
    {
        if let Some(parent) = event.parent {
            children.entry(parent).or_default().push(event);
        }
    }
    profile
        .events
        .iter()
        .filter(|event| is_measured(profile, event))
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
    let mut out = json!({
        "command": command,
        "schema": 1,
        "mode": profile.mode,
        "duration_ns": profile.duration_ns,
        "recorded_events": profile.events.len(),
        "dropped_events": profile.dropped,
        "coverage": COVERAGE
    });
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
            "retained_timeline_events":profile.events.iter().filter(|e| is_sample(profile, e)).count()
        });
        out["coverage"] = json!(
            "Observed frames across the run. Frame counts are neither invocations nor measured durations. The timeline can be compacted."
        );
    }
    out
}

#[cfg(test)]
fn hotspots(profile: &Profile, limit: usize) -> Value {
    hotspot_report(profile, limit, HotspotKind::Auto, None).unwrap()
}

#[derive(Default)]
struct HotspotTotals {
    count: u64,
    inclusive_ns: u128,
    self_ns: u128,
}

fn hotspot_report(
    profile: &Profile,
    limit: usize,
    kind: HotspotKind,
    sort: Option<HotspotSort>,
) -> Result<Value> {
    if kind == HotspotKind::Samples && profile.mode != "sample" {
        return Err("sample hotspots require a sample capture".into());
    }
    let spans = profile.mode == "sample"
        && (kind == HotspotKind::Spans
            || (kind == HotspotKind::Auto
                && profile.span_summary.is_some()
                && profile.sample_summary.as_ref().map_or_else(
                    || !profile.events.iter().any(|e| is_sample(profile, e)),
                    |s| s.total_frames == 0,
                )));
    let sampled = profile.mode == "sample" && !spans;
    let summary = if spans {
        profile.span_summary.as_ref()
    } else {
        profile.summary.as_ref()
    };
    let self_available = !sampled && (summary.is_some() || retained_self_available(profile));
    if sampled && matches!(sort, Some(HotspotSort::SelfTime | HotspotSort::Inclusive)) {
        return Err("samples have no measured durations; use --sort count".into());
    }
    if matches!(sort, Some(HotspotSort::SelfTime)) && !self_available {
        return Err("self time is unavailable for incomplete retained timelines; use --sort inclusive or count".into());
    }
    let sort = sort.unwrap_or(if sampled {
        HotspotSort::Count
    } else if self_available {
        HotspotSort::SelfTime
    } else {
        HotspotSort::Inclusive
    });
    let mut groups: BTreeMap<(&str, &str, u32), HotspotTotals> = BTreeMap::new();
    let mut omitted = 0;
    if let Some(summary) = summary {
        for f in &summary.functions {
            groups.insert(
                (&f.name, &f.file, f.line),
                HotspotTotals {
                    count: f.recorded_count,
                    inclusive_ns: f.inclusive_ns.into(),
                    self_ns: f.self_ns.into(),
                },
            );
        }
        omitted = summary.incomplete_calls as usize;
    } else if let Some(samples) = profile.sample_summary.as_ref().filter(|_| sampled) {
        for f in &samples.functions {
            groups.insert(
                (&f.name, &f.file, f.line),
                HotspotTotals {
                    count: f.recorded_count,
                    ..HotspotTotals::default()
                },
            );
        }
    } else {
        let own = self_available.then(|| self_times(profile));
        for event in &profile.events {
            if (sampled && !is_sample(profile, event)) || (!sampled && !is_measured(profile, event))
            {
                omitted += 1;
                continue;
            }
            if event.complete == Some(false) {
                omitted += 1;
                continue;
            }
            let (file, line) = event
                .definition_file
                .as_deref()
                .zip(event.definition_line)
                .unwrap_or((&event.file, event.line));
            let group = groups.entry((&event.name, file, line)).or_default();
            group.count += 1;
            if !sampled {
                group.inclusive_ns += u128::from(event.duration_ns);
            }
            if let Some(own) = &own {
                group.self_ns += u128::from(own[&event.id]);
            }
        }
    }
    let mut rows: Vec<_> = groups.into_iter().collect();
    rows.sort_by(|(left_key, left), (right_key, right)| {
        let primary = match sort {
            HotspotSort::Count => right.count.cmp(&left.count),
            HotspotSort::SelfTime => right.self_ns.cmp(&left.self_ns),
            HotspotSort::Inclusive => right.inclusive_ns.cmp(&left.inclusive_ns),
        };
        primary.then_with(|| left_key.cmp(right_key))
    });
    let mut out = base(profile, "hotspots");
    out["kind"] = json!(if sampled { "samples" } else { "spans" });
    out["self_time_available"] = json!(self_available);
    out["ranking"] = json!(match sort {
        HotspotSort::Count =>
            if sampled {
                "sample_count"
            } else {
                "recorded_count"
            },
        HotspotSort::SelfTime => "self_ns",
        HotspotSort::Inclusive => "inclusive_ns",
    });
    out["aggregation_source"] = json!(if summary.is_some() {
        if spans { "span_summary" } else { "summary" }
    } else if sampled && profile.sample_summary.is_some() {
        "sample_summary"
    } else {
        "retained_events"
    });
    out["count_meaning"] = json!(if sampled {
        "Observed frames, not invocation counts or measured durations."
    } else if summary.is_some() {
        "Completed measured calls across the capture, including calls omitted from the retained timeline."
    } else {
        "Retained completed calls only; omitted invocations are unknown."
    });
    out["coverage"] = json!(if sampled {
        if profile.sample_summary.is_some() {
            "Observed stack frames across the run; timeline details may be compacted."
        } else {
            "Retained observed frames only; omitted frames are unknown. Counts are not invocations or measured durations."
        }
    } else if summary.is_some() {
        SUMMARY_COVERAGE
    } else {
        COVERAGE
    });
    if let Some(s) = &profile.span_summary {
        out["span_counts"] = json!({
            "total_calls": s.total_calls,
            "completed_calls": s.total_calls - s.incomplete_calls,
            "incomplete_calls": s.incomplete_calls,
            "inclusive_ns": s.functions.iter().map(|f| f.inclusive_ns as u128).sum::<u128>().to_string(),
            "self_ns": s.functions.iter().map(|f| f.self_ns as u128).sum::<u128>().to_string(),
            "retained_timeline_events": profile.events.iter().filter(|e| e.kind.as_deref() == Some("span")).count()
        });
    }
    if let Some(s) = &profile.sample_summary {
        out["sample_counts"] = json!({
            "total_frames": s.total_frames,
            "retained_timeline_events": profile.events.iter().filter(|e| is_sample(profile, e)).count()
        });
    }
    out["excluded_events"] = json!(omitted);
    out["total_groups"] = json!(rows.len());
    out["truncated"] = json!(rows.len() > limit);
    out["rows"] = Value::Array(
        rows.into_iter()
            .take(limit)
            .map(|((name, file, line), totals)| {
                json!({
                    "name": name,
                    "file": file,
                    "line": line,
                    "recorded_count": totals.count,
                    "inclusive_ns": (!sampled).then(|| totals.inclusive_ns.to_string()),
                    "self_ns": self_available.then(|| totals.self_ns.to_string())
                })
            })
            .collect(),
    );
    Ok(out)
}

fn resolve(profile: &Profile, event: &Event) -> Value {
    json!({
        "event": event.id,
        "callsite": {
            "file": event.file,
            "line": event.line,
            "captured": profile.sources.contains_key(&event.file)
        },
        "definition": event.definition_file.as_ref().map(|file| json!({
            "file": file,
            "line": event.definition_line,
            "captured": profile.sources.contains_key(file)
        }))
    })
}

fn report(command: &InspectCommand, profile: &Profile) -> Result<Value> {
    Ok(match command {
        InspectCommand::Hotspots {
            limit, kind, sort, ..
        } => hotspot_report(profile, *limit as usize, *kind, *sort)?,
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
                (is_measured(profile, selected) && retained_self_available(profile))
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
            out["lines"] = json!(
                source
                    .lines()
                    .enumerate()
                    .skip(*line as usize - 1)
                    .take(*lines as usize)
                    .map(|(i, text)| json!({
                        "line": i + 1,
                        "text": text.chars().take(4096).collect::<String>(),
                        "truncated": text.chars().count() > 4096
                    }))
                    .collect::<Vec<_>>()
            );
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
            single_run_mib: None,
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
    fn single_run_checks_the_byte_limit_and_validates_the_complete_profile() {
        let mut value = json!({"name":"app","args":{},"metrics":{},"profile":fixture()["profile"]});
        let bytes = serde_json::to_vec(&value).unwrap();
        let size = bytes.len() as u64;
        let run = read_single(bytes.as_slice(), size).unwrap();
        assert_eq!(run.series[0].points, [(10, 3.0), (20, 8.0)]);
        assert_eq!(run.events.len(), 4);
        assert_eq!(
            parse(&bytes, 0).unwrap().series[0].points,
            run.series[0].points
        );
        assert!(parse(&bytes, 1).is_err());
        assert!(read_single(bytes.as_slice(), size - 1).is_err());
        let mut trailing = bytes.clone();
        trailing.extend_from_slice(b" null");
        assert!(read_single(trailing.as_slice(), size + 5).is_err());
        assert!(parse(&trailing, 0).is_err());
        let original = value.clone();
        value["profile"]["series"][0]["points"][0][0] = json!(101);
        assert!(profile(value.clone()).is_err());
        assert!(read_single(serde_json::to_vec(&value).unwrap().as_slice(), 4096).is_err());
        for key in ["ok", "runs", "run"] {
            let mut wrapper = original.clone();
            wrapper[key] = json!(null);
            assert!(profile(wrapper.clone()).is_err());
            assert!(read_single(serde_json::to_vec(&wrapper).unwrap().as_slice(), 4096).is_err());
        }
        let array = serde_json::to_vec(&json!([
            "app",
            {},
            {},
            null,
            null,
            fixture()["profile"],
            null
        ]))
        .unwrap();
        assert!(read_single(array.as_slice(), 4096).is_err());
        assert!(parse(&array, 0).is_err());
    }

    #[test]
    fn single_run_rejects_corruption_in_unknown_fields() {
        for path in ["", "/profile", "/profile/events/0", "/profile/series/0"] {
            let mut run =
                json!({"name":"app","args":{},"metrics":{},"profile":fixture()["profile"]});
            run.pointer_mut(path).unwrap()["extra"] = json!("marker");
            let text = serde_json::to_string(&run).unwrap();
            assert!(parse(text.as_bytes(), 0).is_ok());
            assert_eq!(read_single(text.as_bytes(), 4096).is_ok(), !path.is_empty());
            let invalid_number = text.replace("\"marker\"", "1e999");
            assert!(read_single(invalid_number.as_bytes(), 4096).is_err());
            assert!(parse(invalid_number.as_bytes(), 0).is_err());
            let mut invalid_text = text.clone().into_bytes();
            invalid_text[text.find("marker").unwrap()] = 0xff;
            assert!(read_single(invalid_text.as_slice(), 4096).is_err());
            assert!(parse(&invalid_text, 0).is_err());
        }
    }

    #[test]
    fn array_reader_selects_runs_without_a_total_size_limit() {
        let mut other = fixture();
        other["profile"]["duration_ns"] = json!(200);
        let row_size = serde_json::to_vec(&other).unwrap().len() as u64;
        let bytes = serde_json::to_vec(&json!([fixture(), {"run": other}, fixture()])).unwrap();
        assert!(bytes.len() as u64 > row_size + 16);
        let profile = read_array(bytes.as_slice(), 1, row_size + 16).unwrap();
        assert_eq!(profile.duration_ns, 200);
        assert!(
            read_array(bytes.as_slice(), 3, row_size + 16)
                .unwrap_err()
                .to_string()
                .contains("out of range")
        );
        assert!(read_array(b"[]".as_slice(), 0, 64).is_err());
    }

    #[test]
    fn array_reader_checks_skipped_values_and_the_entire_tail() {
        let run = serde_json::to_string(&fixture()).unwrap();
        for tail in [",]", ", {", "] false", ", 1e999]", ", \"bad\\uD800\"]"] {
            let bytes = format!("[{run}{tail}");
            assert!(read_array(bytes.as_bytes(), 0, 4096).is_err(), "{tail}");
        }
        let mut bytes = format!("[{run},\"").into_bytes();
        bytes.extend_from_slice(&[0xff, b'"', b']']);
        assert!(read_array(bytes.as_slice(), 0, 4096).is_err());
        let nested = format!("[{run},{}0{}]", "[".repeat(200), "]".repeat(200));
        assert!(read_array(nested.as_bytes(), 0, 4096).is_err());
        let scalars = format!("[null,true,123,\"text\",{run}]");
        assert!(read_array(scalars.as_bytes(), 4, 4096).is_ok());
        assert!(read_array(scalars.as_bytes(), 0, 4096).is_err());
    }

    #[test]
    fn array_reader_enforces_each_read_budget_before_allocating_a_large_row() {
        let run = serde_json::to_string(&fixture()).unwrap();
        let single = format!("[{run}]");
        assert!(read_array(single.as_bytes(), 0, run.len() as u64).is_ok());
        assert!(read_array(single.as_bytes(), 0, run.len() as u64 - 1).is_err());
        let trailing = format!("{single}{}", " ".repeat(run.len()));
        assert!(read_array(trailing.as_bytes(), 0, run.len() as u64).is_ok());
        assert!(read_array(format!("{trailing} ").as_bytes(), 0, run.len() as u64).is_err());
        let oversized = format!("\"{}\"", "x".repeat(8192));
        for bytes in [
            format!("[{oversized},{run}]"),
            format!("[{run},{oversized}]"),
            format!("[{run},{}null]", " ".repeat(8192)),
        ] {
            let error = read_array(bytes.as_bytes(), 0, 4096)
                .unwrap_err()
                .to_string();
            assert!(error.contains("exceeds 64 MiB"), "{error}");
        }
        assert!(read_array(format!("{}[{run}]", " ".repeat(4097)).as_bytes(), 0, 4096).is_err());
        for wrapper in [
            fixture(),
            json!({"runs": [fixture()]}),
            json!({"ok": true, "schema": 1, "data": [fixture()]}),
        ] {
            assert!(
                read_array(serde_json::to_vec(&wrapper).unwrap().as_slice(), 0, 4096)
                    .unwrap_err()
                    .to_string()
                    .contains("input exceeds")
            );
        }
    }

    #[test]
    fn summary_hotspots_include_calls_absent_from_timeline() {
        let p = profile(summary_fixture()).unwrap();
        let out = hotspots(&p, 1);
        assert_eq!(out["aggregation_source"], "summary");
        assert_eq!(out["ranking"], "self_ns");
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
            json!({"data":[run.clone()],"ok":true,"schema":1}),
        ] {
            assert_eq!(profile(v).unwrap().events.len(), 4);
        }
        assert!(parse(&serde_json::to_vec(&json!([run])).unwrap(), 1).is_err());
    }

    #[test]
    fn later_wrapper_keys_take_precedence_over_a_profile() {
        let mut row = fixture();
        row["profile"]["duration_ns"] = json!(200);
        row["run"] = fixture();
        assert_eq!(profile(row.clone()).unwrap().duration_ns, 100);
        row["runs"] = json!([]);
        assert!(profile(row).is_err());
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
                kind: HotspotKind::Auto,
                sort: None,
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

    fn mixed_fixture(frames: u64) -> Value {
        json!({"profile":{"schema":1,"duration_ns":100,"mode":"sample","collector":"python-current-frames",
            "dropped":198,"sources":{},"series":[],
            "events":[{"id":1,"parent":null,"name":"work","file":"main.py","line":2,"definition_file":"main.py","definition_line":1,"start_ns":0,"duration_ns":10,"thread":1,"kind":"span","complete":true}],
            "sample_summary":{"total_frames":frames,"functions":if frames == 0 {json!([])} else {json!([{"name":"sampled","file":"main.py","line":1,"recorded_count":frames}])}},
            "span_summary":{"total_calls":101,"incomplete_calls":1,"threads":1,"lost_transitions":0,
                "functions":[{"name":"work","file":"main.py","line":1,"recorded_count":100,"inclusive_ns":1000,"self_ns":500}]}}})
    }

    #[test]
    fn mixed_capture_keeps_samples_and_full_span_totals_separate() {
        let mut v = mixed_fixture(5);
        v["profile"]["events"].as_array_mut().unwrap().push(json!({"id":2,"parent":null,"name":"sampled","file":"main.py","line":1,"start_ns":5,"duration_ns":0,"thread":2,"kind":"sample","complete":true}));
        let p = profile(v).unwrap();
        assert_eq!(hotspots(&p, 10)["aggregation_source"], "sample_summary");
        let out = hotspot_report(&p, 10, HotspotKind::Spans, None).unwrap();
        assert_eq!(out["aggregation_source"], "span_summary");
        assert_eq!(out["ranking"], "self_ns");
        assert_eq!(out["rows"][0]["recorded_count"], 100);
        assert_eq!(out["rows"][0]["self_ns"], "500");
        assert_eq!(out["sample_counts"]["total_frames"], 5);
        assert_eq!(out["span_counts"]["incomplete_calls"], 1);
        assert_eq!(out["span_counts"]["retained_timeline_events"], 1);
        assert_eq!(
            hotspots(&profile(mixed_fixture(0)).unwrap(), 10)["rows"][0]["recorded_count"],
            100
        );
        let command = InspectCommand::Hotspots {
            input: input(),
            limit: 10,
            kind: HotspotKind::Samples,
            sort: Some(HotspotSort::Inclusive),
        };
        assert!(report(&command, &p).is_err());
        let mut legacy = mixed_fixture(0);
        legacy["profile"]
            .as_object_mut()
            .unwrap()
            .remove("span_summary");
        let legacy =
            hotspot_report(&profile(legacy).unwrap(), 10, HotspotKind::Spans, None).unwrap();
        assert_eq!(legacy["aggregation_source"], "retained_events");
        assert_eq!(legacy["rows"][0]["recorded_count"], 1);
        assert_eq!(legacy["rows"][0]["inclusive_ns"], "10");
        assert!(legacy["rows"][0]["self_ns"].is_null());
    }

    #[test]
    fn auto_preserves_retained_samples_without_sample_summary() {
        let mut v = mixed_fixture(0);
        v["profile"]
            .as_object_mut()
            .unwrap()
            .remove("sample_summary");
        v["profile"]["events"].as_array_mut().unwrap().push(json!({
            "id":2,"parent":null,"name":"sampled","file":"main.py","line":1,
            "start_ns":5,"duration_ns":0,"thread":1,"kind":"sample","complete":true
        }));
        let out = hotspots(&profile(v).unwrap(), 10);
        assert_eq!(out["kind"], "samples");
        assert_eq!(out["aggregation_source"], "retained_events");
        assert_eq!(out["rows"][0]["recorded_count"], 1);
        assert!(out["rows"][0]["inclusive_ns"].is_null());
    }

    #[test]
    fn unavailable_self_sort_is_rejected_even_without_rows() {
        for incomplete in [false, true] {
            let mut v = fixture();
            if incomplete {
                v["profile"]["dropped"] = json!(0);
                for event in v["profile"]["events"].as_array_mut().unwrap() {
                    event["complete"] = json!(false);
                }
            } else {
                v["profile"]["events"] = json!([]);
            }
            let p = profile(v).unwrap();
            let command = InspectCommand::Hotspots {
                input: input(),
                limit: 10,
                kind: HotspotKind::Auto,
                sort: Some(HotspotSort::SelfTime),
            };
            assert!(report(&command, &p).is_err());
            assert_eq!(hotspots(&p, 10)["ranking"], "inclusive_ns");
        }
    }

    #[test]
    fn sample_capture_counts_only_retained_frames() {
        let p = profile(mixed_fixture(5)).unwrap();
        let out = hotspots(&p, 10);
        assert_eq!(
            out["capture_counts"]["retained_timeline_events"],
            out["sample_counts"]["retained_timeline_events"]
        );
    }

    #[test]
    fn mixed_summary_rejects_bad_collectors_counts_and_timestamps() {
        for (key, value) in [
            ("collector", json!("python-explicit-spans")),
            ("mode", json!("spans")),
        ] {
            let mut v = mixed_fixture(0);
            v["profile"][key] = value;
            assert!(profile(v).is_err());
        }
        for (key, value) in [
            ("total_calls", json!(100)),
            ("incomplete_calls", json!(102)),
            ("threads", json!(0)),
        ] {
            let mut v = mixed_fixture(0);
            v["profile"]["span_summary"][key] = value;
            assert!(profile(v).is_err());
        }
        let mut v = mixed_fixture(0);
        v["profile"]["events"][0]["duration_ns"] = json!(101);
        assert!(profile(v).is_err());
        let mut v = mixed_fixture(0);
        v["profile"]["span_summary"]["functions"][0]["line"] = json!(0);
        assert!(profile(v).is_err());
        let mut v = mixed_fixture(0);
        v["profile"]["span_summary"]["incomplete_calls"] = json!(0);
        v["profile"]["span_summary"]["total_calls"] = json!(100);
        v["profile"]["events"][0]["complete"] = json!(false);
        assert!(profile(v).is_err());
        let mut v = mixed_fixture(0);
        v["profile"]["span_summary"]["total_calls"] = json!(1);
        v["profile"]["span_summary"]["functions"] = json!([]);
        assert!(profile(v).is_err());
    }

    #[test]
    fn measured_sort_is_shared_with_viewer_and_can_be_selected() {
        let mut v = summary_fixture();
        v["profile"]["summary"]["functions"][1]["inclusive_ns"] = json!(1000);
        let p = profile(v).unwrap();
        assert_eq!(hotspots(&p, 10)["rows"][0]["name"], "not_retained");
        assert_eq!(
            hotspot_report(&p, 10, HotspotKind::Auto, Some(HotspotSort::Inclusive)).unwrap()["rows"]
                [0]["name"],
            "outer"
        );
        assert_eq!(
            hotspot_report(&p, 10, HotspotKind::Auto, Some(HotspotSort::Count)).unwrap()["ranking"],
            "recorded_count"
        );
        assert_eq!(
            hotspot_report(&p, 10, HotspotKind::Spans, None).unwrap()["rows"],
            hotspots(&p, 10)["rows"]
        );
        let p = profile(fixture()).unwrap();
        assert_eq!(hotspots(&p, 10)["ranking"], "inclusive_ns");
        let command = InspectCommand::Hotspots {
            input: input(),
            limit: 10,
            kind: HotspotKind::Auto,
            sort: Some(HotspotSort::SelfTime),
        };
        assert!(report(&command, &p).is_err());
    }

    #[test]
    fn legacy_mixed_spans_have_self_time_only_when_span_details_are_complete() {
        let mut v = mixed_fixture(0);
        let p = v["profile"].as_object_mut().unwrap();
        p.remove("span_summary");
        p.remove("sample_summary");
        p.insert("dropped".into(), json!(0));
        p.insert("events".into(), json!([
            {"id":1,"parent":null,"name":"outer","file":"main.py","line":1,"start_ns":0,"duration_ns":90,"thread":1,"kind":"span","complete":true},
            {"id":2,"parent":1,"name":"inner","file":"main.py","line":2,"start_ns":10,"duration_ns":40,"thread":1,"kind":"span","complete":true},
            {"id":3,"parent":1,"name":"sampled","file":"main.py","line":3,"start_ns":50,"duration_ns":20,"thread":1,"kind":"sample","complete":true}
        ]));
        let p = profile(v.clone()).unwrap();
        let spans = hotspot_report(&p, 10, HotspotKind::Spans, None).unwrap();
        assert_eq!(spans["ranking"], "self_ns");
        assert_eq!(spans["excluded_events"], 1);
        assert_eq!(spans["rows"][0]["name"], "outer");
        assert_eq!(spans["rows"][0]["self_ns"], "50");
        assert_eq!(spans["rows"][1]["self_ns"], "40");
        let explained = report(
            &InspectCommand::Explain {
                input: input(),
                event: 1,
            },
            &p,
        )
        .unwrap();
        assert_eq!(explained["self_ns"], 50);
        let explained = report(
            &InspectCommand::Explain {
                input: input(),
                event: 3,
            },
            &p,
        )
        .unwrap();
        assert!(explained["self_ns"].is_null());
        let samples = hotspot_report(&p, 10, HotspotKind::Samples, None).unwrap();
        assert_eq!(samples["excluded_events"], 2);
        assert_eq!(samples["rows"][0]["recorded_count"], 1);
        assert!(samples["rows"][0]["self_ns"].is_null());
        assert!(samples["rows"][0]["inclusive_ns"].is_null());
        for missing in [true, false] {
            let mut broken = v.clone();
            if missing {
                broken["profile"]["dropped"] = json!(1);
            } else {
                broken["profile"]["events"][1]["complete"] = json!(false);
            }
            let out =
                hotspot_report(&profile(broken).unwrap(), 10, HotspotKind::Spans, None).unwrap();
            assert_eq!(out["ranking"], "inclusive_ns");
            assert!(out["rows"][0]["self_ns"].is_null());
        }
    }

    #[test]
    fn explicitly_sampled_events_never_become_measured_calls() {
        for mode in ["trace", "spans"] {
            let mut v = fixture();
            v["profile"]["mode"] = json!(mode);
            v["profile"]["dropped"] = json!(0);
            v["profile"]["events"][1]["kind"] = json!("sample");
            let p = profile(v).unwrap();
            let out = hotspots(&p, 10);
            let row = |name: &str| {
                out["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["name"] == name)
                    .unwrap()
            };
            assert_eq!(row("inner")["recorded_count"], 1);
            assert_eq!(row("outer")["self_ns"], "60");
            let frame = report(
                &InspectCommand::Explain {
                    input: input(),
                    event: 2,
                },
                &p,
            )
            .unwrap();
            assert!(frame["self_ns"].is_null());
        }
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
