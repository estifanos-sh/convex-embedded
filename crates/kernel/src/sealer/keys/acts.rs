//! The device's own keys as the generated module `_embedded/keys` reads and moves them
//! (docs/spec/sync/keys.yaml, Unlocked, Unlock, Approved, Leave): whether this device holds its
//! account's keys, the account's link, recovery code and fingerprint, the request a locked device
//! shows, and its devices; and the one act a call of `unlock` or `remove` starts, which that call
//! waits on until the deployment answers it.

use binding::Failure;
use seal::layout::{Entry, Kind, Member, Op, Wrap};
use seal::{Code, Device, Entropy, Fingerprint, Holder, Invitation, Key, Log, Recipient, Request};
use storage::{KeyringEntry, KeyringRecipient, KeyringWrap};
use value::{Digest, Hex};

use super::invites::{Join, Minted};
use super::{Keys, Proposed, Wraps, encoded, fixed, kind_byte, wrap_of};

/// What `keys.state` answers once the keys know it.
pub(crate) struct Status {
    pub(crate) unlocked: bool,
    pub(crate) link: Option<String>,
    pub(crate) recovery: Option<String>,
    pub(crate) fingerprint: String,
    pub(crate) unverified: Vec<String>,
    pub(crate) request: Option<String>,
}

/// What a read of the keys answers: held, loading while the deployment or the host may still
/// answer what decides it, refused as the deployment refused what it waited on, or, with neither
/// to come, refused `EMBEDDED_UNHELD` (docs/spec/sync/keys.yaml, Unlocked).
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

/// One device of the account, as `keys.devices` lists it.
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

impl<T> Asked<T> {
    pub(super) const fn held(&self) -> Option<&T> {
        match self {
            Self::Answered(Some(held)) => Some(held),
            Self::Unanswered | Self::Answered(None) => None,
        }
    }

    pub(super) const fn answered(&self) -> bool {
        matches!(self, Self::Answered(_))
    }
}

/// The one act a call of `unlock` or `remove` started, which every later run of that call reads
/// until it ends.
pub(super) enum Act {
    /// docs/spec/sync/keys.yaml, Linked: this locked device joins the account `root` through its
    /// link member, whose wrap of the newest generation it reads, then appends the record.
    Join {
        root: Digest,
        link: Device,
        wrap: Asked<Wrap>,
        appended: Option<u64>,
    },
    /// docs/spec/sync/keys.yaml, Recovery: this locked device starts the account `root` over through
    /// its recovery member, whose wrap it reads, under the fresh code its recovery slot holds.
    Reset {
        root: Digest,
        rescue: Device,
        wrap: Asked<Wrap>,
        fresh: Option<Code>,
        appended: Option<u64>,
    },
    /// docs/spec/sync/keys.yaml, Recovery: the recovery code this device shows, typed back: a
    /// mark in its store, the slot kept so the user's other devices find it.
    Confirm,
    /// docs/spec/sync/keys.yaml, Trusted: the account `root` another user holds, pinned by this
    /// account's log.
    Pin { root: Digest },
    /// docs/spec/sync/keys.yaml, Approved: the device a request read off its screen names, added
    /// to this account by one `Approved` and a wrap of the newest generation.
    Approve {
        request: Request,
        appended: Option<u64>,
    },
    /// Another device of this account removed (docs/spec/sync/keys.yaml, Linked).
    Revoke { device: [u8; 32] },
    /// This device removed from its account, then both its slots emptied (docs/spec/sync/keys.yaml,
    /// Leave).
    Leave {
        appended: Option<u64>,
        left: Option<Result<(), String>>,
    },
    /// docs/spec/sync/keys.yaml, Invited: an invite of the audience row `name` minted, its link
    /// `url` carries, answered by its token and the link it shared once the log orders it.
    Invite {
        name: (String, String),
        url: String,
        minted: Option<(Minted, String)>,
    },
    /// docs/spec/sync/keys.yaml, Invited: the join of the invite `token`, filed with the keyring;
    /// with `over`, a locked device's, which starts its user over and waits on its `Invited`.
    Enter {
        token: String,
        over: bool,
        started: Option<Box<Join>>,
    },
}

/// What a join of an invite's text answers: its audience row's id and the invite's token.
pub(crate) struct Entered {
    pub(crate) audience: String,
    pub(crate) token: String,
}

