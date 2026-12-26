use super::{Result, checked};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug)]
pub struct Frame {
    pub name: String,
    pub location: Option<(PathBuf, u32)>,
}

#[cfg(target_os = "macos")]
const TOOL: &str = "atos";
#[cfg(windows)]
const TOOL: &str = "llvm-symbolizer";
#[cfg(not(any(target_os = "macos", windows)))]
const TOOL: &str = "addr2line";

pub fn check() -> Result<()> {
    let mut cmd = Command::new(TOOL);
    cmd.arg(if cfg!(target_os = "macos") {
        "-h"
    } else {
        "--version"
    });
    cmd.output()
        .map_err(|e| format!("prof cargo requires {TOOL} on PATH: {e}"))?;
    Ok(())
}

fn frame(symbol: &str, position: &str, pc: u64) -> Frame {
    let name = if symbol.is_empty() || symbol == "??" || symbol.starts_with("0x") {
        format!("<unresolved +0x{pc:x}>")
    } else {
        format!("{:#}", rustc_demangle::demangle(symbol))
    };
    let position = position.split(" (discriminator").next().unwrap();
    let location = position.rsplit_once(':').and_then(|(file, line)| {
        let line = line.parse::<u32>().ok()?;
        (line != 0 && file != "??").then(|| (PathBuf::from(file), line))
    });
    Frame { name, location }
}

#[cfg(target_os = "macos")]
fn batch(binary: &Path, addresses: &[u64], _: u64) -> Result<Vec<Frame>> {
    let mut cmd = Command::new(TOOL);
    cmd.args(["-offset", "-fullPath", "-o"]).arg(binary);
    cmd.args(addresses.iter().map(|a| format!("0x{a:x}")));
    let output = checked(cmd)?;
    Ok(output
        .lines()
        .zip(addresses)
        .map(|(row, pc)| {
            let (name, suffix) = row.split_once(" (in ").unwrap_or((row, ""));
            let position = suffix
                .split_once(") (")
                .and_then(|(_, p)| p.strip_suffix(')'))
                .unwrap_or("");
            frame(name, position, *pc)
        })
        .collect())
}

#[cfg(not(target_os = "macos"))]
fn batch(binary: &Path, addresses: &[u64], base: u64) -> Result<Vec<Frame>> {
    let mut cmd = Command::new(TOOL);
    #[cfg(windows)]
    cmd.args([
        "--output-style=GNU",
        "--relative-address",
        "--no-inlines",
        "--obj",
    ])
    .arg(binary);
    #[cfg(not(windows))]
    cmd.args(["-f", "-e"]).arg(binary);
    cmd.args(
        addresses
            .iter()
            .map(|a| format!("0x{:x}", a.saturating_add(base))),
    );
    let output = checked(cmd)?;
    let lines: Vec<_> = output.lines().filter(|s| !s.is_empty()).collect();
    if lines.len() != addresses.len() * 2 {
        return Err("unexpected native symbolizer output".into());
    }
    Ok(lines
        .as_chunks::<2>()
        .0
        .iter()
        .zip(addresses)
        .map(|(pair, pc)| frame(pair[0], pair[1], *pc))
        .collect())
}

pub fn resolve(binary: &Path, pcs: Vec<u64>) -> Result<BTreeMap<u64, Frame>> {
    // ELF executables with a fixed load address need link-time virtual addresses.
    #[cfg(not(any(target_os = "macos", windows)))]
    let base = {
        let mut cmd = Command::new("readelf");
        cmd.env("LC_ALL", "C").args(["-lW"]).arg(binary);
        let output = checked(cmd)?;
        let addr = output
            .lines()
            .find_map(|line| {
                let mut fields = line.split_whitespace();
                if fields.next()? == "LOAD" {
                    fields.nth(1)
                } else {
                    None
                }
            })
            .ok_or("ELF image has no load segment")?;
        u64::from_str_radix(addr.trim_start_matches("0x"), 16)?
    };
    #[cfg(any(target_os = "macos", windows))]
    let base = 0;
    let mut out = BTreeMap::new();
    for group in pcs.chunks(if cfg!(windows) { 512 } else { 4096 }) {
        let frames = batch(binary, group, base)?;
        if frames.len() != group.len() {
            return Err("incomplete native symbolization".into());
        }
        out.extend(group.iter().copied().zip(frames));
    }
    Ok(out)
}
