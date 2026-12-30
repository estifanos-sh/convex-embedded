//! docs/spec/sync/keys.yaml, Unlocked, Unlock, Approved, Leave

use std::collections::{BTreeMap, BTreeSet};

use binding::Failure;
use remote::KeyringRead;
use seal::layout::{Entry, Kind, Member, Op, Public, Wrap};
use seal::{Code, Device, Entropy, Fingerprint, Invitation, Key, Log, Request};
use value::{Digest, Hex, RingId};

use super::invites::{Join, Joins, Minted, Owe, answered};
use super::{
    Generation, Keys, Owed, Proposed, Ring, Ringed, Wraps, encoded, fixed, keyed, owing, wrap_of,
};

/// docs/spec/sync/keys.yaml, Unlocked
pub(crate) struct Status {
    pub(crate) unlocked: bool,
    pub(crate) link: Option<String>,
    pub(crate) recovery: Option<String>,
    pub(crate) fingerprint: String,
    pub(crate) unverified: Vec<(String, Unverified)>,
    pub(crate) request: Option<String>,
}

/// docs/spec/sync/keys.yaml, Unlocked
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Unverified {
    Unpinned,
    Changed,
}

/// docs/spec/sync/keys.yaml, Unlocked
pub(crate) enum Read<T> {
    Held(T),
    Unloaded,
    Unheld,
    Refused(Failure),
}

impl<T> Read<T> {
    pub(crate) fn of(held: Option<T>, answerable: bool, halted: Option<&Failure>) -> Self {
        match (held, halted) {
            (Some(held), _) => Self::Held(held),
            (None, Some(halted)) if answerable => Self::Refused(halted.clone()),
            (None, _) if answerable => Self::Unloaded,
            (None, _) => Self::Unheld,
        }
    }
}

/// docs/spec/sync/keys.yaml, Unlocked, Labeled
pub(crate) struct Listed {
    pub(crate) device: [u8; 32],
    pub(crate) name: String,
    pub(crate) current: bool,
}

/// docs/spec/sync/keys.yaml, Held
pub(super) enum Asked<T> {
    Unanswered,
    Answered(Option<T>),
}

impl<T: Clone> Asked<T> {
    fn answered(&self, absent: impl FnOnce() -> Moved) -> Result<T, Moved> {
        match self {
            Self::Unanswered => Err(Moved::Waits),
            Self::Answered(None) => Err(absent()),
            Self::Answered(Some(held)) => Ok(held.clone()),
        }
    }
}

/// docs/spec/sync/sealer.yaml, Restated
pub(super) enum Act {
    /// docs/spec/sync/keys.yaml, Linked
    Join {
        root: Digest,
        link: Device,
        wrap: Asked<Wrap>,
        appended: Option<u64>,
    },
    /// docs/spec/sync/keys.yaml, Recovery
    Reset {
        root: Digest,
        rescue: Device,
        wrap: Asked<Wrap>,
        fresh: Option<Code>,
        appended: Option<u64>,
    },
    /// docs/spec/sync/keys.yaml, Recovery
    Confirm,
    /// docs/spec/sync/keys.yaml, Trusted
    Pin { root: Digest },
    /// docs/spec/sync/keys.yaml, Approved
    Approve {
        request: Request,
        public: Asked<Public>,
        appended: Option<u64>,
    },
    /// docs/spec/sync/keys.yaml, Linked
    Revoke { device: [u8; 32] },
    /// docs/spec/sync/keys.yaml, Leave
    Leave {
        appended: Option<u64>,
        left: Option<Result<(), String>>,
    },
    /// docs/spec/sync/keys.yaml, Invited
    Invite {
        name: (String, String),
        url: String,
        minted: Option<(Minted, String)>,
    },
    /// docs/spec/sync/keys.yaml, Invited
    Enter {
        token: String,
        /// docs/spec/sync/keys.yaml, Unlock
        over: Option<Digest>,
        started: Option<Box<Join>>,
        /// docs/spec/sync/keys.yaml, Unlock, Unlocked
        refused: Option<(String, String)>,
    },
}

/// docs/spec/sync/keys.yaml, Unlock
pub(crate) struct Entered {
    pub(crate) audience: String,
    pub(crate) token: String,
}

/// docs/spec/sync/keys.yaml, Invited
pub(crate) struct Linked {
    pub(crate) token: String,
    pub(crate) link: String,
}

