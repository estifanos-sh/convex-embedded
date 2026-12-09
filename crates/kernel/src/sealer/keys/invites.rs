//! An audience's invites as this device mints and redeems them (docs/spec/sync/keys.yaml, Invited,
//! Trusted): `keys.invite` signs an `Invite` with its escrow and hands the link to the host's
//! share once the log orders it; `keys.unlock` of an invite's text pins the inviter's root for that
//! audience alone, files the join, and, once the application's join admits it, reads the escrow
//! and appends this account's own `Invited`. Every wait ends on a keyring answer.

use seal::layout::{Entry, Kind, Op, Wrap};
use seal::{Entropy, Fingerprint, Invitation};
use storage::{KeyringAudience, KeyringEntry, KeyringJoin, KeyringLink, KeyringMint};
use value::{Digest, Hex, Object, Value};

use super::acts::{Act, Entered, Linked, Moved};
use super::{Audience, Found, Keys, Proposed, args, bytes_of, encoded, fixed, read, text, wrap_of};

/// The `_embedded/keyrings` mutation a join is filed through, and the query its escrow is read by.
pub(super) const JOIN: &str = "_embedded/keyrings:join";
const ESCROW: &str = "_embedded/keyrings:escrow";

/// What presents an invite's share on a host: the platform's share sheet carrying the link
/// `<url>#<text>`, whose fragment no server receives, beside the token its call answers, by which
/// the host finds the caller (docs/spec/sync/keys.yaml, Invited).
pub trait Share {
    fn share(&mut self, link: &str, token: &str);
}

/// A join this device's `keys.unlock` of an invite's text filed, completed by its own `Invited`,
/// kept in the store until it is.
pub(crate) struct Join {
    /// The text it was unlocked with, which the store keeps in its place.
    text: String,
    /// Whether it started this user over: a locked device's invite roots a fresh account first
    /// (docs/spec/sync/keys.yaml, Unlock).
    over: bool,
    invitation: Invitation,
    /// The inviter's root as the text names it: the log is admitted only when the `Invite` is
    /// signed by a device of a root it names.
    inviter: Fingerprint,
    /// What its escrow read last answered.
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
    Sent { id: u64 },
    Filed { completion: Option<u64> },
    Refused { code: String, message: String },
}

impl Join {
    fn new(
        text: String,
        over: bool,
        invitation: Invitation,
        inviter: Fingerprint,
        filed: bool,
    ) -> Self {
        Self {
            text,
            over,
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

/// An invite `keys.invite` drew and shared, until the log orders its `Invite` or the deployment
/// refuses it: every append of it signs this one seed, so a link already shared stays the one the
/// log orders (docs/spec/sync/keys.yaml, Invited).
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

/// A refusal the deployment answered a join or an escrow read with, as its own code.
#[cold]
#[optimize(size)]
#[inline(never)]
fn answered(code: &str, message: String) -> Moved {
    let code = match code {
        "EMBEDDED_INVALID_ARGUMENT" => "EMBEDDED_INVALID_ARGUMENT",
        "EMBEDDED_UNHELD" => "EMBEDDED_UNHELD",
        _ => "EMBEDDED_REPLICATION",
    };
    Moved::Refused(code, message)
}

/// docs/spec/sync/keys.yaml, Invited: an absolute URL with no fragment of its own: a scheme, its
/// `:` and a body, nothing a share would split.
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
    /// docs/spec/sync/keys.yaml, Invited: the invite act on the audience row `name`, started or
    /// continued; the link goes to the host's share in the run that drew its seed, and the call
    /// answers the token and that link once the log orders and this device verifies the `Invite`.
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
            self.act = Some(Act::Invite {
                name,
                url: url.to_owned(),
                minted: None,
            });
        }
        let Some(mut act) = self.act.take() else {
            return Moved::Done;
        };
        let (moved, shared) = match &mut act {
            Act::Invite { name, url, minted } => {
                let moved = self.minting(entropy, name, url, minted, online);
                let token = minted.as_ref().map(|(held, _)| held.token.clone());
                if let Some(token) = &token
                    && !matches!(moved, Moved::Waits)
                {
                    self.unkept.unminted.push(token.clone());
                }
                (moved, token.is_some())
            }
            _ => (Moved::Waits, false),
        };
        match moved {
            // docs/spec/sync/keys.yaml, Invited: a link already shared keeps its seed until the
            // log orders its `Invite` or the deployment refuses it, offline or not.
            Moved::Waits if !online && !shared => refused(
                "EMBEDDED_UNHELD",
                "the deployment is out of reach, which orders the audience's invite",
            ),
            Moved::Waits => {
                self.act = Some(act);
                Moved::Waits
            }
            moved => moved,
        }
    }

