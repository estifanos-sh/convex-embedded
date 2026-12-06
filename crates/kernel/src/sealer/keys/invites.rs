//! An audience's invites as this device mints and redeems them (docs/spec/sync/keys.yaml, Invited,
//! Trusted): `keys.invite` signs an `Invite` with its escrow and hands the link to the host's
//! share once the log orders it; `keys.unlock` of an invite's text pins the inviter's root for that
//! audience alone, files the join, and, once the application's join admits it, reads the escrow
//! and appends this account's own `Invited`. Every wait ends on a keyring answer.

use seal::layout::{Entry, Kind, Op, Wrap};
use seal::{Entropy, Fingerprint, Invitation};
use storage::KeyringEntry;
use value::{Digest, Hex, Object, Value};

use super::acts::{Act, Moved};
use super::{Audience, Found, Keys, Proposed, args, bytes_of, encoded, fixed, read, text, wrap_of};

/// The `_embedded/keyrings` mutation a join is filed through, and the query its escrow is read by.
pub(super) const JOIN: &str = "_embedded/keyrings:join";
const ESCROW: &str = "_embedded/keyrings:escrow";

/// What presents an invite's share on a host: the platform's share sheet carrying the link
/// `<url>#<text>`, whose fragment no server receives (docs/spec/sync/keys.yaml, Invited).
pub trait Share {
    fn share(&mut self, link: &str);
}

/// A join this device's `keys.unlock` of an invite's text filed, completed by its own `Invited`.
pub(crate) struct Entering {
    invitation: Invitation,
    /// The inviter's root as the text names it: the log is admitted only when the `Invite` is
    /// signed by a device of a root it names.
    inviter: Fingerprint,
    /// The audience the escrow read answered, its root, and the `Invite`'s digest.
    name: Option<(String, String)>,
    root: Option<Digest>,
    invite: Option<Digest>,
    /// Whether the application's join admitted it, and the escrow then answered.
    admitted: bool,
    escrow: Option<Wrap>,
    /// The append filing the join, and whether the deployment kept it.
    filing: Option<u64>,
    filed: bool,
    /// The append carrying this account's `Invited`.
    completing: Option<u64>,
    refused: Option<(String, String)>,
}

