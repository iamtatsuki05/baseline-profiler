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

#[test]
fn interleaved_recorders_preserve_span_parents_and_self_time() -> io::Result<()> {
    let a = Recorder::continuous("a")?;
    let b = Recorder::continuous("b")?;
    {
        let _outer = a.span("outer")?;
        b.scope(|| {
            let _inner = a.span("inner").unwrap();
            thread::sleep(Duration::from_millis(1));
        });
        let _sibling = a.span("sibling")?;
    }
    let v = serde_json::to_value(a.finish()?)?;
    let events = &v["profile"]["events"];
    assert_eq!(events[1]["parent"], 0);
    assert_eq!(events[2]["parent"], 0);
    let outer = v["profile"]["summary"]["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "outer")
        .unwrap();
    assert_eq!(
        outer["self_ns"].as_u64().unwrap(),
        events[0]["duration_ns"].as_u64().unwrap()
            - events[1]["duration_ns"].as_u64().unwrap()
            - events[2]["duration_ns"].as_u64().unwrap()
    );
    assert_eq!(
        serde_json::to_value(b.finish()?)?["profile"]["summary"]["total_calls"],
        0
    );
    Ok(())
}

#[test]
fn interleaved_recorders_preserve_task_and_poll_parents() -> io::Result<()> {
    let a = Recorder::new("a")?;
    let b = Recorder::new("b")?;
    let root = a.task("root", async {
        b.scope(|| {
            let _b = b.span("b span").unwrap();
            let child = a
                .task("child", async {
                    track_task("grandchild", async {}).await;
                })
                .unwrap();
            assert!(step(pin!(child)).is_ready());
            drop(baseline_profiler::__private::enter(
                "restored", "test.rs", 1,
            ));
        });
        drop(baseline_profiler::__private::enter(
            "a restored",
            "test.rs",
            1,
        ));
    })?;
    assert!(step(pin!(root)).is_ready());
    let v = serde_json::to_value(a.finish()?)?;
    assert_eq!(v["profile"]["tasks"][1]["parent"], 0);
    assert_eq!(v["profile"]["tasks"][2]["parent"], 1);
    assert_eq!(v["profile"]["events"][1]["parent"], 0);
    assert_eq!(v["profile"]["events"][2]["parent"], 1);
    assert_eq!(v["profile"]["events"][3]["task_id"], 0);
    let v = serde_json::to_value(b.finish()?)?;
    assert_eq!(v["profile"]["events"][1]["name"], "restored");
    assert_eq!(v["profile"]["events"][1]["parent"], 0);
    Ok(())
}

#[test]
fn event_limit_preserves_task_context_across_polls() -> io::Result<()> {
    let r = Recorder::new("event limit")?;
    for _ in 0..19_999 {
        drop(r.span("fill")?);
    }
    let root = r.task("root", async {
        track_task("child", async { track_task("grandchild", twice()).await }).await
    })?;
    let mut root = pin!(root);
    assert!(step(root.as_mut()).is_pending());
    assert!(r.span("over limit").is_err());
    assert_eq!(step(root.as_mut()), Poll::Ready(42));
    assert!(baseline_profiler::__private::enter("outside", "test.rs", 1).is_none());
    let v = serde_json::to_value(r.finish()?)?;
    assert_eq!(v["profile"]["events"].as_array().unwrap().len(), 20_000);
    assert_eq!(v["profile"]["dropped"], 6);
    let tasks = v["profile"]["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 3);
    assert_eq!(tasks[1]["parent"], 0);
    assert_eq!(tasks[2]["parent"], 1);
    for task in tasks {
        assert_eq!(task["state"], "completed");
        assert_eq!(task["polls"], 2);
    }
    Ok(())
}

#[test]
fn context_only_polls_still_reject_out_of_order_guards() -> io::Result<()> {
    let r = Recorder::new("order at capacity")?;
    for _ in 0..20_000 {
        drop(r.span("fill")?);
    }
    let other = Recorder::new("other")?;
    let outer = other.span("outer")?;
    let root = r.task("root", async {
        drop(outer);
        assert!(r.span("invalid order").is_err());
    })?;
    assert!(step(pin!(root)).is_ready());
    assert!(r.finish().is_err());
    assert!(other.finish().is_err());
    Ok(())
}

#[test]
fn task_limit_preserves_automatic_context_and_restores_polling_parent() -> io::Result<()> {
    let r = Recorder::new("task limit")?;
    for _ in 0..19_999 {
        drop(r.task("unpolled", pending::<()>())?);
    }
    let root = r.task("root", async {
        track_task("omitted", async {
            drop(baseline_profiler::__private::enter("nested", "test.rs", 1));
        })
        .await;
        drop(baseline_profiler::__private::enter(
            "restored", "test.rs", 1,
        ));
        let child = track_task("migrated", async {
            drop(baseline_profiler::__private::enter("worker", "test.rs", 1));
            twice().await;
            drop(baseline_profiler::__private::enter("resumed", "test.rs", 1));
        });
        (child,)
    })?;
    let Poll::Ready((child,)) = step(pin!(root)) else {
        panic!()
    };
    let error = match r.task("manual overflow", pending::<()>()) {
        Err(error) => error,
        Ok(_) => panic!("manual task must report capacity exhaustion"),
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(error.to_string(), "recording task limit reached");
    let mut child = Box::pin(child);
    let mut child = thread::spawn(move || {
        assert!(step(child.as_mut()).is_pending());
        assert!(baseline_profiler::__private::enter("leaked", "test.rs", 1).is_none());
        child
    })
    .join()
    .unwrap();
    assert_eq!(step(child.as_mut()), Poll::Ready(()));
    drop(child);
    assert!(baseline_profiler::__private::enter("leaked", "test.rs", 1).is_none());
    let v = serde_json::to_value(r.finish()?)?;
    assert_eq!(v["profile"]["tasks"].as_array().unwrap().len(), 20_000);
    assert_eq!(v["profile"]["dropped"], 3);
    let events = v["profile"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 5);
    let event = |name| events.iter().find(|e| e["name"] == name).unwrap();
    assert!(event("nested")["task_id"].is_null());
    assert_eq!(event("nested")["parent"], event("root")["id"]);
    assert_eq!(event("restored")["task_id"], 19_999);
    assert_eq!(event("restored")["parent"], event("root")["id"]);
    for name in ["worker", "resumed"] {
        assert!(event(name)["task_id"].is_null());
        assert!(event(name)["parent"].is_null());
    }
    assert_ne!(event("worker")["thread"], event("resumed")["thread"]);
    Ok(())
}

#[test]
fn omitted_macro_async_context_survives_panic_and_restores_other_recorder() -> io::Result<()> {
    let r = Recorder::new("macro task limit")?;
    for _ in 0..20_000 {
        drop(r.task("unpolled", pending::<()>())?);
    }
    let child = r.scope(|| {
        baseline_profiler::__private::instrument("macro async", "test.rs", 1, async {
            drop(baseline_profiler::__private::enter(
                "before panic",
                "test.rs",
                1,
            ));
            panic!("sentinel");
        })
    });
    let other = Recorder::new("other")?;
    other.scope(|| {
        let _parent = other.span("other parent").unwrap();
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step(pin!(child)))).is_err()
        );
        drop(baseline_profiler::__private::enter(
            "restored", "test.rs", 1,
        ));
    });
    let v = serde_json::to_value(r.finish()?)?;
    assert_eq!(v["profile"]["dropped"], 1);
    let events = v["profile"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["name"], "before panic");
    assert!(events[0]["task_id"].is_null());
    assert!(events[0]["parent"].is_null());
    let v = serde_json::to_value(other.finish()?)?;
    let events = v["profile"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1]["name"], "restored");
    assert_eq!(events[1]["parent"], 0);
    Ok(())
}
