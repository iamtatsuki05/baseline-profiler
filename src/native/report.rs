use super::{Result, symbols};
use crate::capture;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use super::collect::{Capture, Totals};
use serde::Serialize;

#[derive(Serialize)]
struct Run<'a> {
    name: &'a str,
    status: &'a Value,
    args: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<&'a Value>,
    metrics: Value,
    profile: Profile<'a>,
}

#[derive(Serialize)]
struct Profile<'a> {
    schema: u8,
    mode: &'static str,
    collector: &'static str,
    duration_ns: u64,
    dropped: u64,
    summary: Value,
    events: Vec<Event<'a>>,
    sources: BTreeMap<String, String>,
    source_omissions: BTreeSet<String>,
    series: Vec<crate::monitor::SensorSeries>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gpu_observation: Option<crate::monitor::GpuObservation>,
}

#[derive(Serialize)]
struct Event<'a> {
    id: u64,
    parent: Option<u64>,
    thread: usize,
    kind: &'static str,
    name: &'a str,
    file: &'a str,
    line: u32,
    start_ns: u64,
    duration_ns: u64,
    complete: bool,
}

fn label(root: &Path, registry: Option<&Path>, path: &Path) -> (String, Option<PathBuf>) {
    let path = root.join(path);
    let resolved = path.canonicalize().ok();
    if let Some(ref file) = resolved
        && let Ok(local) = file.strip_prefix(root)
    {
        return (
            local.to_string_lossy().replace('\\', "/"),
            Some(file.clone()),
        );
    }
    if let (Some(file), Some(registry)) = (&resolved, registry)
        && let Ok(package) = file.strip_prefix(registry)
        && package.components().count() >= 3
    {
        let relative = package.components().skip(1).collect::<PathBuf>();
        return (
            format!(
                "<external>/{}",
                relative.to_string_lossy().replace('\\', "/")
            ),
            Some(file.clone()),
        );
    }
    let parts: Vec<_> = path.iter().map(|s| s.to_string_lossy()).collect();
    let start = parts
        .iter()
        .rposition(|s| s == "src")
        .filter(|i| *i > 0 && parts[*i - 1].contains('-'))
        .map(|i| i - 1)
        .unwrap_or(parts.len().saturating_sub(1));
    (format!("<external>/{}", parts[start..].join("/")), None)
}

fn unique_label(labels: &mut BTreeMap<String, PathBuf>, proposed: String, path: &Path) -> String {
    let identity = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut candidate = proposed.clone();
    let mut index = 2;
    loop {
        match labels.get(&candidate) {
            Some(previous) if previous != &identity => {
                candidate = format!("{proposed} [file {index}]");
                index += 1;
            }
            _ => {
                labels.insert(candidate.clone(), identity);
                return candidate;
            }
        }
    }
}

