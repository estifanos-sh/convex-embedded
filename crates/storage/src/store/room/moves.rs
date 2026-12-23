//! docs/spec/sync/peers.yaml, Departed

/// docs/spec/sync/peers.yaml, Departed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    Stay,
    Depart,
}
