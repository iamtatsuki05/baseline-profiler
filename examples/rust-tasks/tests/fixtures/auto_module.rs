mod child;
mod inner {
    pub mod grandchild;
}

pub fn value() -> u32 {
    child::value() + inner::grandchild::value() + r#type::zero()
}

mod r#type;