/// What an invite answers: the token that links the application's row to it and the link
/// `<url>#<text>` its share carried (docs/spec/sync/keys.yaml, Invited).
pub(crate) struct Linked {
    pub(crate) token: String,
    pub(crate) link: String,
}

/// How a run of `unlock` or `remove` ends.
pub(crate) enum Moved {
    Done,
    /// The invite act ended, answering its token and link (docs/spec/sync/keys.yaml, Invited),
    /// boxed as `Entered` is.
    Linked(Box<Linked>),
    /// The join of an invite's text ended, answering its audience row and the invite's token
    /// (docs/spec/sync/keys.yaml, Unlock), boxed so the rare answer leaves every `Moved` as small
    /// as before.
    Entered(Box<Entered>),
    /// The act waits on an answer the deployment or the host still owes, which runs the call again.
    Waits,
    Refused(&'static str, String),
}

/// What the recovery slot is asked this turn (docs/spec/sync/keys.yaml, Recovery).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// Read, filled with a fresh code while empty: the root this device owes, or the reset it signs.
    Mint(Digest),
    /// Read only: the account whose current recovery member this device added.
    Show(Digest),
    /// The code it holds, the typed one, replaced by a fresh one.
    Renew(Digest),
    /// The device slot and the recovery slot emptied: this device left its account.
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
    /// The root of the account this device holds keys of, or, locked, of the first verified log
    /// the deployment answered for its user.
    pub(super) fn own_root(&self) -> Option<Digest> {
        if let Some(account) = &self.account {
            return Some(account.root);
        }
        self.found
            .iter()
            .flatten()
            .find(|root| self.holdings.accounts.contains_key(*root))
            .copied()
    }

    /// Whether this device holds its account's newest generation and its verified log names it.
    pub(super) fn unlocked(&self) -> bool {
        let device = self.device.key();
        self.account.as_ref().is_some_and(|account| {
            account.opened.is_some()
                && self
                    .holdings
                    .accounts
                    .get(&account.root)
                    .is_some_and(|log| {
                        log.members()
                            .any(|member| member.kind == Kind::Device && member.key == device)
                    })
        })
    }

    /// docs/spec/sync/keys.yaml, Unlocked: none while the keys still wait on an answer that
    /// decides it.
    pub(crate) fn status(&self, answerable: bool) -> Read<Status> {
        Read::of(self.stated(), answerable, self.refusal())
    }

    /// The refusal that ended the wait on this device's own account root, while it holds none.
    fn refusal(&self) -> Option<&Failure> {
        self.own_root().is_none().then(|| self.halted()).flatten()
    }

