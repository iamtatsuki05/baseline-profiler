mod child;
mod inner {
    pub mod grandchild;
}

pub fn value(__baseline_profiler_guard: u32) -> u32 {
    __baseline_profiler_guard + child::value() + inner::grandchild::value() + r#type::zero()
}

mod r#type;
