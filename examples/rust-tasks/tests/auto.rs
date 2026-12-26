use baseline_profiler::Recorder;
use baseline_profiler_macros::profile;
use serde_json::Value;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

#[profile]
mod application {
    pub const fn constant() -> u32 {
        2
    }
    #[profile(skip)]
    pub fn excluded() -> u32 {
        3
    }
    #[profile]
    pub fn recurse(n: u32) -> u32 {
        if n == 0 {
            excluded() + constant()
        } else {
            recurse(n - 1)
        }
    }
    pub struct Value(pub u32);
    impl Value {
        pub fn plus<T: Into<u32>>(&self, n: T) -> u32 {
            self.0 + n.into()
        }
        pub async fn ready(&self) -> u32 {
            self.plus(2u32)
        }
    }
    pub trait DefaultMethod {
        fn value(&self) -> u32;
        fn doubled(&self) -> u32 {
            self.value() * 2
        }
    }
    impl DefaultMethod for Value {
        fn value(&self) -> u32 {
            self.0
        }
    }
    pub fn result(error: bool) -> Result<u32, &'static str> {
        if error {
            return Err("sentinel");
        }
        Ok(Value(4).plus(3u32))
    }
    pub fn panics() {
        panic!("sentinel")
    }
    pub async fn work() -> u32 {
        super::YieldOnce(false).await;
        Value(40).ready().await
    }
}

mod from_file {
    baseline_profiler_macros::profile_file!("tests/fixtures/auto_module.rs");
}

struct YieldOnce(bool);
impl Future for YieldOnce {
    type Output = ();
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}
fn events(run: Recorder) -> Vec<Value> {
    serde_json::to_value(run.finish().unwrap()).unwrap()["profile"]["events"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn inline_module_preserves_recursion_returns_and_skips() {
    assert_eq!(application::recurse(2), 5);
    let run = Recorder::new("auto").unwrap();
    run.scope(|| {
        assert_eq!(application::recurse(2), 5);
        assert_eq!(application::result(true), Err("sentinel"));
        assert_eq!(application::result(false), Ok(7));
        use application::DefaultMethod;
        assert_eq!(application::Value(4).doubled(), 8);
    });
    let items = events(run);
    assert_eq!(
        items
            .iter()
            .filter(|e| e["name"].as_str().unwrap().ends_with("::recurse"))
            .count(),
        3
    );
    assert!(!items.iter().any(|e| matches!(
        e["name"].as_str().unwrap().rsplit("::").next(),
        Some("excluded" | "constant")
    )));
    assert!(items.iter().all(|e| e["complete"] == true));
    assert!(
        items
            .iter()
            .any(|e| e["name"].as_str().unwrap().ends_with("::doubled"))
    );
}

#[test]
fn panicking_function_preserves_unwind_and_closes_auto_scope() {
    let run = Recorder::new("panic").unwrap();
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || run.scope(application::panics)
        ))
        .is_err()
    );
    run.scope(|| assert_eq!(application::result(false), Ok(7)));
    let items = events(run);
    assert!(
        items
            .iter()
            .any(|e| e["name"].as_str().unwrap().ends_with("::panics"))
    );
}

#[test]
fn automatic_async_function_keeps_send_and_can_yield() {
    fn is_send(_: &impl Send) {}
    let run = Recorder::new("async auto").unwrap();
    let future = run.task("root", application::work()).unwrap();
    is_send(&future);
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(future.as_mut().poll(&mut cx), Poll::Pending);
    assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(42));
    let items = events(run);
    assert!(
        items
            .iter()
            .any(|e| e["name"].as_str().unwrap().ends_with("::work"))
    );
    assert!(
        items
            .iter()
            .any(|e| e["name"].as_str().unwrap().ends_with("::ready"))
    );
}

#[test]
fn source_tree_retains_file_labels_and_real_lines() {
    let run = Recorder::new("source tree").unwrap();
    run.source_named(
        "tests/fixtures/auto_module.rs",
        include_str!("fixtures/auto_module.rs"),
    )
    .unwrap();
    run.scope(|| assert_eq!(from_file::value(1), 43));
    let record = serde_json::to_value(run.finish().unwrap()).unwrap();
    let profile = &record["profile"];
    let items = profile["events"].as_array().unwrap();
    let root = items
        .iter()
        .find(|e| e["file"] == "tests/fixtures/auto_module.rs")
        .unwrap();
    assert_eq!(root["line"], 6);
    assert!(
        profile["sources"][root["file"].as_str().unwrap()]
            .as_str()
            .unwrap()
            .lines()
            .nth(5)
            .unwrap()
            .contains("fn value")
    );
    for path in [
        "tests/fixtures/auto_module/child.rs",
        "tests/fixtures/auto_module/type.rs",
        "tests/fixtures/auto_module/inner/grandchild.rs",
    ] {
        let child = items.iter().find(|e| e["file"] == path).unwrap();
        assert_eq!(child["line"], 1);
        assert_eq!(child["parent"], root["id"]);
    }
}
