#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

use serde::Serialize;
use serde_json::Value;
use std::borrow::Cow;
#[cfg(not(feature = "auto"))]
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::panic::Location;
use std::path::Path;
use std::time::Instant;

#[cfg(feature = "auto")]
mod tasks;
#[cfg(feature = "auto")]
pub use tasks::track_task;
#[cfg(feature = "auto")]
#[doc(hidden)]
pub mod __private {
    pub use crate::tasks::{enter, instrument};
}

const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
const MAX_EVENTS: usize = 20_000;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn check_name(name: &str, limit: usize) -> io::Result<()> {
    if name.trim().is_empty() || name.len() > limit || name.chars().any(char::is_control) {
        return Err(invalid("invalid name or name too long"));
    }
    Ok(())
}

fn check_key(key: &str) -> io::Result<()> {
    if key.len() > 96
        || !key
            .trim_start_matches("--")
            .starts_with(|c: char| c.is_ascii_alphabetic())
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-/".contains(c))
        || matches!(
            key,
            "constructor" | "prototype" | "toString" | "valueOf" | "hasOwnProperty"
        )
    {
        return Err(invalid("invalid or reserved argument or metric key"));
    }
    Ok(())
}

fn valid_number(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|v| v.abs() <= MAX_SAFE_INTEGER as f64)
}

// Rust source paths may be remapped or built on a different OS than the reader.
fn label(file: &str) -> &str {
    if file.starts_with(['/', '\\'])
        || file.as_bytes().get(1) == Some(&b':')
        || file.split(['/', '\\']).any(|s| s == "..")
    {
        file.rsplit(['/', '\\']).next().unwrap_or(file)
    } else {
        file
    }
}

#[derive(Serialize)]
struct Event {
    id: usize,
    parent: Option<usize>,
    name: Cow<'static, str>,
    #[cfg(feature = "auto")]
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<usize>,
    file: &'static str,
    line: u32,
    start_ns: u64,
    duration_ns: u64,
    thread: u64,
    kind: &'static str,
    complete: bool,
}

#[derive(Serialize)]
struct Profile {
    schema: u8,
    mode: &'static str,
    collector: &'static str,
    duration_ns: u64,
    events: Vec<Event>,
    #[cfg(feature = "auto")]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tasks: Vec<tasks::Task>,
    sources: BTreeMap<&'static str, String>,
    series: [(); 0],
    dropped: u64,
}

/// A completed Run JSON record, usable with the browser and `prof` CLI.
#[derive(Serialize)]
pub struct Recording {
    name: String,
    args: BTreeMap<String, Value>,
    metrics: BTreeMap<String, Value>,
    profile: Profile,
}

impl Recording {
    /// Serialize this recording to a writer. The caller owns flushing the writer.
    pub fn write_to(&self, writer: impl Write) -> io::Result<()> {
        serde_json::to_writer(writer, self)?;
        Ok(())
    }

    /// Create a new JSON file. Never replace an existing path.
    /// On Unix the file is created with owner-only permissions.
    pub fn save_new(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut writer = BufWriter::new(options.open(path)?);
        self.write_to(&mut writer)?;
        writer.flush()
    }
}

struct State {
    run: Recording,
    #[cfg(not(feature = "auto"))]
    current: Option<usize>,
    invalid_order: bool,
    // Keep original paths out of the serialized recording.
    labels: BTreeMap<&'static str, &'static str>,
    last_file: Option<(&'static str, &'static str)>,
}

