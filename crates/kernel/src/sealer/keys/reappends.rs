//! docs/spec/sync/keys.yaml, Reappended

use super::run::Run;
use super::{
    Audience, BTreeMap, BTreeSet, Digest, Entropy, Fold, Generation, Keys, Kind, Member, Op,
    Ringed, Seen,
};

/// docs/spec/sync/keys.yaml, Reappended
#[derive(Clone, Copy)]
pub(crate) enum Dropped {
    /// docs/spec/sync/keys.yaml, Reappended
    Applied,
    /// docs/spec/sync/keys.yaml, Reappended
    Removed,
    /// docs/spec/sync/keys.yaml, Reappended
    Signer,
    /// docs/spec/sync/keys.yaml, Reappended
    Rotated,
    /// docs/spec/sync/keys.yaml, Reappended
    Void,
    /// docs/spec/sync/keys.yaml, Reappended
    Kind,
}

impl Dropped {
    pub(crate) const COUNT: usize = 6;

    pub(crate) const fn at(self) -> usize {
        match self {
            Self::Applied => 0,
            Self::Removed => 1,
            Self::Signer => 2,
            Self::Rotated => 3,
            Self::Void => 4,
            Self::Kind => 5,
        }
    }
}

/// docs/spec/sync/keys.yaml, Reappended
type Step = Result<(Op, Option<Digest>), Option<Dropped>>;

impl Audience {
    /// docs/spec/sync/keys.yaml, Reappended
    fn walked(&self, log: &Fold) -> u64 {
        let (through, at) = self.reappending;
        if at == log.length() { through } else { 0 }
    }
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Reappended
    pub(super) fn reappend(&mut self, entropy: &mut Entropy) -> Result<bool, seal::SealError> {
        let owed: Vec<(String, String)> = self
            .audiences
            .iter()
            .filter(|(_, audience)| {
                let (Some(log), Some(prior)) = (
                    audience.ring.log.as_ref(),
                    audience
                        .prior
                        .as_deref()
                        .and_then(|prior| prior.ring.log.as_ref()),
                ) else {
                    return false;
                };
                log.succeeds().is_some_and(|succeeds| {
                    succeeds.root == *prior.root()
                        && u64::from(succeeds.length)
                            .max(log.reappended())
                            .max(audience.walked(log))
                            < prior.length()
                })
            })
            .map(|(name, _)| name.clone())
            .collect();
        let mut moved = false;
        for name in owed {
            moved |= self.reappend_on(entropy, &name)?;
        }
        Ok(moved)
    }

