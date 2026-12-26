//! docs/spec/sync/remote.yaml, Stepped

use std::collections::BTreeSet;
use std::sync::Arc;

use super::rows::PageWatch;
use crate::sync::Timestamp;

/// docs/spec/sync/pages.yaml, Closed, `CatchUp`
#[derive(Debug, Default)]
pub(super) enum Home {
    #[default]
    Awake,
    Lingers(Check),
    /// docs/spec/storage/durability.md, Cached
    Dormant {
        unread: bool,
    },
}

/// docs/spec/sync/pages.yaml, Closed
#[derive(Debug)]
pub(super) enum Check {
    Unread,
    Listed(BTreeSet<String>),
}

/// docs/spec/sync/remote.yaml, Watched
#[derive(Debug, Default)]
pub(super) enum Watch {
    #[default]
    None,
    Owed,
    Open(Box<PageWatch>),
    Renew(Box<PageWatch>),
    Close(Box<PageWatch>),
}

/// docs/spec/sync/remote.yaml, Watched; docs/spec/sync/pages.yaml, Applied
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    Taken,
    Unseen,
    Fenced(Timestamp),
}

impl Watch {
    pub(super) fn held(&self) -> Option<&PageWatch> {
        match self {
            Self::None | Self::Owed => None,
            Self::Open(watch) | Self::Renew(watch) | Self::Close(watch) => Some(watch),
        }
    }

    pub(super) fn held_mut(&mut self) -> Option<&mut PageWatch> {
        if let Self::Open(watch) | Self::Renew(watch) | Self::Close(watch) = self {
            Some(watch)
        } else {
            None
        }
    }

    pub(super) const fn owes(&self) -> bool {
        matches!(self, Self::Owed | Self::Renew(_))
    }

    pub(super) fn take(&mut self) -> Option<Box<PageWatch>> {
        let (next, held) = match std::mem::take(self) {
            Self::None => (Self::None, None),
            Self::Owed => (Self::Owed, None),
            Self::Renew(watch) => (Self::Owed, Some(watch)),
            Self::Open(watch) | Self::Close(watch) => (Self::None, Some(watch)),
        };
        *self = next;
        held
    }

    pub(super) fn owe(&mut self) {
        *self = match std::mem::take(self) {
            Self::None | Self::Owed => Self::Owed,
            Self::Open(watch) | Self::Renew(watch) | Self::Close(watch) => Self::Renew(watch),
        };
    }

    pub(super) fn close(&mut self) {
        *self = match std::mem::take(self) {
            Self::Open(watch) | Self::Close(watch) => Self::Close(watch),
            kept @ (Self::None | Self::Owed | Self::Renew(_)) => kept,
        };
    }

    /// docs/spec/sync/remote.yaml, Watched
    pub(super) fn keep(&mut self) {
        *self = match std::mem::take(self) {
            Self::Close(mut watch) => {
                watch.look = Look::Unseen;
                Self::Open(watch)
            }
            kept @ (Self::None | Self::Owed | Self::Open(_) | Self::Renew(_)) => kept,
        };
    }
}

/// docs/spec/queries/pagination.yaml, Complete
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Confirm {
    #[default]
    Out,
    Entered,
    Lived,
    Stalled,
}

impl Confirm {
    pub(super) const fn lives(self) -> bool {
        matches!(self, Self::Lived | Self::Stalled)
    }

    pub(super) const fn applied(self) -> Self {
        match self {
            Self::Out | Self::Entered => Self::Entered,
            Self::Lived | Self::Stalled => Self::Lived,
        }
    }

    pub(super) const fn unwatched(self) -> Self {
        match self {
            Self::Out | Self::Entered => Self::Out,
            Self::Lived | Self::Stalled => Self::Stalled,
        }
    }
}

/// docs/spec/sync/remote.yaml, Stepped
#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "docs/spec/sync/remote.yaml, Stepped"
)]
pub(super) struct Waits {
    pub home: Home,
    pub watch: Watch,
    pub confirm: Confirm,
    /// docs/spec/sync/hosted.yaml, Printed
    pub printed: bool,
    /// docs/spec/sync/hosted.yaml, Printed
    pub reprinted: Option<Vec<String>>,
    /// docs/spec/queries/watches.yaml, `StoreRefused`
    pub refusing: Option<(Vec<u8>, Option<String>)>,
    /// docs/spec/sync/peers.yaml, Switched
    pub landing: bool,
    /// docs/spec/sync/status.yaml, Scope
    pub reset: bool,
    /// docs/spec/sync/remote.yaml, Transited
    pub unanswered: bool,
    filed: [Option<Due>; DUES],
}

