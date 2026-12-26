use super::{Result, symbols};
use crate::capture;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

struct Call {
    pc: u64,
    thread: usize,
    parent: Option<usize>,
    start: u64,
    elapsed: Option<u64>,
}

const CAPACITY: usize = 40_000;
const BYTES: usize = 24 + CAPACITY * 24;

fn decode(data: &[u8], origin: u64, duration: u64) -> Result<(Vec<Call>, u64)> {
    if data.len() != BYTES {
        return Err("invalid native trace length".into());
    }
    let word =
        |bytes: &[u8], n: usize| u64::from_le_bytes(bytes[n * 8..n * 8 + 8].try_into().unwrap());
    let base = word(data, 1);
    let count = word(data, 2);
    if word(data, 0) != 0x50524f4632 || base == 0 || count == 0 || count > 9_007_199_254_740_991 {
        return Err("invalid native trace header".into());
    }
    let mut used = 0;
    let mut calls: Vec<Call> = Vec::new();
    let mut threads = BTreeMap::new();
    for row in data[24..].as_chunks::<24>().0.iter().take(count as usize) {
        if word(row, 0) == 0 {
            break;
        }
        used += 1;
        let ns = word(row, 0)
            .checked_sub(origin)
            .filter(|n| *n <= duration)
            .ok_or("invalid native clock")?;
        let next = threads.len() + 1;
        let (thread, stack) = threads
            .entry(word(row, 1))
            .or_insert((next, Vec::<usize>::new()));
        let pc = word(row, 2);
        if pc == 0 {
            let id = stack.pop().ok_or("unpaired native return")?;
            calls[id].elapsed = Some(
                ns.checked_sub(calls[id].start)
                    .ok_or("invalid native interval")?,
            );
        } else {
            let pc = pc.checked_sub(base).ok_or("invalid code address")?;
            calls.push(Call {
                pc,
                thread: *thread,
                parent: stack.last().copied(),
                start: ns,
                elapsed: None,
            });
            stack.push(calls.len() - 1);
        }
    }
    Ok((calls, count - used))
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

pub fn save(
    binary: &Path,
    log: &Path,
    opts: &Value,
    origin: u64,
    duration: u64,
    mut series: Vec<Value>,
) -> Result<()> {
    let mut data = Vec::new();
    fs::File::open(log)?
        .take((BYTES + 1) as u64)
        .read_to_end(&mut data)?;
    let (mut calls, mut dropped) = decode(&data, origin, duration)?;
    let limit = opts["limit"].as_u64().ok_or("missing event limit")? as usize;
    for call in calls.drain(limit.min(calls.len())..) {
        dropped += 1 + u64::from(call.elapsed.is_some());
    }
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
    let pcs: BTreeSet<_> = calls.iter().map(|c| c.pc).collect();
    let frames = symbols::resolve(binary, pcs.into_iter().collect())?;
    let root = Path::new(opts["root"].as_str().ok_or("missing workspace")?).canonicalize()?;
    let mut sources = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut omissions = BTreeSet::new();
    let mut remaining = 512 * 1024;
    let mut locations = BTreeMap::new();
    for (pc, frame) in &frames {
        if let Some((path, line)) = &frame.location {
            let file = files.entry(path).or_insert_with(|| {
                let (label, local) = label(&root, registry.as_deref(), path);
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
    let events: Vec<_> = calls
        .iter()
        .enumerate()
        .map(|(id, call)| {
            // Schema 1 requires a positive line even for compiler startup stubs.
            let (file, line) = locations
                .get(&call.pc)
                .map(|(f, l)| (f.as_str(), *l))
                .unwrap_or(("<no line info>", 1));
            json!({
                "id":id, "kind":"trace", "thread":call.thread, "parent":call.parent,
                "complete":call.elapsed.is_some(), "start_ns":call.start,
                "duration_ns":call.elapsed.unwrap_or(0), "name":frames[&call.pc].name,
                "file":file, "line":line
            })
        })
        .collect();
    for s in &mut series {
        s["points"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p[0].as_u64().is_some_and(|t| t <= duration));
    }
    series.retain(|s| s["points"].as_array().is_some_and(|p| !p.is_empty()));
    let record = json!({"name":binary.file_stem().ok_or("no executable name")?.to_string_lossy(),
        "status":opts["status"],
        "args":{},"metrics":{"wall_time_s":duration as f64/1e9},
        "profile":{"schema":1,"mode":"trace","collector":"rust-llvm","events":events,"duration_ns":duration,
            "sources":sources,"source_omissions":omissions,"series":series,"dropped":dropped}});
    if dropped > 0 {
        eprintln!("prof: truncated native trace ({dropped} omitted transitions)");
    }
    let output = Path::new(opts["output"].as_str().ok_or("missing output")?);
    capture::private_write(output, &record)?;
    let bytes = fs::metadata(output)?.len();
    eprintln!("prof: {} native calls, {bytes} bytes", calls.len());
    if bytes > 4 * 1024 * 1024 {
        eprintln!(
            "prof: file exceeds the server's 4 MiB import limit. Reduce --max-events or use --no-source."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(rows: &[[u64; 3]], count: u64) -> Vec<u8> {
        let mut data: Vec<_> = [0x50524f4632, 100, count]
            .into_iter()
            .chain(rows.iter().flatten().copied())
            .flat_map(u64::to_le_bytes)
            .collect();
        data.resize(BYTES, 0);
        data
    }

    #[test]
    fn thread_stacks_are_independent_and_unpublished_rows_end_the_trace() {
        let bytes = trace(
            &[
                [20, 2, 110],
                [21, 3, 115],
                [22, 2, 120],
                [23, 2, 0],
                [25, 3, 0],
                [0, 2, 0],
                [27, 2, 0],
            ],
            7,
        );
        let (calls, dropped) = decode(&bytes, 10, 30).unwrap();
        assert_eq!(dropped, 2);
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].elapsed, None);
        assert_eq!(calls[1].parent, None);
        assert_eq!(calls[1].elapsed, Some(4));
        assert_eq!(calls[2].parent, Some(0));
        assert_eq!(calls[2].elapsed, Some(1));
    }

    #[test]
    fn malformed_capture_never_becomes_a_valid_trace() {
        for row in [[11, 1, 0], [11, 1, 20], [50, 1, 120]] {
            assert!(decode(&trace(&[row], 1), 10, 30).is_err());
        }
        assert!(decode(&[], 0, 1).is_err());
    }

    #[test]
    fn full_buffer_counts_omitted_transitions() {
        let rows: Vec<_> = [[12, 1, 110], [13, 1, 0]]
            .into_iter()
            .cycle()
            .take(CAPACITY)
            .collect();
        let (calls, dropped) = decode(&trace(&rows, CAPACITY as u64 + 7), 10, 10).unwrap();
        assert_eq!(dropped, 7);
        assert_eq!(calls.len(), CAPACITY / 2);
    }
}
