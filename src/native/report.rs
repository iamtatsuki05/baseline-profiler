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

fn decode(data: &[u8], origin: u64, duration: u64) -> Result<(Vec<Call>, u64)> {
    if data.len() < 32 || data.len() > 32 + 40_000 * 24 {
        return Err("invalid native trace length".into());
    }
    let word =
        |bytes: &[u8], n: usize| u64::from_le_bytes(bytes[n * 8..n * 8 + 8].try_into().unwrap());
    let base = word(data, 1);
    let count = word(data, 2);
    if word(data, 0) != 0x50524f4631
        || base == 0
        || count == 0
        || count > 40_000
        || data.len() != 32 + count as usize * 24
    {
        return Err("invalid native trace header".into());
    }
    let mut calls: Vec<Call> = Vec::new();
    let mut threads = BTreeMap::new();
    for row in data[32..].as_chunks::<24>().0 {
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
    Ok((calls, word(data, 3)))
}

fn label(root: &Path, path: &Path) -> (String, Option<PathBuf>) {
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
    let parts: Vec<_> = path.iter().map(|s| s.to_string_lossy()).collect();
    let start = parts
        .iter()
        .rposition(|s| s == "src")
        .map(|i| i.saturating_sub(1))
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
        .take(32 + 40_000 * 24 + 1)
        .read_to_end(&mut data)?;
    let (calls, dropped) = decode(&data, origin, duration)?;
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
                let (label, local) = label(&root, path);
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
    let events:Vec<_>=calls.iter().enumerate().map(|(id,c)|{
        let (file,line)=locations.get(&c.pc).map(|(f,l)|(f.as_str(),*l)).unwrap_or(("<no line info>",1));
        json!({"id":id,"kind":"trace","thread":c.thread,"parent":c.parent,"complete":c.elapsed.is_some(),
            "start_ns":c.start,"duration_ns":c.elapsed.unwrap_or(0),"name":frames[&c.pc].name,
            "file":file,"line":line})
    }).collect();
    for s in &mut series {
        s["points"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p[0].as_u64().is_some_and(|t| t <= duration));
    }
    series.retain(|s| s["points"].as_array().is_some_and(|p| !p.is_empty()));
    let record = json!({"name":binary.file_stem().ok_or("no executable name")?.to_string_lossy(),
        "args":{},"metrics":{"wall_time_s":duration as f64/1e9},
        "profile":{"schema":1,"mode":"trace","collector":"rust-llvm","events":events,"duration_ns":duration,
            "sources":sources,"source_omissions":omissions,"series":series,"dropped":dropped}});
    if dropped > 0 {
        eprintln!("prof: truncated native trace ({dropped} omitted transitions)");
    }
    capture::private_write(
        Path::new(opts["output"].as_str().ok_or("missing output")?),
        &record,
    )?;
    eprintln!("prof: {} native calls", calls.len());
    Ok(())
}
