use std::ffi::c_void;

use binding::{Failure, Reply};
use zeroize::Zeroize as _;

use super::{CemBuffer, CemSlice};
use crate::{Performer, Turn};

/// What a platform performs for its store's core, filled by the platform and handed to its open.
/// Each turn's effects cross as the core encoded them (`CoreEffect`, behind the turn's header, as
/// `Reply` frames it): `perform` is lent the effects the platform performs itself
/// (`BINDING_DECLARATION.performer`) for the call, which copies what it keeps, so a turn that
/// carried a seed is wiped here once read (docs/spec/sync/keys.yaml, Slot); `app` is handed every
/// other effect, each a reply of its own in the turn's order, called on the store's thread and
/// freed by the platform with `cem_buffer_free`; once the store failed, `app` is handed the failed
/// reply. Each completion returns through
/// `cem_give`. `release` is called once, last, when the store has closed. Each is handed
/// `context`.
#[repr(C)]
pub struct CemPerformer {
    pub context: *mut c_void,
    pub perform: extern "C" fn(*mut c_void, CemSlice),
    pub app: extern "C" fn(*mut c_void, CemBuffer),
    pub release: extern "C" fn(*mut c_void),
}

// SAFETY: `cem_open_path`'s contract requires each function to accept `context` on any thread.
unsafe impl Send for CemPerformer {}

impl Performer for CemPerformer {
    fn perform(&mut self, turn: Turn) -> Result<(), Failure> {
        let sealed = turn.sealed();
        let (performed, app) = turn.split();
        if let Some(mut performed) = performed {
            (self.perform)(self.context, CemSlice::of(&performed));
            if sealed {
                performed.zeroize();
            }
        }
        if let Some(app) = app {
            (self.app)(self.context, CemBuffer::from_vec(app));
        }
        Ok(())
    }

    fn failed(&mut self, failure: &Failure) {
        (self.app)(self.context, CemBuffer::from_vec(Reply::failed(failure)));
    }
}

impl Drop for CemPerformer {
    fn drop(&mut self) {
        (self.release)(self.context);
    }
}
