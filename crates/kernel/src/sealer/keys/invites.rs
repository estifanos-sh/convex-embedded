//! docs/spec/sync/keys.yaml, Invited, Trusted, Join

use seal::layout::{Entry, Kind, Op, Public, Wrap};
use seal::{Entropy, Fingerprint, Invitation};
use storage::{KeyringAudience, KeyringEntry, KeyringJoin, KeyringLink, KeyringMint};
use value::{Digest, Hex, Object, Value};

use super::acts::{Act, Entered, Linked, Moved};
use super::{
    Audience, Found, Keys, Proposed, Sent, args, bytes_of, encoded, fixed, read, text, wrap_of,
};

/// docs/spec/sync/keys.yaml, Invited
pub(super) const JOIN: &str = "_embedded/keyrings:join";
const ESCROW: &str = "_embedded/keyrings:escrow";

/// docs/spec/sync/keys.yaml, Invited
pub trait Share {
    fn share(&mut self, link: &str, token: &str);
}

/// docs/spec/sync/keys.yaml, Join
pub(crate) struct Join {
    /// docs/spec/sync/keys.yaml, Join
    text: String,
    /// docs/spec/sync/keys.yaml, Unlock
    over: bool,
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
fn answered(code: &str, message: String) -> Moved {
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
            // docs/spec/sync/keys.yaml, Invited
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

    /// docs/spec/sync/keys.yaml, Invited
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

    /// docs/spec/sync/keys.yaml, Invited, Ordered
    pub(super) fn invite_resent(&mut self, lapsed: u64, sent: u64) {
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
            if let Append::Sent { id, .. } = &mut held.append
                && *id == lapsed
            {
                *id = sent;
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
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

    /// docs/spec/sync/keys.yaml, Invited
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
        let calls = self.calls_since(appended);
        if let Some(audience) = self.audiences.get_mut(name) {
            audience.ring.proposed = Some(Proposed {
                sent: Sent::Out(appended),
                calls,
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

    /// docs/spec/sync/keys.yaml, Unlock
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

    /// docs/spec/sync/keys.yaml, Invited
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

    /// docs/spec/sync/keys.yaml, Join
    fn forget_join(&mut self, token: &str) {
        if self.entering.remove(token).is_some() {
            self.unkept.unjoined.push(token.to_owned());
        }
    }

    /// docs/spec/sync/keys.yaml, Invited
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

    /// docs/spec/sync/keys.yaml, Unlock
    pub(super) fn starting_over(&self) -> bool {
        self.entering.values().any(|entering| entering.over)
    }

    /// docs/spec/sync/keys.yaml, Invited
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
        moved
    }

    /// docs/spec/sync/keys.yaml, Invited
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

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn link_pins(&self, name: &(String, String), by: &Digest) -> bool {
        self.links.get(name) == Some(by)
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
        for (name, audience) in &self.audiences {
            let (Some(log), Some(named)) = (&audience.ring.log, audience.ring.name()) else {
                continue;
            };
            // docs/spec/sync/keys.yaml, Anchored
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

    /// docs/spec/sync/keys.yaml, Anchored
    fn unanchor(&mut self, name: &(String, String)) {
        if self.anchors.remove(name) {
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
