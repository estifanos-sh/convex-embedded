//! docs/spec/sync/auth/switch.yaml, Paused

use std::marker::PhantomData;

use super::Identity;

/// docs/spec/sync/auth/switch.yaml, Paused
#[derive(Clone, Copy)]
pub(super) struct Signed<'a>(PhantomData<&'a Identity>);

impl<'a> Signed<'a> {
    pub(super) const fn of(identity: &'a Identity) -> Option<Self> {
        match identity {
            Identity::Accepted => Some(Self(PhantomData)),
            Identity::Paused { .. } | Identity::Unaccepted { .. } => None,
        }
    }
}