    /// The invite act once its audience's log is held: its seed drawn, kept in the store and its
    /// link shared within the run of the call that asked, before anything reaches the deployment,
    /// or the one a call before the last open shared on that audience shared again; then
    /// registered.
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
        let Some(audience) = self.audiences.get(name) else {
            self.audiences.insert(name.clone(), Audience::new());
            return Moved::Waits;
        };
        let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
            return Moved::Waits;
        };
        if log.rooted(named, &own).is_err() {
            return refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.invite: this device's account is no member of the audience",
            );
        }
        if minted.is_none() {
            let (url, drawn) = match self.resumed.remove(name) {
                Some(resumed) => resumed,
                None if !online => return Moved::Waits,
                None => {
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
                }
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

    /// docs/spec/sync/keys.yaml, Invited: the `Invite` of `held` on the audience `name`, appended on
    /// its one seed until the log orders it, which ends it (`Done`); signed again on the tip
    /// another append moved to; and refused as the deployment refused it on a tip that did not
    /// move, the refusal held until the call it answers ends.
    fn registering(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        held: &mut Minted,
    ) -> Moved {
        let Some(audience) = self.audiences.get(name) else {
            self.audiences.insert(name.clone(), Audience::new());
            return Moved::Waits;
        };
        let Some(log) = &audience.ring.log else {
            return Moved::Waits;
        };
        if log.invite(&held.key).is_some() {
            return Moved::Done;
        }
        if held
            .append
            .sent()
            .is_some_and(|(id, _)| self.proposals.contains_key(&id))
            || !audience.ring.settled(log.length())
        {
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

    /// docs/spec/sync/keys.yaml, Invited: the joins and the shared invites the store kept, taken
    /// back at an open.
    pub(super) fn retake(&mut self, joins: Vec<KeyringJoin>, minted: Vec<KeyringMint>) {
        for join in joins {
            self.rejoin(join);
        }
        for mint in minted {
            self.remint(mint);
        }
    }

    /// docs/spec/sync/keys.yaml, Invited: an invite the store kept from a call before this open,
    /// whose link is out, taken back to be registered under its one seed.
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

    /// docs/spec/sync/keys.yaml, Invited: each invite a call before this open shared, registered
    /// with no call waiting on it; one the log ordered is let go, from the store too, and one the
    /// deployment refused is held, with its refusal, for the next `keys.invite` call on its audience
    /// to answer. Whether an append was signed or an invite ended.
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

    /// docs/spec/sync/keys.yaml, Invited: the deployment refused the append `id`; an invite's is
    /// kept, so its call ends as refused unless the log moved past the tip it was signed on.
    pub(super) fn invite_refused(&mut self, id: u64, refusal: &remote::KeyringRefusal) {
        let acting = match self.act.as_mut() {
            Some(Act::Invite {
                minted: Some((held, _)),
                ..
            }) => Some(held),
            _ => None,
        };
        let held = acting
            .into_iter()
            .chain(self.resumed.values_mut().map(|(_, held)| held));
        for held in held {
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

    /// Signs the `Invite` of `invitation`, its public key `key`, on the audience `name` with, keyed,
    /// one wrap of its newest generation to the invite's recipient, and appends it registering its
    /// token: the append's number and the tip it was signed on.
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
        let recipient = *invitation.holder()?.public();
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
        let held = audience.ring.length();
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
        let appended = self.propose_on(
            name,
            (root, prev, held),
            &entries,
            bytes,
            Vec::new(),
            |call| {
                call.insert("invite", Value::Object(registered));
            },
        )?;
        Ok(Some((appended, prev)))
    }

    /// Files `bytes`, signed past `prev` on the audience `name`'s log `held` long, as this
    /// device's proposal there, with `wraps` and what `extra` adds to the call.
    pub(super) fn propose_on(
        &mut self,
        name: &(String, String),
        (root, prev, held): (Digest, Digest, u64),
        entries: &[Entry],
        bytes: Vec<Vec<u8>>,
        wraps: Vec<Value>,
        extra: impl FnOnce(&mut Object),
    ) -> Result<u64, seal::SealError> {
        let tip = entries
            .last()
            .ok_or(seal::SealError::Malformed("an append"))?
            .digest()?;
        let stored: Vec<KeyringEntry> = bytes
            .iter()
            .map(|bytes| KeyringEntry {
                bytes: bytes.clone(),
                recipients: Vec::new(),
            })
            .collect();
        let length = held + u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let mut call = Object::with_capacity(5);
        call.insert("root", text(&Hex::encode(&root)));
        call.insert(
            "entries",
            Value::Array(bytes.into_iter().map(Value::Bytes).collect()),
        );
        call.insert("wraps", Value::Array(wraps));
        call.insert("senders", Value::Array(Vec::new()));
        extra(&mut call);
        let appended = self.sent(call);
        self.proposals.insert(appended, root);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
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
        self.hold(name);
        Ok(appended)
    }

    /// docs/spec/sync/keys.yaml, Unlock: an unlocked device's invite text files its join, the
    /// call ending once the deployment keeps it; a locked device's starts its user over: a fresh
    /// account rooted, then the join filed, the call ending once its `Invited` is ordered.
    pub(super) fn entering(
        &self,
        text: &str,
        inviter: Fingerprint,
        invitation: Invitation,
    ) -> Result<Act, Moved> {
        let over = !self.unlocked();
        if over && self.own_root().is_none() {
            return Err(Moved::Waits);
        }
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
                over,
                invitation,
                inviter,
                false,
            ))),
        })
    }

    /// The join act on the invite `token`: its escrow read answers the audience, whose log is
    /// admitted only holding that `Invite` signed by a device of the root the text names; the
    /// join is filed once, and the call ends when the deployment keeps it.
    pub(super) fn enter(
        &mut self,
        token: &str,
        over: bool,
        started: &mut Option<Box<Join>>,
    ) -> Moved {
        if let Some(started) = started.take() {
            self.unkept.joins.push(KeyringJoin {
                token: token.to_owned(),
                text: started.text.clone(),
                over: started.over,
                filed: false,
            });
            self.entering.entry(token.to_owned()).or_insert(*started);
        }
        if over && let Some(audience) = self.joined.remove(token) {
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
            Stage::Filed { .. } => match (entering.named(), over) {
                (Some(((_, row), _)), false) => Moved::Entered(Box::new(Entered {
                    audience: row.clone(),
                    token: token.to_owned(),
                })),
                _ => Moved::Waits,
            },
            Stage::Sent { .. } => Moved::Waits,
            Stage::Unfiled => self.file(token),
        }
    }

    /// Files the join `token`, once its escrow read answered the audience and the log holds the
    /// `Invite` its text names live: from its call, or, for a join the store kept across a
    /// restart, from the turn.
    fn file(&mut self, token: &str) -> Moved {
        let unlocked = self.unlocked();
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Moved::Waits;
        };
        let Some(entering) = self.entering.get_mut(token) else {
            return Moved::Waits;
        };
        if !matches!(entering.stage, Stage::Unfiled) || (entering.over && !unlocked) {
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
        let Some(entering) = self.entering.get(token) else {
            return Moved::Waits;
        };
        let Ok(key) = entering.invitation.key() else {
            return refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.unlock: the value is no invite",
            );
        };
        if !log.invited_by(&invite, &key, &entering.inviter) {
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
        if let Some(inviter) = log.inviter(&invite).copied()
            && self.links.insert(name.clone(), inviter) != Some(inviter)
        {
            self.unkept.links.push(KeyringLink {
                table: name.0,
                row: name.1,
                root: inviter,
            });
        }
        let Ok(proof) = entering.invitation.prove(&invite, &own) else {
            return refused("EMBEDDED_INVARIANT", "keys.unlock: a join's proof");
        };
        let mut call = Object::with_capacity(3);
        call.insert("token", text(token));
        call.insert("account", text(&Hex::encode(&own)));
        call.insert("proof", Value::Bytes(proof.to_vec()));
        let id = self.sent_to(JOIN, call);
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

    /// Lets the join `token` go, from the store too.
    fn forget_join(&mut self, token: &str) {
        if self.entering.remove(token).is_some() {
            self.unkept.unjoined.push(token.to_owned());
        }
    }

    /// docs/spec/sync/keys.yaml, Invited: a join the store kept, taken back at an open; one whose
    /// text no longer decodes is let go.
    fn rejoin(&mut self, join: KeyringJoin) {
        let Some((inviter, invitation)) = Invitation::decode(&join.text) else {
            self.unkept.unjoined.push(join.token);
            return;
        };
        self.entering.insert(
            join.token,
            Join::new(join.text, join.over, invitation, inviter, join.filed),
        );
    }

    /// docs/spec/sync/keys.yaml, Unlock: whether a join this device holds starts its user over.
    pub(super) fn starting_over(&self) -> bool {
        self.entering.values().any(|entering| entering.over)
    }

    /// The escrow reads every join this device holds asks: answered with the audience before the
    /// join, and with its escrow once the application's join admitted it.
    pub(super) fn invite_reads(
        &self,
        reads: &mut std::collections::BTreeMap<String, remote::KeyringRead>,
    ) {
        for (token, entering) in &self.entering {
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
                format!("escrow:{token}"),
                read(ESCROW, args(&[("token", text(token))])),
            );
        }
    }

    /// The deployment answered the escrow read of `token`: the audience it names is read from
    /// its root, and, admitted, the escrow it holds.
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
        let audience = self
            .audiences
            .entry(name.clone())
            .or_insert_with(Audience::new);
        if audience.found == Found::Asked {
            audience.found = Found::Rooted(root);
            self.roots.insert(root, name);
        }
        moved
    }

    /// The escrow read of `token` refused: a join not yet filed ends refused as the deployment
    /// refused it.
    pub(super) fn unescrowed(&mut self, token: &str, refusal: &remote::KeyringRefusal) -> bool {
        let Some(entering) = self.entering.get_mut(token) else {
            return false;
        };
        if !matches!(entering.stage, Stage::Unfiled) {
            return false;
        }
        entering.stage = Stage::Refused {
            code: refusal.code.clone(),
            message: refusal.message.clone(),
        };
        true
    }

    /// The join `id` filed was kept, or refused.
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
                    over: entering.over,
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

    /// docs/spec/sync/keys.yaml, Invited: each join the application's join admitted, completed by
    /// this account's own `Invited`, signed by this device anchored in its account's log, with, in
    /// a keyed audience, one wrap of the newest generation the escrow opens to its account's newest
    /// generation; a join whose `Invited` the log ordered is let go.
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
            if !matches!(&self.act, Some(Act::Enter { token: acting, .. }) if *acting == token) {
                let before = self.appended;
                drop(self.file(&token));
                filed |= self.appended != before;
            }
        }
        let tokens: Vec<String> = self
            .entering
            .iter()
            .filter(|(_, entering)| entering.filed() && entering.admitted())
            .map(|(token, _)| token.clone())
            .collect();
        let mut moved = filed;
        for token in tokens {
            match self.completion(entropy, &own, &token) {
                Ok(Some(true)) => moved = true,
                Ok(Some(false)) => {
                    if let Some(entering) = self.entering.get(&token)
                        && entering.over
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

    /// Whether the join `token` appended its `Invited` (`Some(true)`), ended (`Some(false)`), or
    /// still waits (`None`).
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
        let anchor = self.position(own)?;
        // docs/spec/sync/keys.yaml, Invited: the inviter's account log as this device holds it,
        // which every verifier reads the invite's void at.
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
                let wrap = seal::wrap(entropy, &root, &public, &key)?;
                self.counted.wrapped += 1;
                vec![Self::wrap_row(&id, Kind::Account, own, &public, &wrap)]
            }
        };
        let proof = entering.invitation.prove(&invite, own)?;
        let prev = audience
            .ring
            .tip()
            .ok_or(seal::SealError::Malformed("a tip"))?;
        let held = audience.ring.length();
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
        let id = self.propose_on(&name, (root, prev, held), &entries, bytes, wraps, |_| {})?;
        if let Some(entering) = self.entering.get_mut(token) {
            entering.stage = Stage::Filed {
                completion: Some(id),
            };
        }
        Ok(Some(true))
    }

    /// docs/spec/sync/keys.yaml, Trusted: whether a link pin of the audience `name` names `by`,
    /// the inviter's root an invite text this device unlocked named, counting there alone.
    pub(super) fn link_pins(&self, name: &(String, String), by: &Digest) -> bool {
        self.links.get(name) == Some(by)
    }

    /// The token of the join this device holds on the audience rooted at `root`, which its reads of
    /// that log carry while it is no member (docs/spec/sync/keys.yaml, Invited).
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

    /// Whether an invite owes its share a link.
    pub(crate) fn sharing(&self) -> bool {
        !self.shares.is_empty()
    }

    /// Hands each link an invite owes its share to `host`.
    pub(crate) fn present(&mut self, host: &mut dyn Share) {
        for (link, token) in self.shares.drain(..) {
            host.share(&link, &token);
        }
    }

    /// docs/spec/sync/keys.yaml, Invited: the escrows a fresh generation `key` of the audience
    /// rooted at `root` owes each live invite of `escrowed`, its entry's digest and recipient:
    /// rows of the invite's digest and its wrap, riding the `Key`'s call.
    pub(super) fn escrows(
        &mut self,
        entropy: &mut Entropy,
        root: &Digest,
        escrowed: &[(Digest, [u8; 32])],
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

    /// docs/spec/sync/keys.yaml, Anchored: each keyless audience this account is a member of owes
    /// an `Anchor{}` past the removal of a device of it, kept until it is appended.
    pub(super) fn owe_anchors(&mut self, own: &Digest) {
        for (name, audience) in &self.audiences {
            let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
                continue;
            };
            // A keyless log admits nobody `rooted` reads, for that waits on a first `Key`: its
            // members are the accounts it names.
            let member = log.names(named)
                && log
                    .members()
                    .any(|member| member.kind == Kind::Account && member.key == *own);
            if log.key().is_none() && member && self.anchors.insert(name.clone()) {
                self.unkept.anchors.push(KeyringAudience {
                    table: name.0.clone(),
                    row: name.1.clone(),
                });
            }
        }
    }

    /// An owed `Anchor{}` let go, from the store too.
    fn unanchor(&mut self, name: &(String, String)) {
        if self.anchors.remove(name) {
            self.unkept.anchored.push(KeyringAudience {
                table: name.0.clone(),
                row: name.1.clone(),
            });
        }
    }

    /// Appends each `Anchor{}` owed, once the account's log holds the removal it follows and the
    /// audience's log is settled.
    pub(super) fn reanchor(&mut self) -> bool {
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return false;
        };
        if self.stale() {
            return false;
        }
        let names: Vec<(String, String)> = self.anchors.iter().cloned().collect();
        let mut moved = false;
        for name in names {
            let Ok(anchor) = self.position(&own) else {
                return moved;
            };
            let Some(audience) = self.audiences.get(&name) else {
                self.unanchor(&name);
                continue;
            };
            let (Some(log), Some(root), Some(prev)) = (
                &audience.ring.log,
                audience.ring.root(),
                audience.ring.tip(),
            ) else {
                continue;
            };
            if log.key().is_some() || !audience.ring.settled(log.length()) {
                self.unanchor(&name);
                continue;
            }
            let held = audience.ring.length();
            let mut entries: Vec<Entry> =
                audience.ring.entries.last().cloned().into_iter().collect();
            let Ok(bytes) = self.signed(&mut entries, Some(&anchor), vec![Op::Anchor]) else {
                continue;
            };
            if self
                .propose_on(
                    &name,
                    (root, prev, held),
                    &entries,
                    bytes,
                    Vec::new(),
                    |_| {},
                )
                .is_ok()
            {
                self.unanchor(&name);
                moved = true;
            }
        }
        moved
    }
}
