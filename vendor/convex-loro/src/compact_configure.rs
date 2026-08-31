use std::sync::{atomic::AtomicI64, Arc};

#[derive(Clone, Debug)]
pub(crate) struct Configure {
    pub(crate) merge_interval_in_s: Arc<AtomicI64>,
}

impl Default for Configure {
    fn default() -> Self {
        Self {
            merge_interval_in_s: Arc::new(AtomicI64::new(1000)),
        }
    }
}
