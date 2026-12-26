#![cfg(feature = "auto")]
use baseline_profiler::{Recorder, track_task};
use std::future::{Future, pending, poll_fn};
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use std::{io, thread};

fn step<T>(future: Pin<&mut impl Future<Output = T>>) -> Poll<T> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

fn twice() -> impl Future<Output = i32> {
    let mut ready = false;
    poll_fn(move |cx| {
        if ready {
            return Poll::Ready(42);
        }
        ready = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
}

#[test]
fn interleaved_tasks_have_independent_lifetimes() -> io::Result<()> {
    let r = Recorder::new("tasks")?;
    let mut first = pin!(r.task("first", twice())?);
    let mut second = pin!(r.task("second", twice())?);
    assert!(step(first.as_mut()).is_pending());
    assert!(step(second.as_mut()).is_pending());
    thread::sleep(Duration::from_millis(3));
    assert_eq!(step(first.as_mut()), Poll::Ready(42));
    assert_eq!(step(second.as_mut()), Poll::Ready(42));
    let data = serde_json::to_value(r.finish()?)?;
    let tasks = data["profile"]["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    for task in tasks {
        assert_eq!(task["state"], "completed");
        assert_eq!(task["polls"], 2);
        assert!(task["parent"].is_null());
        assert!(task["duration_ns"].as_u64().unwrap() > task["busy_ns"].as_u64().unwrap());
    }
    let events = data["profile"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 4);
    for (i, event) in events.iter().enumerate() {
        assert!(event["parent"].is_null());
        assert_eq!(event["task_id"], i % 2);
    }
    Ok(())
}

#[test]
fn send_future_can_migrate_and_spawn_child_that_outlives_it() -> io::Result<()> {
    let r = Recorder::new("thread migration")?;
    let first = r.task("parent", async { (track_task("child", twice()),) })?;
    let Poll::Ready((child,)) = step(pin!(first)) else {
        panic!()
    };
    let mut child = Box::pin(child);
    assert!(step(child.as_mut()).is_pending());
    thread::spawn(move || assert_eq!(step(child.as_mut()), Poll::Ready(42)))
        .join()
        .unwrap();
    let value = serde_json::to_value(r.finish()?)?;
    let tasks = &value["profile"]["tasks"];
    assert_eq!(tasks[1]["parent"], 0);
    assert_eq!(tasks[1]["polls"], 2);
    let events = &value["profile"]["events"];
    assert_ne!(events[1]["thread"], events[2]["thread"]);
    assert!(events[1]["parent"].is_null());
    Ok(())
}

#[test]
fn cancellation_panic_and_open_futures_are_distinct() -> io::Result<()> {
    let r = Recorder::new("unwind")?;
    drop(r.task("never polled", pending::<()>())?);
    {
        let mut f = pin!(r.task("cancel", pending::<()>())?);
        assert!(step(f.as_mut()).is_pending());
    }
    let f = r.task("panic", async { panic!("sentinel") })?;
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step(pin!(f)))).is_err());
    let value = serde_json::to_value(r.finish()?)?;
    let tasks = &value["profile"]["tasks"];
    assert_eq!(tasks[0]["polls"], 0);
    assert_eq!(tasks[0]["state"], "cancelled");
    assert_eq!(tasks[1]["polls"], 1);
    assert_eq!(tasks[1]["state"], "cancelled");
    assert_eq!(tasks[2]["state"], "panicked");
    let r = Recorder::new("pending")?;
    let _pending = r.task("open", pending::<()>())?;
    assert!(r.finish().is_err());
    Ok(())
}

#[test]
fn nested_polls_keep_both_event_and_task_parents() -> io::Result<()> {
    let r = Recorder::new("nested")?;
    let outer = r.task("outer", async { track_task("inner", twice()).await })?;
    let mut f = pin!(outer);
    assert!(step(f.as_mut()).is_pending());
    assert_eq!(step(f.as_mut()), Poll::Ready(42));
    let value = serde_json::to_value(r.finish()?)?;
    let p = &value["profile"];
    assert_eq!(p["tasks"][1]["parent"], 0);
    for index in [1, 3] {
        assert_eq!(p["events"][index]["parent"], index - 1);
        assert_eq!(p["events"][index]["task_id"], 1);
    }
    Ok(())
}

#[test]
fn automatic_hooks_reject_invalid_locations_and_names_without_poisoning_run() -> io::Result<()> {
    let r = Recorder::new("invalid auto hook")?;
    r.scope(|| {
        assert!(baseline_profiler::__private::enter("", "main.rs", 1).is_none());
        assert!(baseline_profiler::__private::enter("work", "main.rs", 0).is_none());
        drop(baseline_profiler::__private::enter("valid", "main.rs", 1));
    });
    let value = serde_json::to_value(r.finish()?)?;
    assert_eq!(value["profile"]["events"].as_array().unwrap().len(), 1);
    assert_eq!(value["profile"]["events"][0]["name"], "valid");
    assert_eq!(value["profile"]["dropped"], 2);
    Ok(())
}

#[test]
fn continuous_tasks_keep_poll_totals_after_task_budget() -> io::Result<()> {
    let r = Recorder::continuous("long async")?;
    for _ in 0..25_000 {
        let f = r.task("job", async { 42 })?;
        assert_eq!(step(pin!(f)), Poll::Ready(42));
    }
    let v = serde_json::to_value(r.finish()?)?;
    assert_eq!(v["profile"]["summary"]["total_calls"], 25000);
    assert_eq!(v["profile"]["tasks"].as_array().unwrap().len(), 20000);
    assert_eq!(
        v["profile"]["events"].as_array().unwrap().last().unwrap()["task_id"],
        24999
    );
    assert_eq!(v["profile"]["task_summary"]["completed"], 25000);
    Ok(())
}

#[test]
fn continuous_task_outcomes_cover_omitted_details() -> io::Result<()> {
    let r = Recorder::continuous("outcomes")?;
    for _ in 0..20_005 {
        drop(r.task("cancel", pending::<()>())?);
    }
    let f = r.task("panic", async { panic!("sentinel") })?;
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step(pin!(f)))).is_err());
    assert!(r.task("", pending::<()>()).is_err());
    let f = r.task("final", async { 7 })?;
    assert_eq!(step(pin!(f)), Poll::Ready(7));
    let v = serde_json::to_value(r.finish()?)?;
    assert_eq!(
        v["profile"]["task_summary"],
        serde_json::json!({"total_tasks":20007,"completed":1,"cancelled":20005,"panicked":1})
    );
    assert_eq!(v["profile"]["summary"]["lost_transitions"], 1);
    let tasks = v["profile"]["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 20000);
    assert_eq!(tasks.last().unwrap()["id"], 20006);
    for e in v["profile"]["events"].as_array().unwrap() {
        if let Some(id) = e.get("task_id") {
            assert!(tasks.iter().any(|t| &t["id"] == id));
        }
    }
    Ok(())
}