    /// docs/spec/sync/sealer.yaml, Counted
    #[expect(
        clippy::too_many_lines,
        reason = "one walk of the held entries and the one append carrying its run"
    )]
    fn reappend_on(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
    ) -> Result<bool, seal::SealError> {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Ok(false);
        };
        let Some(audience) = self.audiences.get(name) else {
            return Ok(false);
        };
        let (Some(log), Some(named), Some(prior)) = (
            audience.ring.log.as_ref(),
            audience.ring.name(),
            audience.prior.as_deref(),
        ) else {
            return Ok(false);
        };
        let (Some(old), Some(succeeds)) = (prior.ring.log.as_ref(), log.succeeds().copied()) else {
            return Ok(false);
        };
        if !audience.ring.settled(log.length()) || log.rooted(named, &own).is_err() {
            return Ok(false);
        }
        let Some((key, _)) = audience
            .opened
            .last_key_value()
            .map(|(_, opened)| opened)
            .filter(|(key, _)| log.key().is_some_and(|(id, _)| id == key.id()))
        else {
            return Ok(false);
        };
        let anchor = self.positioned(log, &own)?;
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let start = u64::from(succeeds.length)
            .max(log.reappended())
            .max(audience.walked(log));
        // docs/spec/sync/keys.yaml, Reappended
        let removed: BTreeSet<Digest> = audience
            .ring
            .entries
            .iter()
            .filter(|entry| entry.body.from.is_none())
            .filter_map(|entry| match &entry.body.op {
                Op::Remove { member } => Some(member.key),
                _ => None,
            })
            .collect();
        let mut moved: BTreeMap<Digest, bool> = BTreeMap::new();
        let tail = (log, audience.ring.entries.last());
        let mut run = Run::new(&self.device, &*self.holdings, tail, anchor.clone());
        let mut count = 0_u64;
        let mut wrapped: Vec<Digest> = Vec::new();
        let mut dropped = [0_u64; Dropped::COUNT];
        let mut keyed = None;
        let mut through = old.length();
        let held = |moved: &BTreeMap<Digest, bool>, account: &Digest| {
            moved.get(account).copied().unwrap_or_else(|| {
                log.rooted(named, account).is_ok() || log.sealer(account).is_some()
            })
        };
        for at in start..old.length() {
            let index = usize::try_from(at).unwrap_or(usize::MAX);
            let (Some(entry), Some(tip), Ok(length)) = (
                prior.ring.entries.get(index),
                old.digests().get(index),
                u32::try_from(at.saturating_add(1)),
            ) else {
                through = at;
                break;
            };
            let from = Seen { length, tip: *tip };
            let joiner = entry.body.anchor.as_ref().map(|anchor| anchor.account);
            let signer = old.signs_for(&*self.holdings, &entry.body.signer);
            let signs = signer.is_some_and(|account| held(&moved, &account));
            let step: Step = match &entry.body.op {
                Op::Add {
                    member,
                    seen: Some(_),
                    via,
                    public: None,
                } if matches!(member.kind, Kind::Account | Kind::Sealer) => {
                    if held(&moved, &member.key) {
                        Err(Some(Dropped::Applied))
                    } else if removed.contains(&member.key) {
                        Err(Some(Dropped::Removed))
                    } else if !signs {
                        Err(Some(Dropped::Signer))
                    } else {
                        Ok((
                            Op::Add {
                                member: member.clone(),
                                seen: Some(self.seen_of(&member.key)?),
                                via: via.clone(),
                                public: None,
                            },
                            (member.kind == Kind::Account).then_some(member.key),
                        ))
                    }
                }
                // docs/spec/sync/keys.yaml, Reappended
                Op::Invited { invite, .. } => {
                    let inviter = old.inviter(invite).copied();
                    let member = joiner.ok_or(seal::SealError::Malformed("a join's account"))?;
                    if held(&moved, &member) {
                        Err(Some(Dropped::Applied))
                    } else if removed.contains(&member) {
                        Err(Some(Dropped::Removed))
                    } else if !inviter.is_some_and(|inviter| held(&moved, &inviter)) {
                        Err(Some(Dropped::Signer))
                    } else {
                        Ok((
                            Op::Add {
                                member: Member {
                                    kind: Kind::Account,
                                    key: member,
                                },
                                seen: Some(self.seen_of(&member)?),
                                via: inviter.into_iter().collect(),
                                public: None,
                            },
                            Some(member),
                        ))
                    }
                }
                // docs/spec/sync/keys.yaml, Reappended
                Op::Remove { member } if matches!(member.kind, Kind::Account | Kind::Sealer) => {
                    if held(&moved, &member.key) {
                        Ok((
                            Op::Remove {
                                member: member.clone(),
                            },
                            None,
                        ))
                    } else {
                        Err(Some(Dropped::Applied))
                    }
                }
                Op::Invite { key, recipient } => {
                    if !signs {
                        Err(Some(Dropped::Signer))
                    } else if old.invite_at(tip).is_none_or(|(_, live)| !live) {
                        Err(Some(Dropped::Void))
                    } else {
                        Ok((
                            Op::Invite {
                                key: *key,
                                recipient: recipient.clone(),
                            },
                            None,
                        ))
                    }
                }
                Op::Key { .. } if log.removing() => Err(None),
                Op::Key { .. } => Err(Some(Dropped::Rotated)),
                _ => Err(Some(Dropped::Kind)),
            };
            // docs/spec/sync/keys.yaml, Anchored
            let step = match step {
                Ok((op, wrap)) if run.push(op.clone(), Some(from.clone()))? => Ok((op, wrap)),
                Ok(_) => {
                    if run.is_empty() {
                        run = Run::new(&self.device, &*self.holdings, tail, anchor.clone());
                    }
                    Err(Some(Dropped::Signer))
                }
                Err(why) => Err(why),
            };
            match step {
                Ok((op, wrap)) => {
                    match &op {
                        Op::Add { member, .. } => moved.insert(member.key, true),
                        Op::Remove { member } => moved.insert(member.key, false),
                        _ => None,
                    };
                    wrapped.extend(wrap);
                    count += 1;
                }
                // docs/spec/sync/sealer.yaml, Counted
                Err(_) if !run.is_empty() => break,
                Err(Some(why)) => {
                    if let Some(count) = dropped.get_mut(why.at()) {
                        *count += 1;
                    }
                }
                Err(None) => {
                    keyed = Some(from);
                    break;
                }
            }
        }
        for (count, add) in self.counted.dropped.iter_mut().zip(dropped) {
            *count += add;
        }
        if let Some(from) = keyed {
            let rekeyed = self.rekey(entropy, name, &[], Vec::new(), Some(from))?;
            self.counted.reappended += u64::from(rekeyed);
            return Ok(rekeyed);
        }
        if run.is_empty() {
            let length = log.length();
            if let Some(audience) = self.audiences.get_mut(name) {
                audience.reappending = (through, length);
            }
            return Ok(false);
        }
        let id = *key.id();
        let mut wraps = Vec::with_capacity(wrapped.len());
        for member in &wrapped {
            let (_, recipient) = (self.holdings.accounts.get(member))
                .and_then(|account| account.key())
                .ok_or(seal::SealError::Malformed("a member account's key"))?;
            let public = self.holdings.public(member, recipient)?;
            let wrap = seal::wrap(entropy, &root, &public, key)?;
            self.counted.wrapped += 1;
            wraps.push(Self::wrap_row(&id, Kind::Account, member, recipient, &wrap));
        }
        let (entries, bytes) = run.signed();
        self.proposed(
            Ringed::Audience(name),
            (&entries, bytes),
            wraps,
            Generation::Kept,
            Vec::new(),
            None,
        )?;
        self.counted.reappended += count;
        Ok(true)
    }
}