impl State {
    fn register_file(&mut self, file: &'static str) -> io::Result<&'static str> {
        if let Some((previous, name)) = self.last_file
            && std::ptr::eq(previous, file)
        {
            return Ok(name);
        }
        let name = label(file);
        check_name(name, 4096)?;
        if *self.labels.entry(name).or_insert(file) != file {
            return Err(invalid(
                "distinct call sites have the same redacted file label",
            ));
        }
        self.last_file = Some((file, name));
        Ok(name)
    }
}

/// An in-memory recorder. No global hooks or background tasks.
pub struct Recorder {
    origin: Instant,
    #[cfg(not(feature = "auto"))]
    state: RefCell<State>,
    #[cfg(feature = "auto")]
    state: tasks::Shared,
}

impl Recorder {
    /// Start a run with a nonempty name of at most 128 bytes.
    pub fn new(name: &str) -> io::Result<Self> {
        check_name(name, 128)?;
        let run = Recording {
            name: name.to_owned(),
            args: BTreeMap::new(),
            metrics: BTreeMap::new(),
            profile: Profile {
                schema: 1,
                mode: "spans",
                collector: if cfg!(feature = "auto") {
                    "rust-instrumented"
                } else {
                    "rust-explicit-spans"
                },
                duration_ns: 0,
                events: Vec::new(),
                #[cfg(feature = "auto")]
                tasks: Vec::new(),
                sources: BTreeMap::new(),
                series: [],
                dropped: 0,
            },
        };
        let state = State {
            run,
            #[cfg(not(feature = "auto"))]
            current: None,
            invalid_order: false,
            labels: BTreeMap::new(),
            last_file: None,
        };
        Ok(Self {
            origin: Instant::now(),
            #[cfg(not(feature = "auto"))]
            state: RefCell::new(state),
            #[cfg(feature = "auto")]
            state: tasks::Shared::new(state.into()),
        })
    }

    fn state(&self) -> impl std::ops::DerefMut<Target = State> + '_ {
        #[cfg(not(feature = "auto"))]
        {
            self.state.borrow_mut()
        }
        #[cfg(feature = "auto")]
        {
            self.state.lock().expect("recorder lock poisoned")
        }
    }

    /// Record a configuration value once. Accepts a string, boolean or finite number.
    pub fn argument(&self, key: &str, value: impl Into<Value>) -> io::Result<()> {
        check_key(key)?;
        let value = value.into();
        let valid = match &value {
            Value::Bool(_) => true,
            Value::String(s) => s.len() <= 1024 && !s.chars().any(char::is_control),
            _ => valid_number(&value),
        };
        if !valid {
            return Err(invalid(
                "expected a short string, boolean or JSON-safe number",
            ));
        }
        let args = &mut self.state().run.args;
        if args.len() >= 64 || args.contains_key(key) {
            return Err(invalid(
                "expected up to 64 distinct arguments, each set once",
            ));
        }
        args.insert(key.to_owned(), value);
        Ok(())
    }

    /// Set a scalar metric. The last value wins. `wall_time_s` is reserved.
    pub fn metric(&self, key: &str, value: impl Into<Value>) -> io::Result<()> {
        check_key(key)?;
        let value = value.into();
        if !valid_number(&value) || key == "wall_time_s" {
            return Err(invalid(
                "expected a JSON-safe number and a non-reserved metric name",
            ));
        }
        let metrics = &mut self.state().run.metrics;
        if metrics.len() >= 63 && !metrics.contains_key(key) {
            return Err(invalid("at most 63 explicit metrics per recording"));
        }
        metrics.insert(key.to_owned(), value);
        Ok(())
    }

    /// Attach text for the file calling this method. No file is read automatically.
    #[track_caller]
    pub fn source(&self, text: &str) -> io::Result<()> {
        self.source_named(Location::caller().file(), text)
    }

    /// Attach a known source snapshot for a file instrumented by `profile_file!`.
    /// Supply the same package-relative path used in the macro. No disk access occurs.
    pub fn source_named(&self, file: &'static str, text: &str) -> io::Result<()> {
        let mut state = self.state();
        let file = state.register_file(file)?;
        let sources = &mut state.run.profile.sources;
        if sources.contains_key(file) {
            return Err(invalid("source already attached for this file"));
        }
        sources.insert(file, text.to_owned());
        Ok(())
    }

