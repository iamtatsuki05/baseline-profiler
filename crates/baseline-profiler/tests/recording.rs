use baseline_profiler::Recorder;
use serde_json::{Value, json};
use std::{fs, io};

#[test]
fn round_trip_with_nested_calls() -> io::Result<()> {
    let r = Recorder::new("batch")?;
    r.argument("size", 32)?;
    r.argument("compress", false)?;
    r.argument("variant", "small")?;
    let parent = r.span("outer")?;
    let line = line!() + 1;
    let child = r.span("inner")?;
    drop(child);
    drop(parent);
    drop(r.span("next")?);
    r.metric("items", 12usize)?;
    r.metric("items", 15usize)?;
    let mut bytes = Vec::new();
    r.finish()?.write_to(&mut bytes)?;
    let run: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(
        run["args"],
        json!({"size":32, "compress":false, "variant":"small"})
    );
    assert_eq!(run["metrics"]["items"], 15);
    let profile = &run["profile"];
    assert_eq!(profile["schema"], 1);
    assert_eq!(profile["mode"], "spans");
    assert_eq!(profile["dropped"], 0);
    assert_eq!(profile["sources"], json!({}));
    let events = profile["events"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    let end = |e: &Value| e["start_ns"].as_u64().unwrap() + e["duration_ns"].as_u64().unwrap();
    assert!(end(&events[1]) <= end(&events[0]));
    assert!(end(&events[0]) <= events[2]["start_ns"].as_u64().unwrap());
    assert!(end(&events[2]) <= profile["duration_ns"].as_u64().unwrap());
    assert_eq!(events[1]["parent"], events[0]["id"]);
    assert_eq!(events[1]["line"], line);
    assert_eq!(events[1]["file"], file!());
    assert!(events[2]["parent"].is_null());
    assert!(run["metrics"]["wall_time_s"].is_number());
    Ok(())
}

#[test]
fn invalid_values_never_replace_valid_values() -> io::Result<()> {
    assert!(Recorder::new(" ").is_err());
    let r = Recorder::new("batch")?;
    r.argument("size", 1)?;
    assert!(r.argument("size", 2).is_err());
    assert!(r.argument("constructor", true).is_err());
    assert!(r.argument("flag", json!([])).is_err());
    assert!(r.metric("wall_time_s", 0).is_err());
    assert!(r.metric("nan", f64::NAN).is_err());
    assert!(r.metric("x", 1u64 << 53).is_err());
    assert!(r.metric("flag", true).is_err());
    assert!(r.span("").is_err());
    assert_eq!(serde_json::to_value(r.finish()?)?["args"]["size"], 1);
    Ok(())
}

#[test]
fn unfinished_or_out_of_order_spans_invalidate_the_recording() -> io::Result<()> {
    let r = Recorder::new("open")?;
    std::mem::forget(r.span("leaked")?);
    assert!(r.finish().is_err());
    let r = Recorder::new("reversed")?;
    let parent = r.span("outer")?;
    let child = r.span("inner")?;
    drop(parent);
    drop(child);
    assert!(r.finish().is_err());
    Ok(())
}

#[test]
fn opt_in_source_and_exclusive_save() -> io::Result<()> {
    let r = Recorder::new("example")?;
    r.source(include_str!("recording.rs"))?;
    drop(r.span("run")?);
    let recording = r.finish()?;
    let path = std::env::temp_dir().join(format!("prof-save-{}.json", std::process::id()));
    recording.save_new(&path)?;
    let original = fs::read(&path)?;
    assert_eq!(
        recording.save_new(&path).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(original, fs::read(&path)?);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
    }
    fs::remove_file(path)?;
    let data: Value = serde_json::from_slice(&original)?;
    let location = data["profile"]["events"][0]["file"].as_str().unwrap();
    assert_eq!(
        data["profile"]["sources"][location],
        include_str!("recording.rs")
    );
    Ok(())
}

#[test]
fn bounded_recordings_count_rejected_spans() -> io::Result<()> {
    let r = Recorder::new("bounded")?;
    for _ in 0..20_000 {
        drop(r.span("work")?);
    }
    assert!(r.span("extra").is_err());
    let record = r.finish()?;
    let data = serde_json::to_value(record)?;
    assert_eq!(data["profile"]["events"].as_array().unwrap().len(), 20_000);
    assert_eq!(data["profile"]["dropped"], 1);
    Ok(())
}

#[test]
fn scalar_limits_leave_room_for_wall_time() -> io::Result<()> {
    let r = Recorder::new("bounded")?;
    for n in 0..63 {
        let key = format!("v{n}");
        r.argument(&key, n)?;
        r.metric(&key, n)?;
    }
    r.argument("last", 0)?;
    assert!(r.argument("more", 1).is_err());
    assert!(r.metric("more", 1).is_err());
    r.metric("v0", 0.75)?;
    let data = serde_json::to_value(r.finish()?)?;
    assert_eq!(data["metrics"].as_object().unwrap().len(), 64);
    assert_eq!(data["metrics"]["v0"], 0.75);
    Ok(())
}

#[test]
fn continuous_spans_keep_totals_past_detail_budget() -> io::Result<()> {
    let r = Recorder::continuous("long")?;
    for _ in 0..25_000 {
        drop(r.span("work")?);
    }
    drop(r.span("final")?);
    let v = serde_json::to_value(r.finish()?)?;
    assert_eq!(v["profile"]["summary"]["total_calls"], 25001);
    assert_eq!(v["profile"]["events"].as_array().unwrap().len(), 20000);
    assert_eq!(
        v["profile"]["events"].as_array().unwrap().last().unwrap()["name"],
        "final"
    );
    Ok(())
}
