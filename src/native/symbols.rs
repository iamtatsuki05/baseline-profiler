use super::Result;
#[cfg(not(target_os = "macos"))]
use super::checked;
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

#[cfg(any(target_os = "macos", test))]
const ATOS_END: &str = "<end-of-offset>";

#[cfg(any(target_os = "macos", test))]
fn rows(mut output: impl std::io::BufRead, addresses: &[u64]) -> std::io::Result<Vec<Frame>> {
    use std::io::{Error, ErrorKind};
    let unexpected = || {
        Error::new(
            ErrorKind::InvalidData,
            "unexpected native symbolizer output",
        )
    };
    let mut frames = Vec::with_capacity(addresses.len());
    let mut line = String::new();
    for &pc in addresses {
        line.clear();
        if output.read_line(&mut line)? == 0 {
            return Err(unexpected());
        }
        let row = line.trim_end_matches(['\r', '\n']);
        if row == ATOS_END {
            return Err(unexpected());
        }
        // With -i, atos can emit a single blank line for an unresolved address.
        let blank = row.is_empty();
        let (name, suffix) = row.split_once(" (in ").unwrap_or((row, ""));
        let position = suffix
            .split_once(") (")
            .and_then(|(_, p)| p.strip_suffix(')'))
            .unwrap_or("");
        // A linker-folded symbol has no unique name. Keep unrelated offsets
        // separate in summaries keyed by name and location.
        let mut entry = frame(name, position, pc);
        if name == "<deduplicated_symbol>" {
            entry.name = format!("<deduplicated +0x{pc:x}>");
        }
        frames.push(entry);
        // The first frame owns the hook. Its inline callers are not extra calls.
        loop {
            line.clear();
            output.read_line(&mut line)?;
            let caller = line.trim_end_matches(['\r', '\n']);
            if caller == ATOS_END {
                break;
            }
            if blank || caller.is_empty() {
                return Err(unexpected());
            }
        }
    }
    if !output.fill_buf()?.is_empty() {
        return Err(unexpected());
    }
    Ok(frames)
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

#[cfg(windows)]
pub struct Resolver {
    binary: PathBuf,
}

#[cfg(windows)]
impl Resolver {
    pub fn new(binary: &Path) -> Result<Self> {
        Ok(Self {
            binary: binary.to_owned(),
        })
    }
    pub fn resolve(self, pcs: Vec<u64>) -> Result<BTreeMap<u64, Frame>> {
        let mut out = BTreeMap::new();
        for group in pcs.chunks(512) {
            let frames = batch(&self.binary, group)?;
            if frames.len() != group.len() {
                return Err("incomplete native symbolization".into());
            }
            out.extend(group.iter().copied().zip(frames));
        }
        Ok(out)
    }
}

#[cfg(not(windows))]
pub struct Resolver {
    base: u64,
    child: Option<std::process::Child>,
}

#[cfg(not(windows))]
impl Drop for Resolver {
    fn drop(&mut self) {
        // The target or reader can fail before a report needs symbols.
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(not(windows))]
impl Resolver {
    #[cfg(target_os = "macos")]
    pub fn new(binary: &Path) -> Result<Self> {
        use std::process::Stdio;
        let child = Command::new(TOOL)
            .args(["-offset", "-fullPath", "-i", "-d", ATOS_END, "-o"])
            .arg(binary)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(Self {
            base: 0,
            child: Some(child),
        })
    }

    #[cfg(not(target_os = "macos"))]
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
        let frames = std::thread::scope(|scope| -> Result<_> {
            let addresses = &pcs;
            let writer = scope.spawn(move || -> std::io::Result<()> {
                for pc in addresses {
                    writeln!(input, "0x{:x}", pc.saturating_add(base))?;
                }
                input.flush()
            });
            #[cfg(target_os = "macos")]
            let reader = {
                // A large binary can produce many megabytes of full source paths.
                // Parse the stream while wait_with_output drains diagnostics.
                let stdout = child.stdout.take().unwrap();
                scope.spawn(move || rows(std::io::BufReader::new(stdout), addresses))
            };
            let output = child.wait_with_output()?;
            let written = writer.join().unwrap();
            if !output.status.success() {
                return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
            }
            written?;
            #[cfg(target_os = "macos")]
            {
                Ok(reader.join().unwrap()?)
            }
            #[cfg(not(target_os = "macos"))]
            pairs(&String::from_utf8(output.stdout)?, addresses, 1)
        })?;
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

#[cfg(test)]
mod atos_tests {
    use super::*;

    #[test]
    fn rows_preserve_order_locations_and_unresolved_addresses() {
        let output = b"alpha (in app) (/tmp/main.rs:7)\r\n<end-of-offset>\r\n\
                       0x20\n<end-of-offset>\n\n<end-of-offset>\n\
                       beta (in app) (/tmp/lib.rs:8)\n<end-of-offset>";
        let frames = rows(&output[..], &[10, 32, 48, 64]).unwrap();
        assert_eq!(frames[0].name, "alpha");
        assert_eq!(frames[0].location, Some((PathBuf::from("/tmp/main.rs"), 7)));
        assert_eq!(frames[1].name, "<unresolved +0x20>");
        assert_eq!(frames[2].name, "<unresolved +0x30>");
        assert_eq!(frames[3].name, "beta");
    }

    #[test]
    fn distinct_offsets_do_not_share_a_placeholder_in_hotspots() {
        let line = "<deduplicated_symbol> (in app) + 67\n<end-of-offset>\n";
        let frames = rows(line.repeat(2).as_bytes(), &[0x10f7, 0x31e7]).unwrap();
        assert_eq!(frames[0].name, "<deduplicated +0x10f7>");
        assert_eq!(frames[1].name, "<deduplicated +0x31e7>");
        assert!(frames.iter().all(|f| f.location.is_none()));
    }

    #[test]
    fn nested_hooks_keep_the_innermost_frame_per_address() {
        let output = b"leaf (in app) (/tmp/lib.rs:8)\nwrapper (in app) (/tmp/main.rs:5)\n\
                       caller (in app) (/tmp/main.rs:9)\n<end-of-offset>\n\
                       caller (in app) (/tmp/main.rs:12)\n<end-of-offset>\n";
        let frames = rows(&output[..], &[1, 2]).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].name, "leaf");
        assert_eq!(frames[0].location, Some((PathBuf::from("/tmp/lib.rs"), 8)));
        assert_eq!(frames[1].name, "caller");
        assert_eq!(
            frames[1].location,
            Some((PathBuf::from("/tmp/main.rs"), 12))
        );
    }

    #[test]
    fn rows_reject_partial_or_extra_groups() {
        assert!(rows(&b"alpha\n"[..], &[10, 32]).is_err());
        assert!(rows(&b"alpha\nbeta\n"[..], &[10]).is_err());
        assert!(rows(&b"<end-of-offset>\n"[..], &[10]).is_err());
        assert!(rows(&b"a\n<end-of-offset>\nb\n"[..], &[10, 20]).is_err());
        assert!(rows(&b"a\n<end-of-offset>\nb\n<end-of-offset>\n"[..], &[10]).is_err());
        assert!(rows(&b"a\n\n<end-of-offset>\n"[..], &[10]).is_err());
        assert!(rows(&b"a\n\xff\n<end-of-offset>\n"[..], &[10]).is_err());
        assert!(rows(&b"\xff\n"[..], &[10]).is_err());
        assert!(rows(&b""[..], &[]).unwrap().is_empty());
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use super::*;

    fn resolver(script: &str) -> Resolver {
        use std::process::Stdio;
        Resolver {
            base: 0,
            child: Some(
                Command::new("/bin/sh")
                    .args(["-c", script])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap(),
            ),
        }
    }

    #[test]
    fn resolver_sends_only_requested_offsets_and_drains_large_output() {
        let pcs: Vec<_> = (1..12000).collect();
        let script = r#"while IFS= read -r pc; do
            echo "symbol_$pc (in app) (/tmp/main.rs:7)"
            echo 'outer (in app) (/tmp/main.rs:10)'
            echo '<end-of-offset>'
            echo 'diagnostic diagnostic diagnostic' >&2
        done"#;
        let frames = resolver(script).resolve(pcs.clone()).unwrap();
        assert_eq!(frames.len(), pcs.len());
        for pc in pcs {
            assert_eq!(frames[&pc].name, format!("symbol_0x{pc:x}"));
            assert_eq!(
                frames[&pc].location,
                Some((PathBuf::from("/tmp/main.rs"), 7))
            );
        }
    }

    #[test]
    fn resolver_rejects_incomplete_and_failed_responses() {
        assert!(
            resolver("cat >/dev/null; printf 'alpha\n'")
                .resolve(vec![10, 20])
                .is_err()
        );
        assert!(resolver("cat >/dev/null; exit 1").resolve(vec![]).is_err());
        assert!(resolver("exit 1").resolve((1..12000).collect()).is_err());
        assert!(
            resolver("cat >/dev/null")
                .resolve(vec![])
                .unwrap()
                .is_empty()
        );
    }
}
