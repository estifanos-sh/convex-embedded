use std::ffi::c_void;

use binding::{Failure, Reply};
use zeroize::Zeroize as _;

use super::{CemBuffer, CemSlice};
use crate::{Performer, Turn};

/// docs/spec/runtime/host.yaml, Performed, Wiped
#[repr(C)]
pub struct CemPerformer {
    pub context: *mut c_void,
    pub perform: extern "C" fn(*mut c_void, CemSlice),
    pub app: extern "C" fn(*mut c_void, CemBuffer),
    pub release: extern "C" fn(*mut c_void),
}

// SAFETY: docs/spec/runtime/host.yaml, Lent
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