    /// Start a span at the caller's file and line. Drop guards in reverse order.
    #[track_caller]
    pub fn span(&self, name: &str) -> io::Result<Span<'_>> {
        check_name(name, 4096)?;
        let caller = Location::caller();
        #[cfg(feature = "auto")]
        return tasks::manual(self, name, caller);
        #[cfg(not(feature = "auto"))]
        {
            let mut state = self.state();
            if state.invalid_order {
                return Err(invalid("span guards were dropped out of order"));
            }
            let id = state.run.profile.events.len();
            if id >= MAX_EVENTS {
                state.run.profile.dropped += 1;
                return Err(invalid("recording limit of 20000 spans reached"));
            }
            let file = state.register_file(caller.file())?;
            let parent = state.current;
            state.run.profile.events.push(Event {
                id,
                parent,
                file,
                line: caller.line(),
                name: Cow::Owned(name.to_owned()),
                start_ns: self.origin.elapsed().as_nanos() as u64,
                duration_ns: 0,
                thread: 1,
                kind: "span",
                complete: false,
            });
            state.current = Some(id);
            Ok(Span { recorder: self, id })
        }
    }

    /// Consume this recorder. Fails for unclosed or incorrectly nested spans.
    pub fn finish(self) -> io::Result<Recording> {
        #[cfg(feature = "auto")]
        let mut state = std::sync::Arc::try_unwrap(self.state)
            .map_err(|_| invalid("finish or cancel all tracked tasks before finish"))?
            .into_inner()
            .map_err(|_| invalid("recorder lock poisoned"))?;
        #[cfg(not(feature = "auto"))]
        let mut state = self.state.into_inner();
        let elapsed = self.origin.elapsed();
        #[cfg(not(feature = "auto"))]
        if state.current.is_some() {
            return Err(invalid("open spans at finish"));
        }
        if state.invalid_order {
            return Err(invalid("spans must close in reverse order before finish"));
        }
        if elapsed.as_nanos() > MAX_SAFE_INTEGER as u128 {
            return Err(invalid(
                "elapsed nanoseconds exceed the browser integer range",
            ));
        }
        state.run.profile.duration_ns = elapsed.as_nanos() as u64;
        state
            .run
            .metrics
            .insert("wall_time_s".into(), elapsed.as_secs_f64().into());
        Ok(state.run)
    }
}

/// A scoped timing guard. It cannot cross threads or outlive its recorder.
#[must_use = "bind the guard to a variable for the duration of the operation"]
pub struct Span<'a> {
    #[cfg(not(feature = "auto"))]
    recorder: &'a Recorder,
    #[cfg(not(feature = "auto"))]
    id: usize,
    #[cfg(feature = "auto")]
    _guard: tasks::Guard,
    #[cfg(feature = "auto")]
    _borrow: std::marker::PhantomData<&'a Recorder>,
}

#[cfg(not(feature = "auto"))]
impl Drop for Span<'_> {
    fn drop(&mut self) {
        let now = self.recorder.origin.elapsed().as_nanos() as u64;
        let mut state = self.recorder.state.borrow_mut();
        if state.current != Some(self.id) {
            state.invalid_order = true;
            return;
        }
        let event = &mut state.run.profile.events[self.id];
        event.duration_ns = now.saturating_sub(event.start_ns);
        event.complete = true;
        state.current = event.parent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_and_parent_paths_do_not_disclose_directories() {
        assert_eq!(label("/private/build/src/main.rs"), "main.rs");
        assert_eq!(label(r"C:\build\src\lib.rs"), "lib.rs");
        assert_eq!(label("../other/private.rs"), "private.rs");
        assert_eq!(label("src/bin/start.rs"), "src/bin/start.rs");
    }

    #[test]
    fn redaction_cannot_link_an_event_to_an_unrelated_source() {
        let run = Recorder::new("run").unwrap();
        let mut state = run.state();
        assert_eq!(state.register_file("/a/lib.rs").unwrap(), "lib.rs");
        assert!(state.register_file("/b/lib.rs").is_err());
    }
}