pub fn save(
    binary: &Path,
    capture: Capture,
    resolver: symbols::Resolver,
    opts: &Value,
    duration: u64,
    mut monitored: crate::monitor::MonitorOutput,
) -> Result<()> {
    const MAX_SAFE: u64 = (1 << 53) - 1;
    if capture.last > duration || duration > MAX_SAFE || capture.base == 0 {
        return Err("invalid native trace clock or image base".into());
    }
    let waits = capture.waits;
    let wait_ns = capture.wait_ns;
    if waits > MAX_SAFE || wait_ns > MAX_SAFE {
        return Err("queue timing exceeds JSON safe integer range".into());
    }
    let base = capture.base;
    let total = capture.total;
    let incomplete = capture.incomplete() as u64;
    let threads = capture.threads();
    let lost = capture.lost;
    let (stats, calls) = capture.finish();
    let kept = calls
        .iter()
        .map(|call| 1 + u64::from(call.elapsed.is_some()))
        .sum::<u64>();
    let dropped = total * 2 - incomplete - kept + lost;
    let registry = if opts["registry"] == true {
        let home =
            std::env::var_os("CARGO_HOME").ok_or("Cargo runner did not provide CARGO_HOME")?;
        let dir = PathBuf::from(home).join("registry/src");
        if dir.try_exists()? {
            Some(dir.canonicalize()?)
        } else {
            None
        }
    } else {
        None
    };
    let pcs: BTreeSet<_> = calls
        .iter()
        .map(|c| c.pc)
        .chain(stats.keys().copied())
        .map(|pc| pc.checked_sub(base).ok_or("invalid native address"))
        .collect::<std::result::Result<_, _>>()?;
    let frames = resolver.resolve(pcs.into_iter().collect())?;
    let root = Path::new(opts["root"].as_str().ok_or("missing workspace")?).canonicalize()?;
    let mut sources = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut labels = BTreeMap::new();
    let mut omissions = BTreeSet::new();
    let mut remaining = 512 * 1024;
    let mut locations = BTreeMap::new();
    for (pc, frame) in &frames {
        if let Some((path, line)) = &frame.location {
            let file = files.entry(path).or_insert_with(|| {
                let (label, local) = label(&root, registry.as_deref(), path);
                let label = unique_label(&mut labels, label, &root.join(path));
                if opts["source"] == true
                    && let Some(local) = local
                    && local.extension().is_some_and(|ext| ext == "rs")
                {
                    let limit = remaining.min(128 * 1024);
                    let mut text = String::new();
                    if local.is_file()
                        && fs::File::open(local)
                            .and_then(|file| file.take(limit + 1).read_to_string(&mut text))
                            .is_ok()
                        && text.len() as u64 <= limit
                    {
                        remaining -= text.len() as u64;
                        sources.insert(label.clone(), text);
                    } else {
                        omissions.insert(label.clone());
                    }
                }
                label
            });
            locations.insert(*pc, (file.clone(), *line));
        }
    }
    let location = |pc: u64| {
        // Schema 1 requires a positive line even for compiler startup stubs.
        let offset = pc - base;
        let (file, line) = locations
            .get(&offset)
            .map(|(f, l)| (f.as_str(), *l))
            .unwrap_or(("<no line info>", 1));
        (frames[&offset].name.as_str(), file, line)
    };
    let mut groups = BTreeMap::new();
    for (pc, stat) in stats {
        let group = groups.entry(location(pc)).or_insert_with(Totals::default);
        group.count += stat.count;
        group.inclusive = group
            .inclusive
            .checked_add(stat.inclusive)
            .filter(|n| *n <= MAX_SAFE)
            .ok_or("aggregate exceeds safe integer range")?;
        group.own += stat.own;
    }
    let functions: Vec<_> = groups
        .into_iter()
        .map(|((name, file, line), s)| {
            json!({
                "name":name,"file":file,"line":line,"recorded_count":s.count,
                "inclusive_ns":s.inclusive,"self_ns":s.own
            })
        })
        .collect();
    let summary = json!({"total_calls":total,"incomplete_calls":incomplete,"threads":threads,
        "lost_transitions":lost,"functions":functions});
    let mut events: Vec<_> = calls
        .iter()
        .map(|c| {
            let (name, file, line) = location(c.pc);
            Event {
                id: c.id,
                thread: c.thread,
                name,
                file,
                line,
                kind: "trace",
                parent: c
                    .parent
                    .filter(|parent| calls.binary_search_by_key(parent, |e| e.id).is_ok()),
                start_ns: c.start,
                duration_ns: c.elapsed.unwrap_or(0),
                complete: c.elapsed.is_some(),
            }
        })
        .collect();
    // Separate queues preserve per-thread order. Restore the cross-thread
    // timeline by timestamp after resolving parent IDs in reservation order.
    if threads > 1 {
        events.sort_unstable_by_key(|e| (e.start_ns, e.id));
    }
    monitored.align(0, duration);
    let record = Run {
        name: binary
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("no executable name")?,
        status: &opts["status"],
        args: opts
            .get("metadata")
            .map_or_else(|| json!({}), |m| m["args"].clone()),
        context: opts.get("metadata").and_then(|m| m.get("context")),
        metrics: json!({"wall_time_s":duration as f64/1e9, "native_queue_waits":waits, "native_queue_wait_ns":wait_ns}),
        profile: Profile {
            schema: 1,
            mode: "trace",
            collector: "rust-llvm",
            duration_ns: duration,
            events,
            summary,
            dropped,
            sources,
            source_omissions: omissions,
            series: monitored.series,
            gpu_observation: monitored.gpu_observation,
        },
    };
    if lost > 0 {
        eprintln!("prof: {lost} transitions lost at shutdown");
    }
    let output = Path::new(opts["output"].as_str().ok_or("missing output")?);
    capture::save_recording(output, &record)?;
    let bytes = fs::metadata(output)?.len();
    eprintln!(
        "prof: {total} native calls, {} on timeline, {bytes} bytes",
        calls.len()
    );
    if bytes > 4 * 1024 * 1024 {
        eprintln!(
            "prof: over the default 4 MiB server limit. Use a local viewer or an appropriately configured --max-profile-mib."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redacted_paths_cannot_merge_distinct_sources() {
        let mut labels = BTreeMap::new();
        let first = unique_label(
            &mut labels,
            "<external>/lib.rs".into(),
            Path::new("/one/lib.rs"),
        );
        let other = unique_label(
            &mut labels,
            "<external>/lib.rs".into(),
            Path::new("/two/lib.rs"),
        );
        assert_ne!(first, other);
        assert!(!other.contains("/two"));
        assert_eq!(
            first,
            unique_label(
                &mut labels,
                "<external>/lib.rs".into(),
                Path::new("/one/lib.rs")
            )
        );
        assert_eq!(
            other,
            unique_label(
                &mut labels,
                "<external>/lib.rs".into(),
                Path::new("/two/lib.rs")
            )
        );
    }
}
