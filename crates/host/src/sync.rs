//! docs/spec/runtime/host.yaml, Synced

use std::sync::mpsc::{self, Sender};

use binding::Failure;

/// docs/spec/runtime/host.yaml, Synced
pub struct SyncThread(Sender<storage::Fence>);

impl SyncThread {
    /// docs/spec/runtime/host.yaml, Synced
    pub fn open(woken: impl Fn() + Send + 'static) -> Result<Self, Failure> {
        let (fences, handed) = mpsc::channel::<storage::Fence>();
        std::thread::Builder::new()
            .name("convex-embedded-sync".to_owned())
            .spawn(move || {
                for fence in handed {
                    fence.sync();
                    woken();
                }
            })
            .map_err(|_| unstarted())?;
        Ok(Self(fences))
    }
}

impl kernel::Syncer for SyncThread {
    fn sync(&self, fence: storage::Fence) {
        #[expect(
            clippy::unused_result_ok,
            reason = "docs/spec/runtime/host.yaml, Synced"
        )]
        self.0.send(fence).ok();
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unstarted() -> Failure {
    Failure::coded(
        "EMBEDDED_INVARIANT",
        "the store's sync thread could not start",
    )
}
