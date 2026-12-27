//! docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Succeeded

use sequence::room::Era;

pub(super) type Entry = ([u8; 32], Era);

/// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Succeeded
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Log {
    Fresh { successions: u32 },
    Open(Vec<Vec<Entry>>),
    Read(Vec<Vec<Entry>>),
}

impl Log {
    const fn genesis(successions: u32) -> Entry {
        (
            [0; 32],
            Era {
                successions,
                removals: 0,
            },
        )
    }

    pub(super) fn roots(&self) -> &[Vec<Entry>] {
        match self {
            Self::Fresh { .. } => &[],
            Self::Open(roots) | Self::Read(roots) => roots,
        }
    }

    pub(super) fn first(&self) -> u32 {
        match self {
            Self::Fresh { successions } => *successions,
            Self::Open(roots) | Self::Read(roots) => roots
                .first()
                .and_then(|log| log.first())
                .map_or_default(|(_, era)| era.successions),
        }
    }

    pub(super) fn entry(&self, root: usize, at: usize) -> Option<Entry> {
        match self {
            Self::Fresh { successions } => {
                (root == 0 && at == 0).then(|| Self::genesis(*successions))
            }
            Self::Open(roots) | Self::Read(roots) => roots.get(root)?.get(at).copied(),
        }
    }

    pub(super) fn head(&self) -> Entry {
        match self {
            Self::Fresh { successions } => Self::genesis(*successions),
            Self::Open(roots) | Self::Read(roots) => roots
                .last()
                .and_then(|log| log.last())
                .copied()
                .unwrap_or_default(),
        }
    }

    pub(super) fn length(&self) -> u32 {
        let held = self.roots().last().map_or(1, Vec::len);
        u32::try_from(held.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    pub(super) fn succeeded(&self) -> u32 {
        u32::try_from(self.roots().len().saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub(super) fn root(&mut self, successions: u32) {
        match self {
            Self::Fresh { successions: held } => *held = successions,
            Self::Open(roots) | Self::Read(roots) => {
                if let [log] = roots.as_mut_slice()
                    && log.len() == 1
                {
                    *log = vec![Self::genesis(successions)];
                }
            }
        }
    }

    pub(super) fn grow(&mut self, entry: Entry) {
        match self {
            Self::Fresh { successions } => {
                *self = Self::Open(vec![vec![Self::genesis(*successions), entry]]);
            }
            Self::Open(roots) | Self::Read(roots) => {
                if let Some(log) = roots.last_mut() {
                    log.push(entry);
                }
            }
        }
    }

    pub(super) fn succeed(&mut self, entry: Entry) {
        match self {
            Self::Fresh { successions } => {
                *self = Self::Open(vec![vec![Self::genesis(*successions)], vec![entry]]);
            }
            Self::Open(roots) => roots.push(vec![entry]),
            Self::Read(roots) => {
                let mut roots = std::mem::take(roots);
                roots.push(vec![entry]);
                *self = Self::Open(roots);
            }
        }
    }

    pub(super) fn answer(&mut self, read: bool) {
        match (&mut *self, read) {
            (Self::Fresh { successions }, true) => {
                *self = Self::Read(vec![vec![Self::genesis(*successions)]]);
            }
            (Self::Open(roots), true) => *self = Self::Read(std::mem::take(roots)),
            (Self::Read(roots), false) => *self = Self::Open(std::mem::take(roots)),
            (Self::Fresh { .. } | Self::Open(_), false) | (Self::Read(_), true) => {}
        }
    }
}