/// docs/spec/sync/sealer.yaml, Restated
pub(crate) enum Moved {
    Done,
    /// docs/spec/sync/keys.yaml, Invited
    Linked(Box<Linked>),
    /// docs/spec/sync/keys.yaml, Unlock
    Entered(Box<Entered>),
    /// docs/spec/sync/sealer.yaml, Restated
    Waits,
    Refused(&'static str, String),
    /// docs/spec/sync/keys.yaml, Unlocked
    Halted(Box<Failure>),
}

/// docs/spec/sync/keys.yaml, Recovery
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// docs/spec/sync/keys.yaml, Recovery
    Mint(Digest),
    /// docs/spec/sync/keys.yaml, Recovery
    Show(Digest),
    /// docs/spec/sync/keys.yaml, Recovery
    Renew(Digest),
    /// docs/spec/sync/keys.yaml, Leave
    Leave,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(code: &'static str, message: &str) -> Moved {
    Moved::Refused(code, message.to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown() -> Moved {
    refused(
        "EMBEDDED_INVALID_ARGUMENT",
        "keys.unlock: the value is no link or recovery code of this account, no recovery code this device shows, no fingerprint of an account it holds, and no request an unlocked device approves",
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn offline() -> Moved {
    refused(
        "EMBEDDED_UNHELD",
        "the deployment is out of reach, which answers the account's log",
    )
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Unlocked
    pub(super) fn own_root(&self) -> Option<Digest> {
        if let Some(account) = &*self.account {
            return Some(account.root);
        }
        self.found
            .iter()
            .flatten()
            .find(|root| self.holdings.accounts.contains_key(*root))
            .copied()
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    pub(super) fn unlocked(&self) -> bool {
        let device = self.device.key();
        self.account.as_ref().is_some_and(|account| {
            self.holdings
                .accounts
                .get(&account.root)
                .is_some_and(|log| log.device(&device))
        })
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    pub(crate) fn status(&self, answerable: bool) -> Read<Status> {
        match self.read_root(answerable) {
            Ok(root) => Read::of(self.stated(root), answerable, None),
            Err(halted) => Read::of(None, answerable, halted),
        }
    }

    /// docs/spec/sync/keys.yaml, Unlocked, Held
    fn read_root(&self, answerable: bool) -> Result<Digest, Option<&Failure>> {
        self.own_root()
            .or_else(|| (!answerable).then(|| self.kept_root()).flatten())
            .ok_or_else(|| self.halted())
    }

    /// docs/spec/sync/keys.yaml, Unlocked, Held
    fn kept_root(&self) -> Option<Digest> {
        if self.found.is_some() {
            return None;
        }
        let mut kept = self
            .logs
            .get(&self.user)?
            .iter()
            .filter(|root| self.holdings.accounts.contains_key(*root));
        let root = kept.next().copied();
        kept.next().is_none().then_some(root).flatten()
    }

    fn stated(&self, root: Digest) -> Option<Status> {
        if self.unlocked() {
            return Some(Status {
                unlocked: true,
                link: self.shown().map(|code| code.text()),
                recovery: self
                    .slotted
                    .as_ref()
                    .filter(|(held, _)| *held == root && self.confirmed != Some(root))
                    .map(|(_, code)| code.text()),
                fingerprint: Fingerprint::new(&root).text(),
                unverified: self.unverified(),
                request: None,
            });
        }
        let waiting = self
            .opening()
            .is_some_and(|root| !self.account_wraps.get(&root).is_some_and(Wraps::answered));
        if waiting {
            return None;
        }
        Some(Status {
            unlocked: false,
            link: None,
            recovery: self
                .slotted
                .as_ref()
                .filter(|(held, _)| *held == root)
                .map(|(_, code)| code.text()),
            fingerprint: Fingerprint::new(&root).text(),
            unverified: Vec::new(),
            request: matches!(self.publication, Asked::Answered(Some(())))
                .then(|| Request::new(&self.device, &root).ok())
                .flatten()
                .map(|request| request.text()),
        })
    }

    /// docs/spec/sync/keys.yaml, Unverified, Unlocked
    fn unverified(&self) -> Vec<(String, Unverified)> {
        let mut users: BTreeMap<String, Unverified> = BTreeMap::new();
        let inserted = self
            .owed
            .values()
            .filter(|owed| !owed.removed)
            .map(|owed| ((owed.table.clone(), owed.row.clone()), owed.user.clone()));
        let dropped = self.audiences.iter().flat_map(|(name, audience)| {
            (audience.ring.log.iter())
                .flat_map(|log| self.dropped_held(name, log).into_values())
                .map(move |user| (name.clone(), user))
        });
        for (name, user) in inserted.chain(dropped) {
            if user == self.user {
                continue;
            }
            let Some(audience) = self.audiences.get(&name) else {
                continue;
            };
            let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
                continue;
            };
            let Some(root) = self.pins.get(&user) else {
                continue;
            };
            if log.rooted(named, root).is_ok() || self.fitting(log, named, root).is_some() {
                continue;
            }
            let changed = self
                .logs
                .get(&user)
                .into_iter()
                .flatten()
                .any(|other| other != root && log.rooted(named, other).is_ok());
            let kind = if changed {
                Unverified::Changed
            } else {
                Unverified::Unpinned
            };
            let listed = users.entry(user).or_insert(kind);
            *listed = (*listed).max(kind);
        }
        users.into_iter().collect()
    }

    /// docs/spec/sync/keys.yaml, Labeled
    pub(crate) fn devices(&mut self, answerable: bool) -> Read<Vec<Listed>> {
        let root = match self.read_root(answerable) {
            Ok(root) => root,
            Err(halted) => return Read::of(None, answerable, halted),
        };
        Read::of(self.listed(root), answerable, None)
    }

    fn listed(&mut self, root: Digest) -> Option<Vec<Listed>> {
        let log = self.holdings.accounts.get(&root)?;
        let device = self.device.key();
        let members: Vec<[u8; 32]> = log
            .members()
            .filter(|member| member.kind == Kind::Device)
            .map(|member| member.key)
            .collect();
        let oldest = members
            .iter()
            .filter(|member| !self.labels.contains_key(*member))
            .filter_map(|member| log.label(member).map(|label| label.generation))
            .min()
            .unwrap_or(u32::MAX);
        let keys = self.generations(&root, log, oldest);
        for member in &members {
            if self.labels.contains_key(member) {
                continue;
            }
            let opened = log.label(member).and_then(|label| {
                let (_, key) = keys.iter().find(|(at, _)| *at == label.generation)?;
                seal::unlabel(&root, key, member, &label.nonce, &label.sealed).ok()
            });
            if let Some(name) = opened {
                self.labels.insert(*member, name);
            }
        }
        Some(
            members
                .into_iter()
                .map(|member| Listed {
                    name: self.labels.get(&member).cloned().unwrap_or_default(),
                    current: member == device,
                    device: member,
                })
                .collect(),
        )
    }

    /// docs/spec/sync/seal.yaml, Generational; docs/spec/sync/keys.yaml, Labeled, Trusted
    pub(super) fn generations(&self, root: &Digest, log: &Log, oldest: u32) -> Vec<(u32, Key)> {
        let mut keys: Vec<(u32, Key)> = Vec::new();
        if let Some((newest, _)) = self.account.as_ref().map(|account| &account.opened)
            && let Some(mut at) = log.newest()
            && log.generation(at).is_some_and(|(id, _)| id == newest.id())
        {
            let mut key = newest.clone();
            keys.push((at, key.clone()));
            while at > oldest {
                let Some(older) = log.generation(at - 1).map(|(id, _)| *id) else {
                    break;
                };
                let Some(opened) = log
                    .link(at)
                    .and_then(|link| seal::unlink(root, &key, link, &older).ok())
                else {
                    break;
                };
                key = opened;
                at -= 1;
                keys.push((at, key.clone()));
            }
        }
        keys
    }

    /// docs/spec/sync/keys.yaml, Unlock
    pub(crate) fn unlock(&mut self, entropy: &mut Entropy, text: &str, online: bool) -> Moved {
        let before = self.appended;
        let moved = self.unlocking(entropy, text, online);
        self.restated_by(before, moved)
    }

    /// docs/spec/sync/sealer.yaml, Restated
    pub(super) fn restated_by(&mut self, before: u64, moved: Moved) -> Moved {
        if self.appended != before || !matches!(moved, Moved::Waits) {
            self.restate();
        }
        moved
    }

    fn unlocking(&mut self, entropy: &mut Entropy, text: &str, online: bool) -> Moved {
        if self.act.is_none() {
            match self.start(text, online) {
                Ok(act) => *self.act = Some(act),
                Err(Moved::Waits) if !online => return offline(),
                Err(moved) => return moved,
            }
        }
        self.step(entropy, online)
    }

    /// docs/spec/sync/keys.yaml, Leave
    pub(crate) fn leave(&mut self, entropy: &mut Entropy, device: &str, online: bool) -> Moved {
        let before = self.appended;
        let moved = self.leaving_by(entropy, device, online);
        self.restated_by(before, moved)
    }

    fn leaving_by(&mut self, entropy: &mut Entropy, device: &str, online: bool) -> Moved {
        if self.act.is_none() {
            let Some(device) = fixed::<32>(device) else {
                return refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "keys.remove: the device is no device of this account",
                );
            };
            let current = device == self.device.key();
            if !self.unlocked() && (!current || self.account.is_none()) {
                return refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "keys.remove: this device holds no keys of its account",
                );
            }
            let named = self.own_root().is_some_and(|root| {
                self.holdings.accounts.get(&root).is_some_and(|log| {
                    log.members()
                        .any(|member| member.kind == Kind::Device && member.key == device)
                })
            });
            if !named && !current {
                return refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "keys.remove: the device is no device of this account",
                );
            }
            *self.act = Some(if current {
                Act::Leave {
                    appended: None,
                    left: None,
                }
            } else {
                Act::Revoke { device }
            });
        }
        self.step(entropy, online)
    }

    /// docs/spec/sync/keys.yaml, Unlock, Texts
    fn start(&self, text: &str, online: bool) -> Result<Act, Moved> {
        if let Some(fingerprint) = Fingerprint::decode(text) {
            let own = self.own_root();
            let named = self
                .rings
                .iter()
                .filter(|(root, ring)| {
                    Some(**root) != own
                        && matches!(ring.name(), Some(seal::layout::Name::Account { user }) if *user != self.user)
                        && self.holdings.accounts.contains_key(*root)
                })
                .find(|(root, _)| fingerprint.names(root));
            return match (named, self.unlocked()) {
                (Some((root, _)), true) => Ok(Act::Pin { root: *root }),
                _ => Err(unknown()),
            };
        }
        if let Some(request) = Request::decode(text) {
            return self.approving(request, online);
        }
        if let Some((inviter, invitation)) = Invitation::decode(text) {
            return self.entering(text, inviter, invitation);
        }
        let Some(code) = Code::decode(text) else {
            return Err(unknown());
        };
        if self.unlocked() {
            let member = |code: &Code, root: &Digest| {
                code.member(root, Kind::Recovery)
                    .map(|member| member.key())
                    .ok()
            };
            return match &self.slotted {
                Some((root, shown))
                    if member(shown, root)
                        .is_some_and(|shown| Some(shown) == member(&code, root)) =>
                {
                    Ok(Act::Confirm)
                }
                _ => Err(unknown()),
            };
        }
        for root in self.found.iter().flatten() {
            let Some(log) = self.holdings.accounts.get(root) else {
                continue;
            };
            let link = code.member(root, Kind::Link).map_err(|_| unknown())?;
            if log
                .coded()
                .is_some_and(|coded| coded.key == link.key() && !log.spent(&coded.key))
            {
                return Ok(Act::Join {
                    root: *root,
                    link,
                    wrap: Asked::Unanswered,
                    appended: None,
                });
            }
            let rescue = code.member(root, Kind::Recovery).map_err(|_| unknown())?;
            if log
                .members()
                .any(|member| member.kind == Kind::Recovery && member.key == rescue.key())
            {
                return Ok(Act::Reset {
                    root: *root,
                    rescue,
                    wrap: Asked::Unanswered,
                    fresh: None,
                    appended: None,
                });
            }
        }
        let answered = self.found.as_ref().is_some_and(|found| {
            found
                .iter()
                .all(|root| self.holdings.accounts.contains_key(root))
        });
        Err(if answered || self.blind.is_some() {
            unknown()
        } else {
            Moved::Waits
        })
    }

    /// docs/spec/sync/keys.yaml, Approved
    fn approving(&self, request: Request, online: bool) -> Result<Act, Moved> {
        let Some(own) = self
            .account
            .as_ref()
            .map(|account| account.root)
            .filter(|_| self.unlocked())
        else {
            // docs/spec/sync/keys.yaml, Unlocked
            return Err(match self.status(online) {
                Read::Held(_) => unknown(),
                Read::Unloaded => Moved::Waits,
                Read::Unheld => offline(),
                Read::Refused(failure) => Moved::Halted(Box::new(failure)),
            });
        };
        if !request.names(&own) {
            return Err(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.unlock: the request is a device's signed in to another account",
            ));
        }
        if *request.key() == self.device.key() || !request.strong() {
            return Err(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.unlock: the request names this device, or no key a device may hold",
            ));
        }
        Ok(Act::Approve {
            request,
            public: Asked::Unanswered,
            appended: None,
        })
    }

    /// docs/spec/sync/sealer.yaml, Restated
    fn step(&mut self, entropy: &mut Entropy, online: bool) -> Moved {
        let Some(mut act) = self.act.take() else {
            return Moved::Done;
        };
        let moved = self.advance_act(&mut act, entropy);
        let hosted = match &act {
            Act::Confirm => true,
            Act::Leave { .. } => !self.named_here(),
            _ => false,
        };
        match moved {
            Moved::Waits if !online && !hosted => offline(),
            Moved::Waits => {
                *self.act = Some(act);
                Moved::Waits
            }
            moved => moved,
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one match over every act, each the few steps its record takes"
    )]
    fn advance_act(&mut self, act: &mut Act, entropy: &mut Entropy) -> Moved {
        let device = self.device.key();
        match act {
            Act::Join {
                root,
                link,
                wrap,
                appended,
            } => {
                if self.unlocked() {
                    return Moved::Done;
                }
                let root = *root;
                let Some(log) = self.standing(&root, *appended) else {
                    return Moved::Waits;
                };
                if !log
                    .coded()
                    .is_some_and(|coded| coded.key == link.key() && !log.spent(&coded.key))
                {
                    return unknown();
                }
                let held = match wrap.answered(unknown) {
                    Ok(held) => held,
                    Err(moved) => return moved,
                };
                match self.join_account(entropy, &root, link, &held) {
                    Ok(id) => {
                        *appended = Some(id);
                        Moved::Waits
                    }
                    Err(_) => unknown(),
                }
            }
            Act::Reset {
                root,
                rescue,
                wrap,
                fresh,
                appended,
            } => {
                if self.unlocked() && appended.is_some() {
                    return Moved::Done;
                }
                let root = *root;
                let Some(log) = self.standing(&root, *appended) else {
                    return Moved::Waits;
                };
                if !log
                    .members()
                    .any(|member| member.kind == Kind::Recovery && member.key == rescue.key())
                {
                    return unknown();
                }
                let held = match wrap.answered(unknown) {
                    Ok(held) => held,
                    Err(moved) => return moved,
                };
                if fresh.is_none() {
                    *fresh = self
                        .slotted
                        .take_if(|(held, code)| {
                            *held == root
                                && code
                                    .member(&root, Kind::Recovery)
                                    .is_ok_and(|member| member.key() != rescue.key())
                        })
                        .map(|(_, code)| code);
                }
                let Some(code) = fresh.as_ref() else {
                    return Moved::Waits;
                };
                match self.reset_account(entropy, &root, rescue, &held, code) {
                    Ok(id) => {
                        self.slotted = Some((root, code.clone()));
                        *appended = Some(id);
                        Moved::Waits
                    }
                    Err(_) => unknown(),
                }
            }
            Act::Confirm => {
                if let Some((root, _)) = &self.slotted {
                    self.confirmed = Some(*root);
                    self.unkept.confirmed = Some(*root);
                }
                Moved::Done
            }
            Act::Pin { root } => {
                let root = *root;
                let Some(own) = self.account.as_ref().map(|account| account.root) else {
                    return unknown();
                };
                let pinned = self
                    .holdings
                    .accounts
                    .get(&own)
                    .is_some_and(|log| log.pinned(&root));
                if pinned {
                    return Moved::Done;
                }
                if !self.settled(&own) {
                    return Moved::Waits;
                }
                match self.propose(&own, vec![Op::Pin { root }], Vec::new()) {
                    Ok(_) => Moved::Waits,
                    Err(_) => unknown(),
                }
            }
            Act::Approve {
                request,
                public,
                appended,
            } => {
                let Some(own) = self.account.as_ref().map(|account| account.root) else {
                    return unknown();
                };
                let member = *request.key();
                if self
                    .holdings
                    .accounts
                    .get(&own)
                    .is_some_and(|log| log.device(&member))
                {
                    return Moved::Done;
                }
                let public = match public.answered(|| {
                    refused(
                        "EMBEDDED_INVALID_ARGUMENT",
                        "keys.unlock: the deployment answered no key under the name the request carries",
                    )
                }) {
                    Ok(public) => public,
                    Err(moved) => return moved,
                };
                if self.appending(*appended) || !self.settled(&own) || self.stale() {
                    return Moved::Waits;
                }
                match self.approve(entropy, &own, request, public) {
                    Ok(id) => {
                        *appended = Some(id);
                        Moved::Waits
                    }
                    Err(_) => unknown(),
                }
            }
            Act::Revoke { device: gone } => {
                let gone = *gone;
                let Some(own) = self.account.as_ref().map(|account| account.root) else {
                    return unknown();
                };
                let named = self.holdings.accounts.get(&own).is_some_and(|log| {
                    log.members()
                        .any(|member| member.kind == Kind::Device && member.key == gone)
                });
                if !named {
                    return Moved::Done;
                }
                if !self.settled(&own) || self.stale() {
                    return Moved::Waits;
                }
                match self.revoke(entropy, &gone) {
                    Ok(_) => Moved::Waits,
                    Err(_) => unknown(),
                }
            }
            Act::Enter {
                refused: Some((code, message)),
                ..
            } => answered(code, message.clone()),
            Act::Enter {
                token,
                over,
                started,
                refused: None,
            } => self.enter(token, *over, started),
            Act::Invite { .. } => Moved::Waits,
            Act::Leave { appended, left } => {
                if let Some(left) = left.take() {
                    return match left {
                        Ok(()) => Moved::Done,
                        Err(failure) => Moved::Refused("EMBEDDED_STORAGE", failure),
                    };
                }
                let Some(own) = self.account.as_ref().map(|account| account.root) else {
                    return Moved::Waits;
                };
                let named = self.holdings.accounts.get(&own).is_some_and(|log| {
                    log.members()
                        .any(|member| member.kind == Kind::Device && member.key == device)
                });
                if !named || self.appending(*appended) {
                    return Moved::Waits;
                }
                if !self.settled(&own) {
                    return Moved::Waits;
                }
                let member = Member {
                    kind: Kind::Device,
                    key: device,
                };
                match self.propose(&own, vec![Op::Remove { member }], Vec::new()) {
                    Ok(id) => {
                        *appended = Some(id);
                        Moved::Waits
                    }
                    Err(_) => unknown(),
                }
            }
        }
    }

    fn appending(&self, appended: Option<u64>) -> bool {
        appended.is_some_and(|id| self.proposals.contains_key(&id))
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn standing(&self, root: &Digest, appended: Option<u64>) -> Option<&Log> {
        if self.appending(appended) || !self.settled(root) {
            return None;
        }
        self.holdings.accounts.get(root)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn settled(&self, root: &Digest) -> bool {
        let verified = self
            .holdings
            .accounts
            .get(root)
            .map_or_default(|log| log.length());
        self.rings
            .get(root)
            .is_some_and(|ring| ring.settled(verified))
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn open_joins(&mut self) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let Some(log) = self
            .holdings
            .accounts
            .get(&own)
            .filter(|log| log.sealable())
        else {
            return false;
        };
        if self.joins.as_ref().is_none_or(|joins| joins.of != own) {
            self.joins = Some(Joins {
                of: own,
                opened: 0,
                pins: BTreeMap::new(),
            });
        }
        let opened = self.joins.as_ref().map_or_default(|joins| joins.opened);
        let fresh = log.joined().get(opened..).unwrap_or_default();
        let keys = match fresh.iter().map(|joined| joined.generation).min() {
            Some(oldest) => self.generations(&own, log, oldest),
            None => Vec::new(),
        };
        let Some(joins) = self.joins.as_mut() else {
            return false;
        };
        let before = joins.pins.len();
        let mut rooms = BTreeSet::new();
        joins.opened = log.joined().len();
        for (at, joined) in fresh.iter().enumerate() {
            #[cfg(feature = "counters")]
            self.scanned.set(self.scanned.get() + 1);
            let Some((_, key)) = keys
                .first()
                .and_then(|(newest, _)| newest.checked_sub(joined.generation))
                .and_then(|back| keys.get(usize::try_from(back).ok()?))
                .filter(|(generation, _)| *generation == joined.generation)
            else {
                joins.opened = opened + at;
                break;
            };
            if let Ok(pin) =
                seal::unjoined(&own, key, &joined.signer, (&joined.nonce, &joined.sealed))
            {
                rooms.insert(pin.room);
                joins.pins.insert((pin.room, pin.invite), pin.inviter);
            }
        }
        let opened = joins.pins.len() != before;
        // docs/spec/sync/sealer.yaml, Needed
        let joined: Vec<(String, String)> = self
            .audiences
            .iter()
            .filter(|_| !rooms.is_empty())
            .filter(|(_, held)| held.root().is_some_and(|root| rooms.contains(&root)))
            .map(|(name, _)| name.clone())
            .collect();
        for name in &joined {
            self.need(name);
        }
        for room in &rooms {
            if let Some(name) = self.roots.get(room) {
                self.seats.touch(name);
            }
        }
        opened
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(super) fn joined_room(&self, room: &Digest) -> bool {
        self.joins.as_ref().is_some_and(|joins| {
            joins
                .pins
                .range((*room, [0; 32])..)
                .next()
                .is_some_and(|((at, _), _)| at == room)
        })
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn joined(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        if self.stale() || !self.unlocked() {
            return Ok(false);
        }
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let (Some(ring), Some(log)) = (self.rings.get(&own), self.holdings.accounts.get(&own))
        else {
            return Ok(false);
        };
        if !log.sealable() || !ring.settled(log.length()) {
            return Ok(false);
        }
        let Some(tip) = log.digests().last().copied() else {
            return Ok(false);
        };
        let opened = self.open_joins();
        let Some(joins) = self.joins.as_ref().map(|joins| &joins.pins) else {
            return Ok(false);
        };
        // docs/spec/sync/keys.yaml, Trusted
        let rooms: Vec<Option<(Digest, bool)>> = self
            .links
            .keys()
            .map(|(name, invite)| {
                Some((
                    self.audiences.get(name)?.ring.root()?,
                    self.admitted(name, invite),
                ))
            })
            .collect();
        let mut paid = Vec::new();
        let mut owed = Vec::new();
        for (((name, invite), link), room) in self.links.iter_mut().zip(rooms) {
            let Some((room, admitted)) = room else {
                continue;
            };
            if joins.get(&(room, *invite)) == Some(&link.root) {
                paid.push((name.clone(), *invite));
                continue;
            }
            if !admitted {
                continue;
            }
            if let Owe::Asked { tip: at, .. } | Owe::Refused { tip: at, .. } = link.owe
                && at != tip
            {
                link.owe = Owe::Owed;
            }
            if link.owe == Owe::Owed {
                owed.push((
                    name.clone(),
                    seal::Pin {
                        room,
                        invite: *invite,
                        inviter: link.root,
                    },
                ));
            }
        }
        let unlinked = opened || !paid.is_empty();
        for key in paid {
            self.unkept.unlinked.push(key.1);
            self.links.remove(&key);
            self.seats.touch(&key.0);
        }
        let Some(key) = self
            .account
            .as_ref()
            .filter(|_| !owed.is_empty())
            .map(|account| account.opened.0.clone())
        else {
            return Ok(unlinked);
        };
        let device = self.device.key();
        let ops = owed
            .iter()
            .map(|(_, pin)| seal::joined(entropy, &own, &key, &device, pin))
            .collect::<Result<Vec<Op>, seal::SealError>>()?;
        let id = self.propose(&own, ops, Vec::new())?;
        for (name, pin) in owed {
            if let Some(link) = self.links.get_mut(&(name, pin.invite)) {
                link.owe = Owe::Asked { tip, id };
            }
        }
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn propose(
        &mut self,
        root: &Digest,
        ops: Vec<Op>,
        wraps: Vec<value::Value>,
    ) -> Result<u64, seal::SealError> {
        let ring = self
            .rings
            .get(root)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let mut entries: Vec<Entry> = ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(&mut entries, None, ops)?;
        self.proposed(
            Ringed::Account(*root),
            (&entries, bytes),
            wraps,
            Generation::Kept,
            Vec::new(),
            None,
        )
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn proposed(
        &mut self,
        at: Ringed<'_>,
        (entries, bytes): (&[Entry], Vec<Vec<u8>>),
        wraps: Vec<value::Value>,
        generation: Generation,
        owed: Vec<Owed>,
        invite: Option<value::Object>,
    ) -> Result<u64, seal::SealError> {
        let (root, ring) = match &at {
            Ringed::Account(root) => (Some(*root), self.rings.get(root)),
            Ringed::Audience(name) => {
                let ring = self.audiences.get(*name).map(|audience| &audience.ring);
                (ring.and_then(Ring::root), ring)
            }
        };
        let ring = ring.ok_or(seal::SealError::Malformed("a log"))?;
        let root = root.ok_or(seal::SealError::Malformed("a root"))?;
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        let length = ring.length() + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let tip = match entries.last() {
            Some(last) => last.digest()?,
            None => prev,
        };
        // docs/spec/sync/keys.yaml, Anchored
        let signed = &entries[entries.len().saturating_sub(bytes.len())..];
        let nodes = ring
            .log
            .as_ref()
            .zip(self.account.as_ref())
            .filter(|_| matches!(at, Ringed::Audience(_)))
            .map_or_default(|(log, own)| {
                let added = signed.iter().filter_map(|entry| match &entry.body.op {
                    Op::Add { member, .. } => Some(&member.key),
                    _ => None,
                });
                let joined = signed.iter().filter_map(|entry| match &entry.body.op {
                    Op::Invited { invite, .. } => Some(invite),
                    _ => None,
                });
                let open = log.unended_invites().filter(|_| signed.is_empty());
                log.claimed(
                    std::iter::once(&own.root).chain(added),
                    joined.chain(open),
                    log.killed(),
                )
            });
        // docs/spec/sync/keys.yaml, Reappended
        let old = (self.roots.get(&root)).and_then(|name| {
            self.audiences
                .get(name)?
                .prior
                .as_deref()?
                .ring
                .log
                .as_ref()
        });
        let asked = old.map(|old| {
            let from = signed
                .iter()
                .filter_map(|each| Some(&each.body.from.as_ref()?.tip));
            (*old.root(), old.claimed([], from, u32::MAX))
        });
        let asked = asked.map(|(old, nodes)| (old, self.node_rows(&nodes)));
        let stored = keyed(&bytes);
        let rows = self.node_rows(&nodes);
        let first = self.appended + 1;
        self.claim_ahead(asked);
        let appended = self.append(Some(&root), None, bytes, wraps, Vec::new());
        if !rows.is_empty() {
            self.amend(appended, "claims", value::Value::Array(rows));
        }
        if let Some(invite) = invite {
            self.amend(appended, "invite", value::Value::Object(invite));
        }
        let proposed = Proposed {
            owed,
            generation,
            ..Proposed::out(appended, Vec::new(), (prev, tip), length, stored)
        };
        self.ordering(at, root, (appended, first), proposed);
        Ok(appended)
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn ordering(
        &mut self,
        at: Ringed<'_>,
        root: Digest,
        (appended, first): (u64, u64),
        mut proposed: Proposed,
    ) {
        self.proposals.insert(appended, root);
        for each in &proposed.owed {
            self.lift(&owing(each));
        }
        proposed.calls = self.calls_since(first);
        match at {
            Ringed::Account(_) => {
                if let Some(ring) = self.rings.get_mut(&root) {
                    ring.proposed = Some(proposed);
                }
            }
            Ringed::Audience(name) => {
                if let Some(audience) = self.audiences.get_mut(name) {
                    audience.ring.proposed = Some(proposed);
                }
                self.hold(name);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Linked; docs/spec/sync/keys.yaml, Recovery
    fn opened(
        &self,
        root: &Digest,
        by: &Device,
        wrap: &Wrap,
    ) -> Result<((Key, seal::Holder), bool, Digest), seal::SealError> {
        let log = self
            .holdings
            .accounts
            .get(root)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let opened = log.unwrap(by.holder(), wrap)?;
        let labeled = log.label(&self.device.key()).is_none();
        let ring = self
            .rings
            .get(root)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        Ok((opened, labeled, prev))
    }

    /// docs/spec/sync/keys.yaml, Linked; docs/spec/sync/keys.yaml, Recovery
    fn sealed(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        key: &Key,
        labeled: bool,
        entries: &mut Vec<Entry>,
        mut ops: Vec<Op>,
    ) -> Result<(Vec<Vec<u8>>, value::Value), seal::SealError> {
        let (linked, link_wrap) = self.linking(entropy, root, key)?;
        ops.push(linked);
        if labeled {
            let device = self.device.key();
            let (nonce, sealed) = seal::label(entropy, root, key, &device, &self.label)?;
            ops.push(Op::Labeled { nonce, sealed });
        }
        Ok((self.signed(entries, None, ops)?, link_wrap))
    }

    /// docs/spec/sync/keys.yaml, Linked
    fn join_account(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        link: &Device,
        wrap: &Wrap,
    ) -> Result<u64, seal::SealError> {
        let ((key, holder), labeled, prev) = self.opened(root, link, wrap)?;
        let device = self.device.key();
        let added = Entry::signed(
            link,
            prev,
            None,
            Op::Add {
                member: Member {
                    kind: Kind::Device,
                    key: device,
                },
                seen: None,
                via: Vec::new(),
                public: Some(self.device.holder().published().clone()),
            },
        )?;
        let mut bytes = vec![encoded(&added, Entry::encode)];
        let mut entries = vec![added];
        let ops = vec![Op::Remove {
            member: Member {
                kind: Kind::Link,
                key: link.key(),
            },
        }];
        let (signed, link_wrap) = self.sealed(entropy, root, &key, labeled, &mut entries, ops)?;
        bytes.extend(signed);
        let recipient = *self.device.holder().public();
        let own = seal::wrap(entropy, root, self.device.holder().published(), &key)?;
        self.counted.wrapped += 1;
        let wraps = vec![
            Self::wrap_row(key.id(), Kind::Device, &device, &recipient, &own),
            link_wrap,
        ];
        let wrap = Self::keyring_wrap(*root, *key.id(), device, recipient, &own);
        self.proposed(
            Ringed::Account(*root),
            (&entries, bytes),
            wraps,
            Generation::Joined((key, holder, wrap)),
            Vec::new(),
            None,
        )
    }

    /// docs/spec/sync/keys.yaml, Approved
    fn approve(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        request: &Request,
        public: Public,
    ) -> Result<u64, seal::SealError> {
        let key = self
            .account
            .as_ref()
            .map(|account| account.opened.0.clone())
            .ok_or(seal::SealError::Malformed("an account key"))?;
        let member = *request.key();
        let proof = request.proof(root)?;
        let recipient = *request.name();
        let wrap = seal::wrap(entropy, root, &public, &key)?;
        self.counted.wrapped += 1;
        let row = Self::wrap_row(key.id(), Kind::Device, &member, &recipient, &wrap);
        self.propose(
            root,
            vec![Op::Approved {
                member,
                proof,
                public,
            }],
            vec![row],
        )
    }

    /// docs/spec/sync/keys.yaml, Labeled, Approved
    pub(super) fn relabel(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        if self.stale() {
            return Ok(false);
        }
        let Some((root, key)) = self
            .account
            .as_ref()
            .map(|account| (account.root, account.opened.0.clone()))
        else {
            return Ok(false);
        };
        let device = self.device.key();
        let (Some(ring), Some(log)) = (self.rings.get(&root), self.holdings.accounts.get(&root))
        else {
            return Ok(false);
        };
        if log.approval(&device).is_none()
            || log.label(&device).is_some()
            || log.unkeyed()
            || !ring.settled(log.length())
        {
            return Ok(false);
        }
        let (nonce, sealed) = seal::label(entropy, &root, &key, &device, &self.label)?;
        self.propose(&root, vec![Op::Labeled { nonce, sealed }], Vec::new())?;
        Ok(true)
    }

    /// docs/spec/sync/keys.yaml, Recovery
    fn reset_account(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        rescue: &Device,
        wrap: &Wrap,
        code: &Code,
    ) -> Result<u64, seal::SealError> {
        let ((older, _), labeled, prev) = self.opened(root, rescue, wrap)?;
        let device = self.device.key();
        let gone = Member {
            kind: Kind::Recovery,
            key: rescue.key(),
        };
        let reset = Entry::signed(
            rescue,
            prev,
            None,
            Op::Reset {
                keep: device,
                public: self.device.holder().published().clone(),
            },
        )?;
        let removed = Entry::signed(rescue, reset.digest()?, None, Op::Remove { member: gone })?;
        let mut bytes = vec![
            encoded(&reset, Entry::encode),
            encoded(&removed, Entry::encode),
        ];
        let mut entries = vec![reset, removed];
        let next = code.member(root, Kind::Recovery)?;
        let recipient = *self.device.holder().public();
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let ops = vec![
            Op::Add {
                member: Member {
                    kind: Kind::Recovery,
                    key: next.key(),
                },
                seen: None,
                via: Vec::new(),
                public: Some(next.holder().published().clone()),
            },
            Op::Key {
                id: *key.id(),
                recipient: holder.published().clone(),
                prev: Some(seal::link(entropy, root, &key, &older)?),
            },
        ];
        let (signed, link_wrap) = self.sealed(entropy, root, &key, labeled, &mut entries, ops)?;
        bytes.extend(signed);
        let own = seal::wrap(entropy, root, self.device.holder().published(), &key)?;
        let rescued = seal::wrap(entropy, root, next.holder().published(), &key)?;
        self.counted.wrapped += 2;
        let wraps = vec![
            Self::wrap_row(key.id(), Kind::Device, &device, &recipient, &own),
            Self::wrap_row(
                key.id(),
                Kind::Recovery,
                &next.key(),
                next.holder().public(),
                &rescued,
            ),
            link_wrap,
        ];
        let wrap = Self::keyring_wrap(*root, *key.id(), device, recipient, &own);
        self.proposed(
            Ringed::Account(*root),
            (&entries, bytes),
            wraps,
            Generation::Fresh(Some((key, holder, wrap))),
            Vec::new(),
            None,
        )
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn act_reads(&self, reads: &mut remote::KeyringAsks) {
        if self.own_root().is_some() && !self.unlocked() {
            let public = self.device.holder().public();
            reads.insert(
                KeyringRead::Published(*public),
                super::args(&[("name", super::text(&Hex::encode(public)))]),
            );
        }
        let (kind, root, member): (fn(RingId) -> KeyringRead, _, _) = match &*self.act {
            Some(Act::Join { root, link, .. }) => (KeyringRead::Link, root, link.key()),
            Some(Act::Reset { root, rescue, .. }) => (KeyringRead::Rescue, root, rescue.key()),
            Some(Act::Approve {
                request,
                public: Asked::Unanswered,
                ..
            }) => {
                reads.insert(
                    KeyringRead::Published(*request.name()),
                    super::args(&[("name", super::text(&Hex::encode(request.name())))]),
                );
                return;
            }
            _ => return,
        };
        reads.insert(
            kind(RingId::from_digest(*root)),
            super::args(&[
                ("root", super::text(&Hex::encode(root))),
                ("member", super::text(&Hex::encode(&member))),
            ]),
        );
    }

    /// docs/spec/sync/seal.yaml, Requested
    pub(super) fn act_published(&mut self, name: &[u8; 32], value: &value::Value) -> bool {
        if name == self.device.holder().public() {
            let published = value
                .get("public")
                .and_then(super::bytes_of)
                .and_then(super::public_of)
                .filter(|public| public == self.device.holder().published())
                .map(|_| ());
            let moved = match &self.publication {
                Asked::Unanswered => true,
                Asked::Answered(held) => *held != published,
            };
            self.publication = Asked::Answered(published);
            return moved;
        }
        let Some(Act::Approve {
            request, public, ..
        }) = &mut *self.act
        else {
            return false;
        };
        if request.name() != name {
            return false;
        }
        let published = value
            .get("public")
            .and_then(super::bytes_of)
            .and_then(super::public_of)
            .filter(|held| request.names_public(held));
        *public = Asked::Answered(published);
        true
    }

    /// docs/spec/sync/keys.yaml, Unlock
    pub(super) fn act_wrapped(&mut self, root: &Digest, value: &value::Value) -> bool {
        let answered = Asked::Answered(
            value
                .get("bytes")
                .and_then(super::bytes_of)
                .and_then(wrap_of),
        );
        match &mut *self.act {
            Some(Act::Join { root: at, wrap, .. } | Act::Reset { root: at, wrap, .. })
                if at == root =>
            {
                *wrap = answered;
                true
            }
            _ => false,
        }
    }

    /// docs/spec/sync/sealer.yaml, Restated
    pub(crate) const fn appends_signed(&self) -> u64 {
        self.appended
    }

    /// docs/spec/sync/keys.yaml, Recovery
    pub(crate) fn recovery_wanted(&mut self) -> Option<Wanted> {
        match &*self.act {
            Some(Act::Leave { left: None, .. }) if !self.named_here() => {
                return Some(Wanted::Leave);
            }
            Some(Act::Reset {
                root,
                rescue,
                fresh: None,
                ..
            }) => {
                let stale = self.slotted.as_ref().is_some_and(|(held, code)| {
                    held == root
                        && code
                            .member(root, Kind::Recovery)
                            .is_ok_and(|member| member.key() == rescue.key())
                });
                return Some(if stale {
                    Wanted::Renew(*root)
                } else {
                    Wanted::Mint(*root)
                });
            }
            _ => {}
        }
        if let Some(root) = self.recovering() {
            return Some(Wanted::Mint(*root));
        }
        if !self.unlocked() {
            return self.own_root().map(Wanted::Show);
        }
        let root = self.account.as_ref()?.root;
        self.minted(&root).then_some(Wanted::Show(root))
    }

    /// docs/spec/sync/keys.yaml, Unlocked
    fn named_here(&self) -> bool {
        let device = self.device.key();
        self.account.as_ref().is_some_and(|account| {
            self.holdings
                .accounts
                .get(&account.root)
                .is_some_and(|log| {
                    log.members()
                        .any(|member| member.kind == Kind::Device && member.key == device)
                })
        })
    }

    /// docs/spec/sync/keys.yaml, Recovery
    fn minted(&mut self, root: &Digest) -> bool {
        let Some(log) = self.holdings.accounts.get(root) else {
            return false;
        };
        let tip = *log.tip();
        if let Some((at, minted)) = self.minter
            && at == tip
        {
            return minted;
        }
        let current = log
            .members()
            .find(|member| member.kind == Kind::Recovery)
            .map(|member| member.key);
        let device = self.device.key();
        let minted = current.is_some_and(|current| {
            self.rings.get(root).is_some_and(|ring| {
                ring.entries.iter().any(|entry| {
                    entry.body.signer == device
                        && matches!(&entry.body.op, Op::Add { member, .. } if member.kind == Kind::Recovery && member.key == current)
                })
            })
        });
        self.minter = Some((tip, minted));
        minted
    }

    /// docs/spec/sync/keys.yaml, Recovery
    pub(crate) fn slotted(&mut self, root: &Digest, code: Option<&Code>) -> bool {
        let held = self
            .slotted
            .as_ref()
            .filter(|(at, _)| at == root)
            .map(|(_, code)| code.bytes());
        if held == code.map(Code::bytes) {
            return false;
        }
        self.slotted = code.map(|code| (*root, code.clone()));
        self.restate();
        true
    }

    /// docs/spec/sync/keys.yaml, Leave
    pub(crate) fn left(&mut self, result: Result<(), String>) {
        if let Some(Act::Leave { left, .. }) = &mut *self.act {
            *left = Some(result);
            self.restate();
        }
    }

    pub(super) fn restate(&mut self) {
        self.restatements += 1;
    }

    /// docs/spec/sync/sealer.yaml, Restated
    pub(crate) fn restated(&mut self) -> bool {
        std::mem::replace(&mut self.heard, self.restatements) != self.restatements
    }

    /// docs/spec/sync/keys.yaml, Leave
    pub(crate) fn leaving(&self) -> bool {
        matches!(
            *self.act,
            Some(Act::Leave {
                left: Some(Ok(())),
                ..
            })
        )
    }
}