/// An invite `keys.invite` minted, until the log orders its `Invite`.
pub(crate) struct Minted {
    invitation: Invitation,
    key: [u8; 32],
    appended: u64,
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
        "EMBEDDED_PENDING" => "EMBEDDED_PENDING",
        "EMBEDDED_UNAUTHENTICATED" => "EMBEDDED_UNAUTHENTICATED",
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
    /// continued; it answers the token once the log orders and this device verifies the `Invite`,
    /// and the link goes to the host's share alone.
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
        let moved = match &mut act {
            Act::Invite { name, url, minted } => self.minting(entropy, name, url, minted),
            _ => Moved::Waits,
        };
        match moved {
            Moved::Waits if !online => refused(
                "EMBEDDED_PENDING",
                "the deployment is out of reach, which orders the audience's invite",
            ),
            Moved::Waits => {
                self.act = Some(act);
                Moved::Waits
            }
            moved => moved,
        }
    }

    fn minting(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
        url: &str,
        minted: &mut Option<Minted>,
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
        if let Some(held) = minted.as_ref() {
            if log.invite(&held.key).is_some() {
                let link = format!("{url}#{}", held.invitation.text(&own));
                self.shares.push(link);
                return match held.invitation.token() {
                    Ok(token) => Moved::Token(token),
                    Err(_) => refused("EMBEDDED_INVARIANT", "an invite's token"),
                };
            }
            if self.proposals.contains_key(&held.appended) {
                return Moved::Waits;
            }
        }
        if !audience.ring.settled(log.length()) {
            return Moved::Waits;
        }
        match self.mint(entropy, name) {
            Ok(Some(held)) => {
                *minted = Some(held);
                Moved::Waits
            }
            Ok(None) => Moved::Waits,
            Err(_) => refused(
                "EMBEDDED_INVARIANT",
                "keys.invite: an invite that did not sign",
            ),
        }
    }

    /// Signs the `Invite` of a fresh seed on the audience `name` with, keyed, one wrap of its
    /// newest generation to the invite's recipient, and appends it registering its token.
    fn mint(
        &mut self,
        entropy: &mut Entropy,
        name: &(String, String),
    ) -> Result<Option<Minted>, seal::SealError> {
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
        let invitation = Invitation::fresh(entropy);
        let key = invitation.key()?;
        let recipient = *invitation.holder()?.public();
        let token = invitation.token()?;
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
        registered.insert("token", text(&token));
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
        Ok(Some(Minted {
            invitation,
            key,
            appended,
        }))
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
    /// call ending once the deployment keeps it; a locked device's starts its user over, which
    /// this device refuses until it does.
    pub(super) fn entering(
        &self,
        inviter: Fingerprint,
        invitation: Invitation,
    ) -> Result<Act, Moved> {
        if !self.unlocked() {
            return Err(refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.unlock: an invite on a device that holds no keys of its account",
            ));
        }
        let token = invitation.token().map_err(|_| {
            refused(
                "EMBEDDED_INVALID_ARGUMENT",
                "keys.unlock: the value is no invite",
            )
        })?;
        Ok(Act::Enter {
            token,
            started: Some(Box::new(Entering {
                invitation,
                inviter,
                name: None,
                root: None,
                invite: None,
                admitted: false,
                escrow: None,
                filing: None,
                filed: false,
                completing: None,
                refused: None,
            })),
        })
    }

    /// The join act on the invite `token`: its escrow read answers the audience, whose log is
    /// admitted only holding that `Invite` signed by a device of the root the text names; the
    /// join is filed once, and the call ends when the deployment keeps it.
    pub(super) fn enter(&mut self, token: &str, started: &mut Option<Box<Entering>>) -> Moved {
        if let Some(started) = started.take() {
            self.entering.entry(token.to_owned()).or_insert(*started);
        }
        let Some(own) = self.account.as_ref().map(|account| account.root) else {
            return Moved::Waits;
        };
        let Some(entering) = self.entering.get_mut(token) else {
            return refused("EMBEDDED_INVALID_ARGUMENT", "keys.unlock: a dead invite");
        };
        if let Some((code, message)) = entering.refused.take() {
            self.entering.remove(token);
            return answered(&code, message);
        }
        if entering.filed {
            return Moved::Done;
        }
        if entering.filing.is_some() {
            return Moved::Waits;
        }
        let (Some(name), Some(invite)) = (entering.name.clone(), entering.invite) else {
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
        if let Some(inviter) = log.inviter(&invite).copied() {
            self.links.insert(name, inviter);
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
            entering.filing = Some(id);
        }
        Moved::Waits
    }

    fn dead(&mut self, token: &str, message: &str) -> Moved {
        self.entering.remove(token);
        refused("EMBEDDED_INVALID_ARGUMENT", message)
    }

    /// The escrow reads every join this device holds asks: answered with the audience before the
    /// join, and with its escrow once the application's join admitted it.
    pub(super) fn invite_reads(
        &self,
        reads: &mut std::collections::BTreeMap<String, remote::KeyringRead>,
    ) {
        for (token, entering) in &self.entering {
            if entering.completing.is_some() && entering.admitted {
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
        let moved =
            entering.root != Some(root) || entering.admitted != admitted || escrow.is_some();
        entering.root = Some(root);
        entering.invite = Some(invite);
        entering.name = Some(name.clone());
        entering.admitted = admitted;
        if escrow.is_some() {
            entering.escrow = escrow;
        }
        let audience = self
            .audiences
            .entry(name.clone())
            .or_insert_with(Audience::new);
        if audience.found == Found::Asking {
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
        if entering.filed {
            return false;
        }
        entering.refused = Some((refusal.code.clone(), refusal.message.clone()));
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
        entering.filing = None;
        match result {
            Ok(_) => entering.filed = true,
            Err(refusal) => {
                entering.refused = Some((refusal.code.clone(), refusal.message.clone()));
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
        let tokens: Vec<String> = self
            .entering
            .iter()
            .filter(|(_, entering)| entering.filed && entering.admitted)
            .map(|(token, _)| token.clone())
            .collect();
        let mut moved = false;
        for token in tokens {
            match self.completion(entropy, &own, &token) {
                Ok(Some(true)) => moved = true,
                Ok(Some(false)) => {
                    self.entering.remove(&token);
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
        let (Some(name), Some(invite)) = (entering.name.clone(), entering.invite) else {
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
        if entering
            .completing
            .is_some_and(|id| self.proposals.contains_key(&id))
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
        let wraps = match (log.key(), entering.escrow.as_ref()) {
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
            }],
        )?;
        let id = self.propose_on(&name, (root, prev, held), &entries, bytes, wraps, |_| {})?;
        if let Some(entering) = self.entering.get_mut(token) {
            entering.completing = Some(id);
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
            .find(|(_, entering)| entering.root.as_ref() == Some(root))
            .map(|(token, _)| token.as_str())
    }

    /// Hands each link an invite owes its share to `host`.
    pub(crate) fn present(&mut self, host: &mut dyn Share) {
        for link in self.shares.drain(..) {
            host.share(&link);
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
            if log.key().is_none() && log.rooted(named, own).is_ok() {
                self.anchors.insert(name.clone());
            }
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
                self.anchors.remove(&name);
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
                self.anchors.remove(&name);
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
                self.anchors.remove(&name);
                moved = true;
            }
        }
        moved
    }
}
