//! docs/spec/sync/peers.yaml, Room

use seal::layout::Kind;
use seal::{Audience, Held, Log};

use super::{Author, BTreeMap, BTreeSet, Key};

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Members {
    roots: BTreeMap<Key, Account>,
    places: BTreeMap<u32, Key>,
    authors: BTreeMap<Author, Key>,
    /// docs/spec/sync/peers.yaml, Seated
    keys: BTreeMap<(Key, Key), Author>,
    vacated: BTreeSet<Author>,
}

/// docs/spec/sync/peers.yaml, Room
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Account {
    pub place: u32,
    pub admitted: Key,
}

impl Members {
    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn audience(log: &Audience, held: &dyn Held) -> Self {
        let mut members = Self::default();
        for member in log.members().filter(|member| member.kind == Kind::Account) {
            let (Some((_, at)), Some(account)) =
                (log.admitted(&member.key), held.account(&member.key))
            else {
                continue;
            };
            let Some(admitted) = log.digests().get(usize::try_from(at).unwrap_or(usize::MAX))
            else {
                continue;
            };
            let place = u32::try_from(at.saturating_add(1)).unwrap_or(u32::MAX);
            let author = |at: u64| Author {
                account: place,
                device: u32::try_from(at.saturating_add(1)).unwrap_or(u32::MAX),
            };
            members.admit(
                member.key,
                Account {
                    place,
                    admitted: *admitted,
                },
            );
            for device in account
                .members()
                .filter(|device| device.kind == Kind::Device)
            {
                if let Some(at) = account.seated(&device.key) {
                    members.sit(member.key, author(at), device.key);
                }
            }
            members.vacated.extend(account.vacated().map(author));
        }
        members
    }

    /// docs/spec/sync/peers.yaml, Scope, Room
    #[must_use]
    pub fn account(log: &Log) -> Self {
        let author = |account: u32| Author { account, device: 1 };
        let place = |at: u64| u32::try_from(at.saturating_add(1)).ok();
        let mut members = Self::default();
        for member in log.members().filter(|member| member.kind == Kind::Device) {
            let Some((at, place)) = log
                .seated(&member.key)
                .and_then(|at| Some((at, place(at)?)))
            else {
                continue;
            };
            let admitted = usize::try_from(at)
                .ok()
                .and_then(|at| log.digests().get(at))
                .copied()
                .unwrap_or_default();
            members.admit(member.key, Account { place, admitted });
            members.sit(*log.root(), author(place), member.key);
        }
        members.vacated = log.vacated().filter_map(place).map(author).collect();
        members
    }

    fn admit(&mut self, root: Key, account: Account) {
        self.places.insert(account.place, root);
        self.roots.insert(root, account);
    }

    fn sit(&mut self, root: Key, author: Author, key: Key) {
        self.authors.insert(author, key);
        self.keys.insert((key, root), author);
    }

    /// docs/spec/sync/peers.yaml, Seated
    #[must_use]
    pub fn seat(&self, root: &Key, key: &Key) -> Option<Author> {
        self.keys.get(&(*key, *root)).copied()
    }

    /// docs/spec/sync/peers.yaml, Seated
    #[must_use]
    pub fn names(&self, key: &Key) -> bool {
        self.keys
            .range((*key, [0; 32])..=(*key, [u8::MAX; 32]))
            .next()
            .is_some()
    }

    #[must_use]
    pub fn key(&self, author: Author) -> Option<&Key> {
        self.authors.get(&author)
    }

    pub fn authors(&self) -> impl Iterator<Item = &Author> + '_ {
        self.authors.keys()
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn vacated(&self) -> impl Iterator<Item = &Author> + '_ {
        self.vacated.iter()
    }

    pub fn devices(&self, place: u32) -> impl Iterator<Item = &Key> + '_ {
        let first = Author {
            account: place,
            device: 0,
        };
        let last = Author {
            account: place,
            device: u32::MAX,
        };
        self.authors.range(first..=last).map(|(_, key)| key)
    }

    pub fn keys(&self) -> impl Iterator<Item = (&Key, Author)> + '_ {
        self.keys.iter().map(|((key, _), author)| (key, *author))
    }

    pub fn seats(&self) -> impl Iterator<Item = (&Key, &Account)> + '_ {
        self.roots.iter()
    }

    #[must_use]
    pub fn root(&self, place: u32) -> Option<&Key> {
        self.places.get(&place)
    }

    #[must_use]
    pub fn place(&self, root: &Key) -> Option<u32> {
        self.roots.get(root).map(|account| account.place)
    }

    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn seated(&self, root: &Key) -> Option<u32> {
        self.place(root)
            .filter(|place| self.devices(*place).next().is_some())
    }
}
