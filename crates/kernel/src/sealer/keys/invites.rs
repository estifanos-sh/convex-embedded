//! docs/spec/sync/keys.yaml, Invited, Trusted, Join

use std::collections::BTreeMap;

use seal::layout::{Entry, Kind, Member, Name, Op, Public, Wrap};
use seal::{Entropy, Fingerprint, Invitation, Log};
use storage::{
    KeyringAnchor, KeyringAttempt, KeyringAudience, KeyringJoin, KeyringLink, KeyringMint,
};
use value::{Digest, Hex, Object, Value};

use super::acts::{Act, Entered, Linked, Moved};
use super::{
    Found, Generation, Keys, Ringed, Tended, args, bytes_of, encoded, fixed, text, wrap_of,
};

/// docs/spec/sync/keys.yaml, Invited
pub trait Share {
    fn share(&mut self, link: &str, token: &str);
}

/// docs/spec/sync/keys.yaml, Join
pub(crate) struct Join {
    /// docs/spec/sync/keys.yaml, Join
    text: String,
    invitation: Invitation,
    /// docs/spec/sync/keys.yaml, Invited
    inviter: Fingerprint,
    /// docs/spec/sync/keys.yaml, Join
    escrow: Option<Escrow>,
    stage: Stage,
}

struct Escrow {
    name: (String, String),
    root: Digest,
    invite: Digest,
    admitted: bool,
    wrap: Option<Wrap>,
}

/// docs/spec/sync/keys.yaml, Invited
/// docs/spec/sync/keys.yaml, Join
enum Stage {
    Unfiled,
    Sent {
        id: u64,
    },
    /// docs/spec/sync/remote.yaml, Ended
    Lapsed,
    Filed {
        completion: Option<u64>,
    },
    Refused {
        code: String,
        message: String,
    },
}

impl Join {
    fn new(text: String, invitation: Invitation, inviter: Fingerprint, filed: bool) -> Self {
        Self {
            text,
            invitation,
            inviter,
            escrow: None,
            stage: if filed {
                Stage::Filed { completion: None }
            } else {
                Stage::Unfiled
            },
        }
    }

    const fn filed(&self) -> bool {
        matches!(self.stage, Stage::Filed { .. })
    }

    fn named(&self) -> Option<(&(String, String), Digest)> {
        self.escrow
            .as_ref()
            .map(|escrow| (&escrow.name, escrow.invite))
    }

    fn admitted(&self) -> bool {
        self.escrow.as_ref().is_some_and(|escrow| escrow.admitted)
    }
}

/// docs/spec/sync/keys.yaml, Unlock
pub(super) enum Attempt {
    None,
    Over { token: String, old: Digest },
}

impl Attempt {
    const fn names(&self) -> Option<Digest> {
        match self {
            Self::None => None,
            Self::Over { old, .. } => Some(*old),
        }
    }

    fn token(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Over { token, .. } => Some(token),
        }
    }

    pub(super) fn held(held: Option<KeyringAttempt>) -> Self {
        match held {
            Some(KeyringAttempt::Over { token, old }) => Self::Over { token, old },
            Some(KeyringAttempt::Cleared) | None => Self::None,
        }
    }
}

/// docs/spec/sync/keys.yaml, Trusted
pub(super) struct LinkPin {
    pub(super) root: Digest,
    pub(super) token: String,
    pub(super) owe: Owe,
}

/// docs/spec/sync/keys.yaml, Trusted; docs/spec/principles.yaml, Explicit
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Owe {
    Owed,
    Asked {
        tip: Digest,
        id: u64,
    },
    Refused {
        tip: Digest,
        code: String,
        message: String,
    },
}

/// docs/spec/sync/keys.yaml, Trusted
pub(super) struct Joins {
    pub(super) of: Digest,
    pub(super) opened: usize,
    pub(super) pins: BTreeMap<(Digest, Digest), Digest>,
}

/// docs/spec/sync/keys.yaml, Invited
pub(crate) struct Minted {
    invitation: Invitation,
    key: [u8; 32],
    token: String,
    append: Append,
}

enum Append {
    Unsent,
    Sent {
        id: u64,
        tip: Digest,
    },
    Refused {
        id: u64,
        tip: Digest,
        code: String,
        message: String,
    },
}

impl Append {
    const fn sent(&self) -> Option<(u64, Digest)> {
        match self {
            Self::Unsent => None,
            Self::Sent { id, tip } | Self::Refused { id, tip, .. } => Some((*id, *tip)),
        }
    }
}