/// docs/spec/sync/remote.yaml, Stepped
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Due {
    Dormant,
    Unsettled,
    Owed,
    Close,
    Look,
    Unseen,
    Restated,
    Entered,
    Lived,
    Stalled,
    Shown,
    Refused,
    Reset,
    Fenced(Option<Timestamp>),
}

const DUES: usize = 10;

impl Waits {
    /// docs/spec/sync/pages.yaml, Watch
    pub(super) fn watched(&mut self, span: &value::Digest, answered: bool, woke: bool) {
        self.watch.keep();
        let held = self.watch.held();
        let watched = held.is_some();
        let moved = held.is_some_and(|watch| woke || watch.span != *span);
        if moved || (watched && !answered) {
            self.watch.close();
        }
        if answered && (!watched || moved) {
            self.watch.owe();
        }
    }

    fn dues(&self) -> [Option<Due>; DUES] {
        let home = match self.home {
            Home::Dormant { .. } => Some(Due::Dormant),
            Home::Lingers(Check::Unread) => Some(Due::Unsettled),
            Home::Awake | Home::Lingers(Check::Listed(_)) => None,
        };
        let owed = self.watch.owes().then_some(Due::Owed);
        let close = matches!(self.watch, Watch::Renew(_) | Watch::Close(_)).then_some(Due::Close);
        let held = self.watch.held();
        let look = held.and_then(|watch| match watch.look {
            Look::Taken => None,
            Look::Unseen if matches!(self.watch, Watch::Open(_)) => Some(Due::Look),
            Look::Unseen => Some(Due::Unseen),
            Look::Fenced(at) => Some(Due::Fenced(Some(at))),
        });
        let restated = held
            .is_some_and(|watch| watch.restated)
            .then_some(Due::Restated);
        let entered = (self.confirm == Confirm::Entered).then_some(Due::Entered);
        let lived = self.confirm.lives().then_some(Due::Lived);
        let stalled = (self.confirm == Confirm::Stalled).then_some(Due::Stalled);
        [
            home,
            owed,
            close,
            look,
            restated,
            entered.or(lived),
            stalled,
            self.landing.then_some(Due::Shown),
            self.refusing.is_some().then_some(Due::Refused),
            self.reset.then_some(Due::Reset),
        ]
    }
}

/// docs/spec/sync/remote.yaml, Stepped; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Index {
    due: BTreeSet<(Due, Arc<str>)>,
    pub dormant: usize,
    pub reset: usize,
}

impl Index {
    pub(super) fn file(
        &mut self,
        page_id: &Arc<str>,
        waits: &mut Waits,
        unanswered: &mut BTreeSet<Arc<str>>,
    ) {
        if waits.unanswered {
            unanswered.insert(Arc::clone(page_id));
        } else {
            unanswered.remove(page_id);
        }
        let dues = waits.dues();
        self.moved(page_id, waits, dues);
    }

    pub(super) fn drop(
        &mut self,
        page_id: &Arc<str>,
        waits: &mut Waits,
        unanswered: &mut BTreeSet<Arc<str>>,
    ) {
        unanswered.remove(page_id);
        self.moved(page_id, waits, [None; DUES]);
    }

    fn moved(&mut self, page_id: &Arc<str>, waits: &mut Waits, dues: [Option<Due>; DUES]) {
        let filed = std::mem::replace(&mut waits.filed, dues);
        for due in filed.into_iter().flatten() {
            if !dues.contains(&Some(due)) {
                self.due.remove(&(due, Arc::clone(page_id)));
                match due {
                    Due::Dormant => self.dormant -= 1,
                    Due::Reset => self.reset -= 1,
                    _ => {}
                }
            }
        }
        for due in dues.into_iter().flatten() {
            if !filed.contains(&Some(due)) {
                self.due.insert((due, Arc::clone(page_id)));
                match due {
                    Due::Dormant => self.dormant += 1,
                    Due::Reset => self.reset += 1,
                    _ => {}
                }
            }
        }
    }

    pub(super) fn of(&self, due: Due) -> impl Iterator<Item = &Arc<str>> {
        self.due
            .range((due, Arc::<str>::default())..)
            .take_while(move |(at, _)| *at == due)
            .map(|(_, page_id)| page_id)
    }

    pub(super) fn any(&self, due: Due) -> bool {
        self.of(due).next().is_some()
    }

    pub(super) fn first(&self, due: Due) -> Option<Arc<str>> {
        self.of(due).next().map(Arc::clone)
    }

    pub(super) fn fenced(&self) -> Option<(Timestamp, Arc<str>)> {
        self.due
            .range((Due::Fenced(None), Arc::<str>::default())..)
            .next()
            .and_then(|(due, page_id)| match due {
                Due::Fenced(at) => Some(((*at)?, Arc::clone(page_id))),
                _ => None,
            })
    }
}
