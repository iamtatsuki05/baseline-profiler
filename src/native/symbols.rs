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
fn batch(binary: &Path, addresses: &[u64]) -> Result<Vec<Frame>> {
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

#[cfg(windows)]
fn batch(binary: &Path, addresses: &[u64]) -> Result<Vec<Frame>> {
    let mut cmd = Command::new(TOOL);
    cmd.args([
        "--output-style=GNU",
        "--relative-address",
        "--no-inlines",
        "--obj",
    ])
    .arg(binary);
    cmd.args(addresses.iter().map(|a| format!("0x{a:x}")));
    let output = checked(cmd)?;
    pairs(&output, addresses, 0)
}

#[cfg(not(target_os = "macos"))]
fn pairs(output: &str, addresses: &[u64], skip: usize) -> Result<Vec<Frame>> {
    let lines: Vec<_> = output.lines().filter(|s| !s.is_empty()).collect();
    if lines.len() != (addresses.len() + skip) * 2 {
        return Err("unexpected native symbolizer output".into());
    }
    Ok(lines[skip * 2..]
        .as_chunks::<2>()
        .0
        .iter()
        .zip(addresses)
        .map(|(pair, pc)| frame(pair[0], pair[1], *pc))
        .collect())
}

#[cfg(any(target_os = "macos", windows))]
pub struct Resolver {
    binary: PathBuf,
}

#[cfg(any(target_os = "macos", windows))]
impl Resolver {
    pub fn new(binary: &Path) -> Result<Self> {
        Ok(Self {
            binary: binary.to_owned(),
        })
    }
    pub fn resolve(self, pcs: Vec<u64>) -> Result<BTreeMap<u64, Frame>> {
        let mut out = BTreeMap::new();
        for group in pcs.chunks(if cfg!(windows) { 512 } else { 4096 }) {
            let frames = batch(&self.binary, group)?;
            if frames.len() != group.len() {
                return Err("incomplete native symbolization".into());
            }
            out.extend(group.iter().copied().zip(frames));
        }
        Ok(out)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub struct Resolver {
    base: u64,
    child: Option<std::process::Child>,
}

#[cfg(not(any(target_os = "macos", windows)))]
impl Drop for Resolver {
    fn drop(&mut self) {
        // The target or reader can fail before a report needs symbols.
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
impl Resolver {
    pub fn new(binary: &Path) -> Result<Self> {
        use std::{io::Write, process::Stdio};
        let mut cmd = Command::new("readelf");
        cmd.env("LC_ALL", "C").args(["-lW"]).arg(binary);
        let headers = checked(cmd)?;
        let base = headers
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
        let base = u64::from_str_radix(base.trim_start_matches("0x"), 16)?;
        let entry = headers
            .lines()
            .find_map(|line| line.trim().strip_prefix("Entry point "))
            .ok_or("ELF image has no entry point")?;
        let entry = u64::from_str_radix(entry.trim().trim_start_matches("0x"), 16)?;
        let child = Command::new(TOOL)
            .args(["-f", "-e"])
            .arg(binary)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut resolver = Self {
            base,
            child: Some(child),
        };
        // Query the ELF entry while the program is running to load debug info.
        // This synthetic address is never included in the recording.
        let input = resolver.child.as_mut().unwrap().stdin.as_mut().unwrap();
        writeln!(input, "0x{entry:x}")?;
        Ok(resolver)
    }

    pub fn resolve(mut self, pcs: Vec<u64>) -> Result<BTreeMap<u64, Frame>> {
        use std::io::{BufWriter, Write};
        let mut child = self.child.take().unwrap();
        let mut input = BufWriter::new(child.stdin.take().unwrap());
        let base = self.base;
        // Both pipes may fill for large programs. Drain output as we send addresses.
        let output = std::thread::scope(|scope| -> Result<_> {
            let addresses = &pcs;
            let writer = scope.spawn(move || -> std::io::Result<()> {
                for pc in addresses {
                    writeln!(input, "0x{:x}", pc.saturating_add(base))?;
                }
                input.flush()
            });
            let output = child.wait_with_output()?;
            let written = writer.join().unwrap();
            if !output.status.success() {
                return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
            }
            written?;
            Ok(String::from_utf8(output.stdout)?)
        })?;
        let frames = pairs(&output, &pcs, 1)?;
        Ok(pcs.into_iter().zip(frames).collect())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn warmup_is_excluded_and_partial_output_is_rejected() {
        let lines = "entry\n??:?\nalpha\nsrc/main.rs:7\nbeta\nsrc/lib.rs:24\n";
        let frames = pairs(lines, &[10, 20], 1).unwrap();
        assert_eq!(frames[0].name, "alpha");
        assert_eq!(frames[1].location, Some((PathBuf::from("src/lib.rs"), 24)));
        assert!(pairs(lines, &[10, 20, 30], 1).is_err());
        assert!(pairs(lines, &[10], 1).is_err());
    }
}