    fn stated(&self) -> Option<Status> {
        let root = self.own_root()?;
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
        let waiting = self.account.as_ref().is_some_and(|account| {
            account.opened.is_none()
                && !self
                    .account_wraps
                    .get(&account.root)
                    .is_some_and(Wraps::answered)
                && self
                    .holdings
                    .accounts
                    .get(&account.root)
                    .is_some_and(|log| log.members().any(|member| member.key == self.device.key()))
        });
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
            request: Request::new(&self.device, &root)
                .ok()
                .map(|request| request.text()),
        })
    }

    /// docs/spec/sync/keys.yaml, Added: the users of this device's pending adds, owed to an
    /// audience whose log it holds with no pin of their root that fits it.
    fn unverified(&self) -> Vec<String> {
        let mut users: Vec<String> = self
            .owed
            .values()
            .filter(|owed| !owed.removed && owed.user != self.user)
            .filter(|owed| {
                let Some(audience) = self.audiences.get(&(owed.table.clone(), owed.row.clone()))
                else {
                    return false;
                };
                let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
                    return false;
                };
                self.pins.get(&owed.user).is_some_and(|root| {
                    log.rooted(named, root).is_err() && self.fitting(log, named, root).is_none()
                })
            })
            .map(|owed| owed.user.clone())
            .collect();
        users.sort();
        users.dedup();
        users
    }

    /// docs/spec/sync/keys.yaml, Labeled: the devices of this account's verified log, each named
    /// by its label opened, the empty string while it holds none this device opens.
    pub(crate) fn devices(&mut self, answerable: bool) -> Read<Vec<Listed>> {
        let listed = self.listed();
        Read::of(listed, answerable, self.refusal())
    }

    fn listed(&mut self) -> Option<Vec<Listed>> {
        let root = self.own_root()?;
        let log = self.holdings.accounts.get(&root)?;
        let device = self.device.key();
        let members: Vec<[u8; 32]> = log
            .members()
            .filter(|member| member.kind == Kind::Device)
            .map(|member| member.key)
            .collect();
        let mut keys: Vec<(u32, Key)> = Vec::new();
        if let Some((newest, _)) = self
            .account
            .as_ref()
            .and_then(|account| account.opened.as_ref())
            && let Some(mut at) = log.newest()
            && log.generation(at).is_some_and(|(id, _)| id == newest.id())
        {
            let oldest = members
                .iter()
                .filter(|member| !self.labels.contains_key(*member))
                .filter_map(|member| log.label(member).map(|label| label.generation))
                .min()
                .unwrap_or(at);
            let mut key = newest.clone();
            keys.push((at, key.clone()));
            while at > oldest {
                let Some(older) = log.generation(at - 1).map(|(id, _)| *id) else {
                    break;
                };
                let Some(opened) = log
                    .link(at)
                    .and_then(|link| seal::unlink(&root, &key, link, &older).ok())
                else {
                    break;
                };
                key = opened;
                at -= 1;
                keys.push((at, key.clone()));
            }
        }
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

    /// docs/spec/sync/keys.yaml, Unlock: the act `text` names, started or continued: a link code
    /// on a locked device joins, a recovery code there resets, the recovery code this device shows
    /// confirms it, and another account's fingerprint pins that account.
    pub(crate) fn unlock(&mut self, entropy: &mut Entropy, text: &str, online: bool) -> Moved {
        let before = self.appended;
        let moved = self.unlocking(entropy, text, online);
        self.restated_by(before, moved)
    }

    /// A call restates what it reads when it signed an append or ended, never when it waits on.
    pub(super) fn restated_by(&mut self, before: u64, moved: Moved) -> Moved {
        if self.appended != before || !matches!(moved, Moved::Waits) {
            self.restate();
        }
        moved
    }

    fn unlocking(&mut self, entropy: &mut Entropy, text: &str, online: bool) -> Moved {
        if self.act.is_none() {
            match self.start(text) {
                Ok(act) => self.act = Some(act),
                Err(Moved::Waits) if !online => return offline(),
                Err(moved) => return moved,
            }
        }
        self.step(entropy, online)
    }

    /// docs/spec/sync/keys.yaml, Leave: this account's device `device` removed, this device's own
    /// removal emptying both its slots.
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
            self.act = Some(if current {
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

    /// The act `text` starts, decoded once: never quoting it in a refusal.
    fn start(&self, text: &str) -> Result<Act, Moved> {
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
            return self.approving(request);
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

    /// docs/spec/sync/keys.yaml, Approved: a request on an unlocked device, of its own account's
    /// root and of a key it may add; a locked device's is refused.
    fn approving(&self, request: Request) -> Result<Act, Moved> {
        let Some(own) = self
            .account
            .as_ref()
            .map(|account| account.root)
            .filter(|_| self.unlocked())
        else {
            return Err(unknown());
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
            appended: None,
        })
    }

    /// Advances the act under way and answers how the call stands; an act that ended is let go.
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
                self.act = Some(act);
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
                if appended.is_some_and(|id| self.proposals.contains_key(&id))
                    || !self.settled(&root)
                {
                    return Moved::Waits;
                }
                let Some(log) = self.holdings.accounts.get(&root) else {
                    return Moved::Waits;
                };
                if !log
                    .coded()
                    .is_some_and(|coded| coded.key == link.key() && !log.spent(&coded.key))
                {
                    return unknown();
                }
                let held = match wrap {
                    Asked::Unanswered => return Moved::Waits,
                    Asked::Answered(None) => return unknown(),
                    Asked::Answered(Some(held)) => held.clone(),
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
                if appended.is_some_and(|id| self.proposals.contains_key(&id))
                    || !self.settled(&root)
                {
                    return Moved::Waits;
                }
                let Some(log) = self.holdings.accounts.get(&root) else {
                    return Moved::Waits;
                };
                if !log
                    .members()
                    .any(|member| member.kind == Kind::Recovery && member.key == rescue.key())
                {
                    return unknown();
                }
                let held = match wrap {
                    Asked::Unanswered => return Moved::Waits,
                    Asked::Answered(None) => return unknown(),
                    Asked::Answered(Some(held)) => held.clone(),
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
            Act::Approve { request, appended } => {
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
                if appended.is_some_and(|id| self.proposals.contains_key(&id))
                    || !self.settled(&own)
                    || self.stale()
                {
                    return Moved::Waits;
                }
                match self.approve(entropy, &own, request) {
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
                token,
                over,
                started,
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
                if !named || appended.is_some_and(|id| self.proposals.contains_key(&id)) {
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

    /// Whether this device may sign on the account log `root` now.
    fn settled(&self, root: &Digest) -> bool {
        let verified = self.holdings.accounts.get(root).map_or_default(Log::length);
        self.rings
            .get(root)
            .is_some_and(|ring| ring.settled(verified))
    }

    /// Appends `ops`, signed by this device, to the account log `root` with `wraps`.
    fn propose(
        &mut self,
        root: &Digest,
        ops: Vec<Op>,
        wraps: Vec<value::Value>,
    ) -> Result<u64, seal::SealError> {
        let ring = self
            .rings
            .get(root)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        let held = ring.length();
        let mut entries: Vec<Entry> = ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(&mut entries, None, ops)?;
        self.proposed(root, prev, held, &entries, bytes, wraps, None)
    }

    /// Files the entries `bytes`, signed past `prev` on the account log `root` `held` long, as
    /// this device's proposal, and appends them.
    #[expect(
        clippy::too_many_arguments,
        reason = "one proposal: the log, its place, the entries as signed and as bytes, the wraps and the generation they open"
    )]
    fn proposed(
        &mut self,
        root: &Digest,
        prev: Digest,
        held: u64,
        entries: &[Entry],
        bytes: Vec<Vec<u8>>,
        wraps: Vec<value::Value>,
        keyed: Option<(usize, Vec<KeyringRecipient>)>,
    ) -> Result<u64, seal::SealError> {
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an append"))?
            .digest()?;
        let mut keyed = keyed;
        let stored = bytes
            .iter()
            .enumerate()
            .map(|(index, entry)| KeyringEntry {
                bytes: entry.clone(),
                recipients: match keyed.take_if(|(at, _)| *at == index) {
                    Some((_, recipients)) => recipients,
                    None => Vec::new(),
                },
            })
            .collect();
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let appended = self.append(Some(root), bytes, wraps, Vec::new());
        self.proposals.insert(appended, *root);
        if let Some(ring) = self.rings.get_mut(root) {
            ring.proposed = Some(Proposed {
                id: appended,
                prev,
                tip,
                length,
                entries: stored,
                owed: Vec::new(),
                rekeyed: None,
                rekeys: false,
                staging: None,
            });
        }
        Ok(appended)
    }

    /// docs/spec/sync/keys.yaml, Linked: the link member's `Add` of this device, then this
    /// device's `Remove` of the link, its `Linked` of the next and its `Labeled`, the newest
    /// generation, opened through the link's `wrap`, wrapped to itself and the next link.
    fn join_account(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        link: &Device,
        wrap: &Wrap,
    ) -> Result<u64, seal::SealError> {
        let log = self
            .holdings
            .accounts
            .get(root)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let (key, holder) = log.unwrap(link.holder(), wrap)?;
        let labeled = log.label(&self.device.key()).is_none();
        let ring = self
            .rings
            .get(root)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        let held = ring.length();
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
                recipient: None,
                via: Vec::new(),
            },
        )?;
        let mut bytes = vec![encoded(&added, Entry::encode)];
        let mut entries = vec![added];
        let mut ops = vec![Op::Remove {
            member: Member {
                kind: Kind::Link,
                key: link.key(),
            },
        }];
        let (linked, link_wrap) = self.linking(entropy, root, &key)?;
        ops.push(linked);
        if labeled {
            let (nonce, sealed) = seal::label(entropy, root, &key, &device, &self.label)?;
            ops.push(Op::Labeled { nonce, sealed });
        }
        bytes.extend(self.signed(&mut entries, None, ops)?);
        let recipient = *self.device.holder().public();
        let own = seal::wrap(entropy, root, &recipient, &key)?;
        self.counted.wrapped += 1;
        let wraps = vec![
            Self::wrap_row(key.id(), Kind::Device, &device, &recipient, &own),
            link_wrap,
        ];
        let wrap = KeyringWrap {
            root: *root,
            key: *key.id(),
            member: device,
            recipient,
            bytes: encoded(&own, Wrap::encode),
        };
        let appended = self.proposed(root, prev, held, &entries, bytes, wraps, None)?;
        self.adopting(root, (key, holder, wrap));
        Ok(appended)
    }

    /// docs/spec/sync/keys.yaml, Approved: this device's `Approved` of the device `request` names,
    /// its proof under the request's secret, and the account's newest generation wrapped to it.
    fn approve(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        request: &Request,
    ) -> Result<u64, seal::SealError> {
        let key = self
            .account
            .as_ref()
            .and_then(|account| account.opened.as_ref())
            .map(|(key, _)| key.clone())
            .ok_or(seal::SealError::Malformed("an account key"))?;
        let member = *request.key();
        let proof = request.proof(root)?;
        let recipient = seal::agreement(&member)?;
        let wrap = seal::wrap(entropy, root, &recipient, &key)?;
        self.counted.wrapped += 1;
        let row = Self::wrap_row(key.id(), Kind::Device, &member, &recipient, &wrap);
        self.propose(root, vec![Op::Approved { member, proof }], vec![row])
    }

    /// docs/spec/sync/keys.yaml, Labeled and Approved: a device an `Approved` added labels itself
    /// in its first append after it, once it holds the account's newest generation.
    pub(super) fn relabel(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        if self.stale() {
            return Ok(false);
        }
        let Some((root, key)) = self.account.as_ref().and_then(|account| {
            account
                .opened
                .as_ref()
                .map(|(key, _)| (account.root, key.clone()))
        }) else {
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

    /// The generation the proposal on the account log `root` opens, and this device's wrap of it,
    /// taken once the log orders and verifies the proposal (docs/spec/sync/keys.yaml, Ordered).
    fn adopting(&mut self, root: &Digest, opened: (Key, Holder, KeyringWrap)) {
        if let Some(proposed) = self
            .rings
            .get_mut(root)
            .and_then(|ring| ring.proposed.as_mut())
        {
            proposed.rekeyed = Some(opened);
        }
    }

    /// docs/spec/sync/keys.yaml, Recovery: the recovery member's `Reset` keeping this device and its
    /// own `Remove`, then this device's `Add` of the recovery member `code` derives, a fresh
    /// generation linked to the newest its `wrap` opens and committed to both, the next link and
    /// its `Labeled`, the generation wrapped to itself, the recovery member and the link.
    #[expect(
        clippy::too_many_lines,
        reason = "one reset record: the recovery member's two entries, this device's four, and three wraps"
    )]
    fn reset_account(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        rescue: &Device,
        wrap: &Wrap,
        code: &Code,
    ) -> Result<u64, seal::SealError> {
        let log = self
            .holdings
            .accounts
            .get(root)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let (older, _) = log.unwrap(rescue.holder(), wrap)?;
        let labeled = log.label(&self.device.key()).is_none();
        let ring = self
            .rings
            .get(root)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let prev = ring.tip().ok_or(seal::SealError::Malformed("a tip"))?;
        let held = ring.length();
        let device = self.device.key();
        let gone = Member {
            kind: Kind::Recovery,
            key: rescue.key(),
        };
        let reset = Entry::signed(rescue, prev, None, Op::Reset { keep: device })?;
        let removed = Entry::signed(rescue, reset.digest()?, None, Op::Remove { member: gone })?;
        let mut bytes = vec![
            encoded(&reset, Entry::encode),
            encoded(&removed, Entry::encode),
        ];
        let mut entries = vec![reset, removed];
        let next = code.member(root, Kind::Recovery)?;
        let recipient = *self.device.holder().public();
        let mut committed = vec![
            Recipient {
                member: Member {
                    kind: Kind::Device,
                    key: device,
                },
                recipient,
            },
            Recipient {
                member: Member {
                    kind: Kind::Recovery,
                    key: next.key(),
                },
                recipient: *next.holder().public(),
            },
        ];
        committed.sort_by_key(|each| each.member.key);
        let key = Key::fresh(entropy)?;
        let holder = key.holder()?;
        let mut ops = vec![
            Op::Add {
                member: Member {
                    kind: Kind::Recovery,
                    key: next.key(),
                },
                recipient: None,
                via: Vec::new(),
            },
            Op::Key {
                id: *key.id(),
                recipient: *holder.public(),
                members: seal::committed(&committed)?,
                prev: Some(seal::link(entropy, root, &key, &older)?),
            },
        ];
        let (linked, link_wrap) = self.linking(entropy, root, &key)?;
        ops.push(linked);
        if labeled {
            let (nonce, sealed) = seal::label(entropy, root, &key, &device, &self.label)?;
            ops.push(Op::Labeled { nonce, sealed });
        }
        bytes.extend(self.signed(&mut entries, None, ops)?);
        let own = seal::wrap(entropy, root, &recipient, &key)?;
        let rescued = seal::wrap(entropy, root, next.holder().public(), &key)?;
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
        let filed = committed
            .iter()
            .map(|each| KeyringRecipient {
                kind: kind_byte(each.member.kind),
                member: each.member.key,
                recipient: each.recipient,
            })
            .collect();
        let appended = self.proposed(root, prev, held, &entries, bytes, wraps, Some((3, filed)))?;
        let wrap = KeyringWrap {
            root: *root,
            key: *key.id(),
            member: device,
            recipient,
            bytes: encoded(&own, Wrap::encode),
        };
        self.adopting(root, (key, holder, wrap));
        if let Some(proposed) = self
            .rings
            .get_mut(root)
            .and_then(|ring| ring.proposed.as_mut())
        {
            proposed.rekeys = true;
        }
        Ok(appended)
    }

    /// The wrap reads the act under way waits on: the link member's, or the recovery member's.
    pub(super) fn act_reads(
        &self,
        reads: &mut std::collections::BTreeMap<String, remote::KeyringRead>,
    ) {
        let (kind, root, member) = match &self.act {
            Some(Act::Join { root, link, .. }) => ("link", root, link.key()),
            Some(Act::Reset { root, rescue, .. }) => ("rescue", root, rescue.key()),
            _ => return,
        };
        let hex = Hex::encode(root);
        reads.insert(
            format!("{kind}:{hex}"),
            super::read(
                super::WRAP,
                super::args(&[
                    ("root", super::text(&hex)),
                    ("member", super::text(&Hex::encode(&member))),
                ]),
            ),
        );
    }

    /// The deployment answered the wrap the act under way reads, of the account `root`.
    pub(super) fn act_wrapped(&mut self, root: &Digest, value: &value::Value) -> bool {
        let answered = Asked::Answered(
            value
                .get("bytes")
                .and_then(super::bytes_of)
                .and_then(wrap_of),
        );
        match &mut self.act {
            Some(Act::Join { root: at, wrap, .. } | Act::Reset { root: at, wrap, .. })
                if at == root =>
            {
                *wrap = answered;
                true
            }
            _ => false,
        }
    }

    /// How many appends this device has signed, which an act moved when it grew.
    pub(crate) const fn appends_signed(&self) -> u64 {
        self.appended
    }

    /// What the recovery slot is asked this turn.
    pub(crate) fn recovery_wanted(&mut self) -> Option<Wanted> {
        match &self.act {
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
        let root = self.account.as_ref()?.root;
        (self.unlocked() && self.minted(&root)).then_some(Wanted::Show(root))
    }

    /// Whether this device's verified log still names it a device.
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

    /// docs/spec/sync/keys.yaml, Recovery: whether this device signed the `Add` of the account
    /// `root`'s current recovery member, so its recovery slot holds that member's code.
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

    /// The recovery slot answered `code` for the account root `root`, or holds none.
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

    /// This device's slots were emptied after its removal, or one failed to be.
    pub(crate) fn left(&mut self, result: Result<(), String>) {
        if let Some(Act::Leave { left, .. }) = &mut self.act {
            *left = Some(result);
            self.restate();
        }
    }

    pub(super) fn restate(&mut self) {
        self.restatements += 1;
    }

    /// Whether what `_embedded/keys` reads moved since this was last asked.
    pub(crate) fn restated(&mut self) -> bool {
        std::mem::replace(&mut self.heard, self.restatements) != self.restatements
    }

    /// How many times what `_embedded/keys` reads moved.
    #[cfg(feature = "counters")]
    pub(crate) const fn restatements(&self) -> u64 {
        self.restatements
    }

    /// Whether this device's removal of itself ended its slots, so its keys are let go.
    pub(crate) const fn leaving(&self) -> bool {
        matches!(
            self.act,
            Some(Act::Leave {
                left: Some(Ok(())),
                ..
            })
        )
    }
}