impl Minted {
    fn drawn(entropy: &mut Entropy) -> Result<Self, seal::SealError> {
        let invitation = Invitation::fresh(entropy);
        Ok(Self {
            key: invitation.key()?,
            token: invitation.token()?,
            invitation,
            append: Append::Unsent,
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(code: &'static str, message: &str) -> Moved {
    Moved::Refused(code, message.to_owned())
}

/// docs/spec/sync/keys.yaml, Invited
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn answered(code: &str, message: String) -> Moved {
    let code = match code {
        "EMBEDDED_INVALID_ARGUMENT" => "EMBEDDED_INVALID_ARGUMENT",
        "EMBEDDED_UNHELD" => "EMBEDDED_UNHELD",
        _ => "EMBEDDED_REPLICATION",
    };
    Moved::Refused(code, message)
}

/// docs/spec/sync/keys.yaml, Invited
fn absolute(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    let mut letters = scheme.chars();
    letters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && letters.all(|each| each.is_ascii_alphanumeric() || matches!(each, '+' | '-' | '.'))
        && !rest.is_empty()
        && !url.contains('#')
        && !url.chars().any(char::is_whitespace)
}

impl Keys {
    /// docs/spec/sync/keys.yaml, Invited
    pub(crate) fn invite(
        &mut self,
        entropy: &mut Entropy,
        name: Option<(String, String)>,
        url: &str,
        online: bool,
    ) -> Moved {
        let before = self.appended;
        let moved = self.inviting(entropy, name, url, online);
        self.restated_by(before, moved)
    }

    fn inviting(
        &mut self,
        entropy: &mut Entropy,
        name: Option<(String, String)>,
        url: &str,
        online: bool,
    ) -> Moved {
        if self.act.is_none() {
            if !absolute(url) {
                return refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "keys.invite: the url is no absolute URL free of a fragment",
                );
            }
            let Some(name) = name else {
                return refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "keys.invite: the audience is no row of a table a membership table names",
                );
            };
            *self.act = Some(Act::Invite {
                name,
                url: url.to_owned(),
                minted: None,
            });
        }
        let Some(mut act) = self.act.take() else {
            return Moved::Done;
        };
        let moved = match &mut act {
            Act::Invite { name, url, minted } => {
                let moved = self.minting(entropy, name, url, minted, online);
                if let Some((held, _)) = minted
                    && !matches!(moved, Moved::Waits)
                {
                    self.unkept.unminted.push(held.token.clone());
                }
                moved
            }
            _ => Moved::Waits,
        };
        match moved {
            // docs/spec/sync/keys.yaml, Invited
            Moved::Waits if !online => {
                if let Act::Invite {
                    name,
                    url,
                    minted: Some((held, _)),
                } = act
                {
                    self.resumed.insert(name, (url, held));
                }
                refused(
                    "EMBEDDED_UNHELD",
                    "the deployment is out of reach, which orders the audience's invite",
                )
            }
            Moved::Waits => {
                *self.act = Some(act);
                Moved::Waits
            }
            moved => moved,
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn minting(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        url: &str,
        minted: &mut Option<(Minted, String)>,
        online: bool,
    ) -> Moved {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Moved::Waits;
        };
        let Some((log, named)) = self
            .needed(name)
            .and_then(|audience| audience.ring.log.as_ref().zip(audience.ring.name()))
        else {
            return Moved::Waits;
        };
        if log.rooted(named, &own).is_err() {
            return refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.invite: this device's account is no member of the audience",
            );
        }
        // docs/spec/sync/keys.yaml, Trusted
        let vouched = self
            .audiences
            .get(name)
            .and_then(|audience| audience.ring.log.as_ref())
            .is_some_and(|log| self.vouched(name, log, &own, &|_, row| Some(row.to_owned())));
        if !vouched {
            return refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.invite: this device trusts the audience under a link alone",
            );
        }
        if minted.is_none() {
            // docs/spec/sync/keys.yaml, Invited
            if !online
                && !self
                    .resumed
                    .get(name)
                    .is_some_and(|(_, held)| matches!(held.append, Append::Refused { .. }))
            {
                return Moved::Waits;
            }
            let (url, drawn) = if let Some(resumed) = self.resumed.remove(name) {
                resumed
            } else {
                let Ok(drawn) = Minted::drawn(entropy) else {
                    return refused("EMBEDDED_INVARIANT", "an invite's token");
                };
                self.unkept.minted.push(KeyringMint {
                    token: drawn.token.clone(),
                    table: name.0.clone(),
                    row: name.1.clone(),
                    url: url.to_owned(),
                    seed: *drawn.invitation.seed(),
                });
                (url.to_owned(), drawn)
            };
            let link = format!("{url}#{}", drawn.invitation.text(&own));
            if !matches!(drawn.append, Append::Refused { .. }) {
                self.shares.push((link.clone(), drawn.token.clone()));
            }
            *minted = Some((drawn, link));
        }
        let Some((held, link)) = minted.as_mut() else {
            return Moved::Waits;
        };
        match self.registering(entropy, name, held) {
            Moved::Done => Moved::Linked(Box::new(Linked {
                token: held.token.clone(),
                link: link.clone(),
            })),
            moved => moved,
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn registering(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        held: &mut Minted,
    ) -> Moved {
        let proposed = held
            .append
            .sent()
            .is_some_and(|(id, _)| self.proposals.contains_key(&id));
        let Some(audience) = self.needed(name) else {
            return Moved::Waits;
        };
        let Some(log) = &audience.ring.log else {
            return Moved::Waits;
        };
        if log.invite(&held.key).is_some() {
            return Moved::Done;
        }
        if proposed || !audience.ring.settled(log.length()) {
            return Moved::Waits;
        }
        let tip = audience.ring.tip();
        if let Append::Refused {
            id,
            tip: prev,
            code,
            message,
        } = &held.append
        {
            if Some(*prev) == tip {
                return answered(code, message.clone());
            }
            held.append = Append::Sent {
                id: *id,
                tip: *prev,
            };
        }
        match self.mint(entropy, name, &held.invitation, held.key, &held.token) {
            Ok(Some((id, tip))) => {
                held.append = Append::Sent { id, tip };
                Moved::Waits
            }
            Ok(None) => Moved::Waits,
            Err(_) => refused(
                "EMBEDDED_INVARIANT",
                "keys.invite: an invite that did not sign",
            ),
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn retake(&mut self, joins: Vec<KeyringJoin>, minted: Vec<KeyringMint>) {
        for join in joins {
            self.rejoin(join);
        }
        for mint in minted {
            self.remint(mint);
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn remint(&mut self, mint: KeyringMint) {
        let invitation = Invitation::new(mint.seed);
        let (Ok(key), Ok(token)) = (invitation.key(), invitation.token()) else {
            self.unkept.unminted.push(mint.token);
            return;
        };
        if token != mint.token {
            self.unkept.unminted.push(mint.token);
            return;
        }
        self.resumed.insert(
            (mint.table, mint.row),
            (
                mint.url,
                Minted {
                    invitation,
                    key,
                    token,
                    append: Append::Unsent,
                },
            ),
        );
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn register(&mut self, entropy: &mut Entropy) -> bool {
        if self.account.is_none() {
            return false;
        }
        let names: Vec<(String, String)> = self.resumed.keys().cloned().collect();
        let mut moved = false;
        for name in names {
            let Some((url, mut held)) = self.resumed.remove(&name) else {
                continue;
            };
            let before = self.appended;
            if let Moved::Done = self.registering(entropy, &name, &mut held) {
                self.unkept.unminted.push(held.token);
                moved = true;
                continue;
            }
            moved |= self.appended != before;
            self.resumed.insert(name, (url, held));
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn invites_held(&mut self) -> impl Iterator<Item = &mut Minted> {
        let acting = match self.act.as_mut() {
            Some(Act::Invite {
                minted: Some((held, _)),
                ..
            }) => Some(held),
            _ => None,
        };
        acting
            .into_iter()
            .chain(self.resumed.values_mut().map(|(_, held)| held))
    }

    /// docs/spec/sync/keys.yaml, Invited, Ordered
    pub(super) fn invite_resent(&mut self, lapsed: u64, sent: u64) {
        for held in self.invites_held() {
            if let Append::Sent { id, .. } = &mut held.append
                && *id == lapsed
            {
                *id = sent;
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn invite_refused(&mut self, id: u64, refusal: &remote::KeyringRefusal) {
        // docs/spec/sync/keys.yaml, Trusted, Unlock
        for link in self.links.values_mut() {
            if let Owe::Asked { tip, id: asked } = link.owe
                && asked == id
            {
                link.owe = Owe::Refused {
                    tip,
                    code: refusal.code.clone(),
                    message: refusal.message.clone(),
                };
            }
        }
        for held in self.invites_held() {
            if let Append::Sent { id: sent, tip } = held.append
                && sent == id
            {
                held.append = Append::Refused {
                    id,
                    tip,
                    code: refusal.code.clone(),
                    message: refusal.message.clone(),
                };
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn mint(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        invitation: &Invitation,
        key: [u8; 32],
        token: &str,
    ) -> Result<Option<(u64, Digest)>, seal::SealError> {
        let own = self
            .account
            .as_ref()
            .ok_or(seal::SealError::Malformed("an account log"))?
            .root;
        let anchor = self.position(&own)?;
        let Some(audience) = self.audiences.get(name) else {
            return Ok(None);
        };
        let Some(log) = audience.ring.log.as_ref() else {
            return Ok(None);
        };
        if !self.admits(log, &own, &anchor) {
            return Ok(None);
        }
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let recipient = invitation.holder()?.published().clone();
        let escrow = match (log.key(), audience.opened.last_key_value()) {
            (Some((id, _)), Some((_, (newest, _)))) if newest.id() == id => {
                self.counted.wrapped += 1;
                Some((*id, seal::wrap(entropy, &root, &recipient, newest)?))
            }
            (Some(_), _) => return Ok(None),
            (None, _) => None,
        };
        let prev = audience
            .ring
            .tip()
            .ok_or(seal::SealError::Malformed("a tip"))?;
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(
            &mut entries,
            Some(&anchor),
            vec![Op::Invite { key, recipient }],
        )?;
        let mut registered = Object::with_capacity(2);
        registered.insert("token", text(token));
        if let Some((id, wrap)) = &escrow {
            let mut escrowed = Object::with_capacity(2);
            escrowed.insert("key", text(&Hex::encode(id)));
            escrowed.insert("bytes", Value::Bytes(encoded(wrap, Wrap::encode)));
            registered.insert("escrow", Value::Object(escrowed));
        }
        let appended = self.proposed(
            Ringed::Audience(name),
            (&entries, bytes),
            Vec::new(),
            (Generation::Kept, None),
            Vec::new(),
            Some(registered),
        )?;
        Ok(Some((appended, prev)))
    }

    /// docs/spec/sync/keys.yaml, Unlock
    pub(super) fn entering(
        &self,
        text: &str,
        inviter: Fingerprint,
        invitation: Invitation,
    ) -> Result<Act, Moved> {
        let over = if self.unlocked() {
            None
        } else {
            Some(self.own_root().ok_or(Moved::Waits)?)
        };
        let token = invitation.token().map_err(|_| {
            refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.unlock: the value is no invite",
            )
        })?;
        Ok(Act::Enter {
            token,
            over,
            started: Some(Box::new(Join::new(
                text.to_owned(),
                invitation,
                inviter,
                false,
            ))),
            refused: None,
        })
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn enter(
        &mut self,
        token: &str,
        over: Option<Digest>,
        started: &mut Option<Box<Join>>,
    ) -> Moved {
        if let Some(started) = started.take() {
            if let std::collections::btree_map::Entry::Vacant(vacant) =
                self.entering.entry(token.to_owned())
            {
                self.unkept.joins.push(KeyringJoin {
                    token: token.to_owned(),
                    text: started.text.clone(),
                    filed: false,
                });
                vacant.insert(*started);
            }
            // docs/spec/sync/keys.yaml, Unlock
            if let Some(old) = over {
                self.unkept.attempt = Some(KeyringAttempt::Over {
                    token: token.to_owned(),
                    old,
                });
                *self.attempt = Attempt::Over {
                    token: token.to_owned(),
                    old,
                };
            }
        }
        if over.is_some()
            && let Some(audience) = self.joined.remove(token)
        {
            return Moved::Entered(Box::new(Entered {
                audience,
                token: token.to_owned(),
            }));
        }
        let Some(entering) = self.entering.get_mut(token) else {
            return refused("EMBEDDED_INVALID_ARGUMENT", "keys.unlock: a dead invite");
        };
        match &entering.stage {
            Stage::Refused { code, message } => {
                let refusal = answered(code, message.clone());
                self.forget_join(token);
                refusal
            }
            // docs/spec/sync/keys.yaml, Unlock, Trusted
            Stage::Filed { .. } => match entering.named() {
                Some((name, invite))
                    if let Some(LinkPin {
                        owe: Owe::Refused { code, message, .. },
                        ..
                    }) = self.links.get(&(name.clone(), invite)) =>
                {
                    answered(code, message.clone())
                }
                Some((name, _)) => Moved::Entered(Box::new(Entered {
                    audience: name.1.clone(),
                    token: token.to_owned(),
                })),
                None => Moved::Waits,
            },
            Stage::Sent { .. } | Stage::Lapsed => Moved::Waits,
            Stage::Unfiled => self.file(token),
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn file(&mut self, token: &str) -> Moved {
        let unlocked = self.unlocked();
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Moved::Waits;
        };
        let Some(entering) = self.entering.get_mut(token) else {
            return Moved::Waits;
        };
        if !matches!(entering.stage, Stage::Unfiled) || !unlocked {
            return Moved::Waits;
        }
        let Some((name, invite)) = entering
            .named()
            .map(|(name, invite)| (name.clone(), invite))
        else {
            return Moved::Waits;
        };
        let Some(audience) = self.audiences.get(&name) else {
            return Moved::Waits;
        };
        let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
            return Moved::Waits;
        };
        if log.length() < audience.ring.length().max(audience.ring.behind) {
            return Moved::Waits;
        }
        let Some(entering) = self.entering.get(token) else {
            return Moved::Waits;
        };
        let (Ok(key), Ok(escrow)) = (entering.invitation.key(), entering.invitation.holder())
        else {
            return refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.unlock: the value is no invite",
            );
        };
        if !log.invited_by(&invite, &key, escrow.public(), &entering.inviter) {
            return self.dead(
                token,
                "keys.unlock: the invite's log holds no `Invite` its text names",
            );
        }
        if log.rooted(named, &own).is_ok() {
            return self.dead(
                token,
                "keys.unlock: the audience admits this account already",
            );
        }
        if !log.invite_at(&invite).is_some_and(|(_, live)| live) {
            return self.dead(token, "keys.unlock: the invite is spent or voided");
        }
        let Some((&inviter, _)) = log.minted(&invite) else {
            return self.dead(
                token,
                "keys.unlock: the invite's log holds no `Invite` its text names",
            );
        };
        // docs/spec/sync/keys.yaml, Trusted
        if self.superseded(&inviter) {
            return self.dead(
                token,
                "keys.unlock: the invite names a root of a user this device pins another root of",
            );
        }
        if !self.links.contains_key(&(name.clone(), invite)) {
            self.unkept.links.push(KeyringLink {
                invite,
                table: name.0.clone(),
                row: name.1.clone(),
                root: inviter,
                token: token.to_owned(),
            });
            self.seats.touch(&name);
            self.links.insert(
                (name, invite),
                LinkPin {
                    root: inviter,
                    token: token.to_owned(),
                    owe: Owe::Owed,
                },
            );
        }
        let Ok(proof) = entering.invitation.prove(&invite, &own) else {
            return refused("EMBEDDED_INVARIANT", "keys.unlock: a join's proof");
        };
        let mut call = Object::with_capacity(3);
        call.insert("token", text(token));
        call.insert("account", text(&Hex::encode(&own)));
        call.insert("proof", Value::Bytes(proof.to_vec()));
        let id = self.sent_to(remote::KeyringWrite::Join, call);
        self.filing.insert(id, token.to_owned());
        if let Some(entering) = self.entering.get_mut(token) {
            entering.stage = Stage::Sent { id };
        }
        Moved::Waits
    }

    fn dead(&mut self, token: &str, message: &str) -> Moved {
        self.forget_join(token);
        refused("EMBEDDED_INVALID_ARGUMENT", message)
    }

    /// docs/spec/sync/keys.yaml, Join
    fn forget_join(&mut self, token: &str) {
        // docs/spec/sync/keys.yaml, Unlock
        if self.attempt.token() == Some(token) {
            self.unattempt();
        }
        if let Some(join) = self.entering.remove(token) {
            // docs/spec/sync/sealer.yaml, Asked
            if let Some(escrow) = &join.escrow {
                self.rejoined(&escrow.root);
            }
            self.unkept.unjoined.push(token.to_owned());
        }
        // docs/spec/sync/keys.yaml, Trusted
        let dropped: Vec<((String, String), Digest)> = self
            .links
            .iter()
            .filter(|((name, invite), link)| link.token == token && !self.admitted(name, invite))
            .map(|(key, _)| key.clone())
            .collect();
        for key in dropped {
            self.unkept.unlinked.push(key.1);
            self.links.remove(&key);
            self.seats.touch(&key.0);
        }
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn rejoined(&mut self, root: &Digest) {
        for name in self.roots.holding(root) {
            self.audiences.touch(name);
        }
    }

    /// docs/spec/sync/keys.yaml, Invited, Trusted
    pub(super) fn admitted(&self, name: &(String, String), invite: &Digest) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let Some(ring) = self.audiences.get(name).map(|audience| &audience.ring) else {
            return false;
        };
        ring.log.as_ref().is_some_and(|log| match ring.name() {
            Some(seal::layout::Name::Row { keyed: false, .. }) => log.admitted_while(&own, invite),
            _ => log.admitted_invite(&own) == Some(invite),
        })
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn superseded(&self, root: &Digest) -> bool {
        self.holdings
            .accounts
            .get(root)
            .and_then(Log::user)
            .and_then(|user| self.pins.get(user))
            .is_some_and(|pinned| pinned != root)
    }

    /// docs/spec/sync/keys.yaml, Invited
    fn rejoin(&mut self, join: KeyringJoin) {
        let Some((inviter, invitation)) = Invitation::decode(&join.text) else {
            self.unkept.unjoined.push(join.token);
            return;
        };
        self.entering.insert(
            join.token,
            Join::new(join.text, invitation, inviter, join.filed),
        );
    }

    /// docs/spec/sync/keys.yaml, Unlock
    pub(super) fn starting_over(&self) -> Option<Digest> {
        self.attempt.names()
    }

    fn unattempt(&mut self) {
        *self.attempt = Attempt::None;
        self.unkept.attempt = Some(KeyringAttempt::Cleared);
    }

    /// docs/spec/sync/keys.yaml, Unlock, Unlocked
    pub(super) fn over_refused(&mut self, replaced: Digest, refusal: &remote::KeyringRefusal) {
        if self.attempt.names() != Some(replaced) {
            return;
        }
        let token = self.attempt.token().map(str::to_owned);
        self.unattempt();
        if let Some(Act::Enter {
            token: acting,
            refused,
            ..
        }) = &mut *self.act
            && token.as_ref() == Some(acting)
        {
            *refused = Some((refusal.code.clone(), refusal.message.clone()));
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn invite_reads(&self, reads: &mut remote::KeyringAsks) {
        for (token, entering) in &*self.entering {
            if matches!(
                entering.stage,
                Stage::Filed {
                    completion: Some(_)
                }
            ) && entering.admitted()
            {
                continue;
            }
            reads.insert(
                remote::KeyringRead::Escrow(token.clone()),
                args(&[("token", text(token))]),
            );
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn escrowed(&mut self, token: &str, value: &Value) -> bool {
        let root = value
            .get("root")
            .and_then(Value::as_str)
            .and_then(fixed::<32>);
        let invite = value
            .get("invite")
            .and_then(Value::as_str)
            .and_then(fixed::<32>);
        let table = value.get("table").and_then(Value::as_str);
        let row = value.get("row").and_then(Value::as_str);
        let (Some(root), Some(invite), Some(table), Some(row)) = (root, invite, table, row) else {
            return false;
        };
        let name = (table.to_owned(), row.to_owned());
        let admitted = value.get("admitted").and_then(Value::as_bool) == Some(true);
        let escrow = value
            .get("escrow")
            .and_then(|escrow| escrow.get("bytes"))
            .and_then(bytes_of)
            .and_then(wrap_of);
        let Some(entering) = self.entering.get_mut(token) else {
            return false;
        };
        let was = entering.escrow.as_ref().map(|held| held.root);
        let (moved, wrap) = match entering.escrow.take() {
            Some(held) => (
                held.root != root || held.admitted != admitted || escrow.is_some(),
                escrow.or(held.wrap),
            ),
            None => (true, escrow),
        };
        entering.escrow = Some(Escrow {
            name: name.clone(),
            root,
            invite,
            admitted,
            wrap,
        });
        self.need(&name);
        let audience = self.audiences.hold(&name, Tended::kept);
        // docs/spec/sync/keys.yaml, Invited
        if audience
            .ring
            .log
            .as_ref()
            .is_some_and(|log| log.invite_at(&invite).is_none())
        {
            audience.ring.behind = audience.ring.behind.max(audience.ring.length() + 1);
        }
        if audience.found == Found::Asked {
            audience.found = Found::Rooted(root);
            self.roots.insert(root, name);
        }
        if was != Some(root) {
            for root in was.into_iter().chain([root]) {
                self.rejoined(&root);
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn unescrowed(&mut self, token: &str, refusal: &remote::KeyringRefusal) -> bool {
        let admitted = self
            .entering
            .get(token)
            .and_then(Join::named)
            .is_some_and(|(name, invite)| self.admitted(name, &invite));
        let Some(entering) = self.entering.get_mut(token) else {
            return false;
        };
        let ended = match entering.stage {
            Stage::Unfiled => true,
            Stage::Filed { .. } => !admitted,
            Stage::Sent { .. } | Stage::Lapsed | Stage::Refused { .. } => false,
        };
        if !ended {
            return false;
        }
        entering.stage = Stage::Refused {
            code: refusal.code.clone(),
            message: refusal.message.clone(),
        };
        true
    }

    /// docs/spec/sync/keys.yaml, Join; docs/spec/sync/remote.yaml, Ended
    pub(super) fn unfiled(&mut self, id: u64) -> bool {
        let Some(token) = self.filing.remove(&id) else {
            return false;
        };
        if let Some(entering) = self.entering.get_mut(&token)
            && matches!(entering.stage, Stage::Sent { id: sent } if sent == id)
        {
            entering.stage = Stage::Lapsed;
        }
        true
    }

    /// docs/spec/sync/keys.yaml, Join; docs/spec/sync/remote.yaml, Ended
    pub(super) fn refile(&mut self) -> bool {
        let mut moved = false;
        for entering in self.entering.values_mut() {
            if matches!(entering.stage, Stage::Lapsed) {
                entering.stage = Stage::Unfiled;
                moved = true;
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Join
    pub(super) fn filed(
        &mut self,
        id: u64,
        result: Result<&Value, &remote::KeyringRefusal>,
    ) -> Option<bool> {
        let token = self.filing.remove(&id)?;
        let entering = self.entering.get_mut(&token)?;
        if !matches!(entering.stage, Stage::Sent { id: sent } if sent == id) {
            return Some(true);
        }
        match result {
            Ok(_) => {
                entering.stage = Stage::Filed { completion: None };
                self.unkept.joins.push(KeyringJoin {
                    token,
                    text: entering.text.clone(),
                    filed: true,
                });
            }
            Err(refusal) => {
                entering.stage = Stage::Refused {
                    code: refusal.code.clone(),
                    message: refusal.message.clone(),
                };
            }
        }
        Some(true)
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn complete(&mut self, entropy: &mut Entropy) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        let unfiled: Vec<String> = self
            .entering
            .iter()
            .filter(|(_, entering)| {
                matches!(entering.stage, Stage::Unfiled) && entering.escrow.is_some()
            })
            .map(|(token, _)| token.clone())
            .collect();
        let mut filed = false;
        for token in unfiled {
            if !matches!(&*self.act, Some(Act::Enter { token: acting, .. }) if *acting == token) {
                let before = self.appended;
                drop(self.file(&token));
                filed |= self.appended != before;
            }
        }
        // docs/spec/sync/keys.yaml, Join
        let refused: Vec<String> = self
            .entering
            .iter()
            .filter(|(token, entering)| {
                matches!(entering.stage, Stage::Refused { .. })
                    && !matches!(&*self.act, Some(Act::Enter { token: acting, .. }) if acting == *token)
            })
            .map(|(token, _)| token.clone())
            .collect();
        for token in &refused {
            self.forget_join(token);
        }
        let tokens: Vec<String> = self
            .entering
            .iter()
            .filter(|(_, entering)| entering.filed() && entering.admitted())
            .map(|(token, _)| token.clone())
            .collect();
        let mut moved = filed || !refused.is_empty();
        for token in tokens {
            match self.completion(entropy, &own, &token) {
                Ok(Some(true)) => moved = true,
                Ok(Some(false)) => {
                    // docs/spec/sync/keys.yaml, Trusted, Unlock
                    if let Some((name, invite)) = self
                        .entering
                        .get(&token)
                        .and_then(Join::named)
                        .map(|(name, invite)| (name.clone(), invite))
                        && self.admitted(&name, &invite)
                        && self.links.contains_key(&(name, invite))
                    {
                        continue;
                    }
                    if let Some(entering) = self.entering.get(&token)
                        && self.attempt.token() == Some(token.as_str())
                        && matches!(&*self.act, Some(Act::Enter { token: acting, .. }) if *acting == token)
                        && let Some(((_, row), _)) = entering.named()
                    {
                        self.joined.insert(token.clone(), row.clone());
                    }
                    self.forget_join(&token);
                    moved = true;
                }
                Ok(None) | Err(_) => {}
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Join
    fn completion(
        &mut self,
        entropy: &mut Entropy,
        own: &Digest,
        token: &str,
    ) -> Result<Option<bool>, seal::SealError> {
        let Some(entering) = self.entering.get(token) else {
            return Ok(None);
        };
        let Some((name, invite)) = entering
            .named()
            .map(|(name, invite)| (name.clone(), invite))
        else {
            return Ok(None);
        };
        let Some(audience) = self.audiences.get(&name) else {
            return Ok(None);
        };
        let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
            return Ok(None);
        };
        if log.rooted(named, own).is_ok() {
            return Ok(Some(false));
        }
        if matches!(entering.stage, Stage::Filed { completion: Some(id) } if self.proposals.contains_key(&id))
            || !audience.ring.settled(log.length())
        {
            return Ok(None);
        }
        if !log.invite_at(&invite).is_some_and(|(_, live)| live) {
            return Ok(Some(false));
        }
        let root = audience
            .ring
            .root()
            .ok_or(seal::SealError::Malformed("a root"))?;
        let account = self
            .holdings
            .accounts
            .get(own)
            .ok_or(seal::SealError::Malformed("an account log"))?;
        let (_, public) = account
            .key()
            .ok_or(seal::SealError::Malformed("an account key"))?;
        let public = *public;
        let published = account
            .public(&public)
            .cloned()
            .ok_or(seal::SealError::Malformed("an account key"))?;
        let anchor = self.position(own)?;
        // docs/spec/sync/keys.yaml, Invited
        let inviter = log
            .inviter(&invite)
            .ok_or(seal::SealError::Malformed("an invite's signer"))?;
        let inviter = self.position(inviter)?;
        let wraps = match (
            log.key(),
            entering
                .escrow
                .as_ref()
                .and_then(|escrow| escrow.wrap.as_ref()),
        ) {
            (None, _) => Vec::new(),
            (Some(_), None) => return Ok(None),
            (Some((id, _)), Some(escrow)) => {
                let id = *id;
                let (key, _) = log.unwrap(&entering.invitation.holder()?, escrow)?;
                self.counted.unwrapped += 1;
                let wrap = seal::wrap(entropy, &root, &published, &key)?;
                self.counted.wrapped += 1;
                vec![Self::wrap_row(&id, Kind::Account, own, &public, &wrap)]
            }
        };
        let proof = entering.invitation.prove(&invite, own)?;
        let mut entries: Vec<Entry> = audience.ring.entries.last().cloned().into_iter().collect();
        let bytes = self.signed(
            &mut entries,
            Some(&anchor),
            vec![Op::Invited {
                member: *own,
                recipient: public,
                invite,
                proof,
                inviter,
            }],
        )?;
        let id = self.proposed(
            Ringed::Audience(&name),
            (&entries, bytes),
            wraps,
            (Generation::Kept, None),
            Vec::new(),
            None,
        )?;
        if let Some(entering) = self.entering.get_mut(token) {
            entering.stage = Stage::Filed {
                completion: Some(id),
            };
        }
        Ok(Some(true))
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn link_pins(
        &self,
        name: &(String, String),
        log: &Log,
        (account, by): (&Digest, &Digest),
    ) -> bool {
        if self.superseded(by) {
            return false;
        }
        let pins = self.joins.as_ref().map(|joins| &joins.pins);
        let linked = |invite: &Digest| {
            self.links
                .get(&(name.clone(), *invite))
                .is_some_and(|link| link.root == *by)
        };
        let fits = |log: &Log, ring: &super::Ring| {
            let Some(room) = ring.root() else {
                return false;
            };
            let examined = |_: &Digest| {
                #[cfg(feature = "counters")]
                self.vouches.set(self.vouches.get() + 1);
            };
            let joined = |invite: &Digest| {
                examined(invite);
                pins.and_then(|pins| pins.get(&(room, *invite))) == Some(by)
            };
            let linked = |invite: &Digest| {
                examined(invite);
                linked(invite)
            };
            match ring.name() {
                Some(Name::Row { keyed: false, .. }) => {
                    let minted = |invite: &Digest| {
                        examined(invite);
                        log.minted(invite).is_some_and(|(inviter, _)| inviter == by)
                    };
                    pins.is_some_and(|pins| {
                        pins.range((room, [0; 32])..=(room, [u8::MAX; 32]))
                            .any(|((_, invite), inviter)| inviter == by && minted(invite))
                    }) || self
                        .links
                        .range((name.clone(), [0; 32])..=(name.clone(), [u8::MAX; 32]))
                        .any(|((_, invite), link)| link.root == *by && minted(invite))
                }
                _ => log.admitted_invite(account).is_some_and(|invite| {
                    log.minted(invite).is_some_and(|(inviter, _)| inviter == by)
                        && (joined(invite) || linked(invite))
                }),
            }
        };
        let Some(held) = self.audiences.get(name) else {
            return false;
        };
        if fits(log, &held.ring) {
            return true;
        }
        // docs/spec/sync/keys.yaml, Trusted, Succeeded
        let mut successor = log;
        let mut prior = held.audience.prior.as_deref();
        while let Some(held) = prior {
            let Some(log) = held.ring.log.as_ref() else {
                return false;
            };
            if successor.removed(account).is_some() {
                return false;
            }
            if fits(log, &held.ring) {
                return true;
            }
            successor = log;
            prior = held.prior.as_deref();
        }
        false
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn joining(&self, root: &Digest) -> Option<&str> {
        self.entering
            .iter()
            .find(|(_, entering)| {
                entering
                    .escrow
                    .as_ref()
                    .is_some_and(|escrow| escrow.root == *root)
            })
            .map(|(token, _)| token.as_str())
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(crate) fn sharing(&self) -> bool {
        !self.shares.is_empty()
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(crate) fn present(&mut self, host: &mut dyn Share) {
        for (link, token) in self.shares.drain(..) {
            host.share(&link, &token);
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
    pub(super) fn escrows(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        escrowed: &[(Digest, Public)],
        key: &seal::Key,
    ) -> Result<Vec<Value>, seal::SealError> {
        let mut escrows = Vec::with_capacity(escrowed.len());
        for (invite, recipient) in escrowed {
            let wrap = seal::wrap(entropy, root, recipient, key)?;
            self.counted.wrapped += 1;
            let mut row = Object::with_capacity(3);
            row.insert("invite", text(&Hex::encode(invite)));
            row.insert("key", text(&Hex::encode(key.id())));
            row.insert("bytes", Value::Bytes(encoded(&wrap, Wrap::encode)));
            escrows.push(Value::Object(row));
        }
        Ok(escrows)
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn owe_anchors(&mut self, own: &Digest) {
        let Some(past) = self.holdings.accounts.get(own).map(Log::length) else {
            return;
        };
        let mut anchored = Vec::new();
        for (name, audience) in &*self.audiences {
            let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
                continue;
            };
            // docs/spec/sync/keys.yaml, Anchored
            let member = log.names(named)
                && log
                    .members()
                    .any(|member| member.kind == Kind::Account && member.key == *own);
            if log.key().is_none()
                && member
                && self.anchors.insert(name.clone(), past) != Some(past)
            {
                anchored.push(name.clone());
                self.unkept.anchors.push(KeyringAnchor {
                    table: name.0.clone(),
                    row: name.1.clone(),
                    past,
                });
            }
        }
        for name in &anchored {
            self.need(name);
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    fn unanchor(&mut self, name: &(String, String)) {
        if self.anchors.remove(name).is_some() {
            self.unkept.anchored.push(KeyringAudience {
                table: name.0.clone(),
                row: name.1.clone(),
            });
        }
    }

    /// docs/spec/sync/keys.yaml, Anchored
    pub(super) fn reanchor(&mut self) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        if self.stale() {
            return false;
        }
        let owed: Vec<((String, String), u64)> = (self.anchors.iter())
            .map(|(name, past)| (name.clone(), *past))
            .collect();
        let mut moved = false;
        for (name, past) in owed {
            let Ok(anchor) = self.position(&own) else {
                return moved;
            };
            let Some(audience) = self.audiences.get(&name) else {
                self.unanchor(&name);
                continue;
            };
            let (Some(log), Some(rooted)) = (&audience.ring.log, audience.ring.name()) else {
                continue;
            };
            // docs/spec/sync/keys.yaml, Anchored
            let settled = audience.ring.settled(log.length());
            if log.key().is_some()
                || log.cleaned(&own).is_some_and(|covered| covered > past)
                || (settled && !log.member(&own))
            {
                self.unanchor(&name);
                continue;
            }
            if !settled || u64::from(anchor.length) <= past {
                continue;
            }
            // docs/spec/sync/keys.yaml, Anchored
            let voided = log.voided(&*self.holdings, &own, &anchor);
            let mut seated = self.seated_users(log, &|member| voided.contains(member));
            let gone = voided
                .iter()
                .filter(|_| !voided.contains(&own))
                .map(|key| Member {
                    kind: Kind::Account,
                    key: *key,
                });
            let (readd, _) = self.rejoining(&name, gone.collect(), &mut seated);
            // docs/spec/sync/keys.yaml, Anchored, Trusted
            let may_add =
                !readd.is_empty() && self.vouched(&name, log, &own, &|_, row| Some(row.to_owned()));
            let ops: Vec<Op> = std::iter::once(Op::Anchor)
                .chain(
                    (readd.iter().filter(|_| may_add))
                        .filter_map(|member| self.added_again(log, rooted, &own, member).ok()),
                )
                .collect();
            let mut entries: Vec<Entry> =
                audience.ring.entries.last().cloned().into_iter().collect();
            let Ok(bytes) = self.signed(&mut entries, Some(&anchor), ops) else {
                continue;
            };
            moved |= self
                .proposed(
                    Ringed::Audience(&name),
                    (&entries, bytes),
                    Vec::new(),
                    (Generation::Kept, None),
                    Vec::new(),
                    None,
                )
                .is_ok();
        }
        moved
    }
}
