//! The harness's handle on one device's keys.

use super::{
    Audience, BTreeMap, Code, Digest, EmbeddedStore, Entropy, Entry, Failure, Hex, KeyringEntry,
    KeyringsHeld, Keys, Log, Moved, Object, Op, Owed, Read, Reader, Share, Unopened, Value, Wanted,
    bytes_of, eras,
};

/// `keys.state` as `(unlocked, link, recovery, fingerprint)`.
type Stated = (bool, Option<String>, Option<String>, String);

/// docs/spec/sync/keys.yaml, Held: the keys as `bench-core scale sealer` drives them, with no store and
/// no deployment: loaded from what a store holds, a log extended by the entries an answer adds, a
/// member added, and each value sealed and opened, every one counted.
pub struct Bench {
    keys: Keys,
    entropy: Entropy,
    /// The pushes `owe` stood for so far, each its own, in call order.
    pushed: u64,
}

impl Bench {
    /// The keys `held` holds for `user` on the device whose seed is `seed`, as a reopen loads them.
    ///
    /// # Errors
    /// A seed that is not a device key.
    pub fn load(seed: &[u8; 32], user: &str, held: KeyringsHeld) -> Result<Self, String> {
        let seed = seal::Seed::take(seed.to_vec()).ok_or("a seed of 32 bytes")?;
        let pushed = held
            .owed
            .iter()
            .map(|owed| owed.push)
            .filter(|push| *push < u64::MAX)
            .max()
            .unwrap_or(0);
        let mut keys = Keys::load("bench".to_owned(), user.to_owned(), &seed, held)
            .map_err(|error| error.to_string())?;
        keys.label("Bench");
        Ok(Self {
            keys,
            entropy: Entropy::new(*seed.bytes()),
            pushed,
        })
    }

    /// What the keys counted so far: entries verified, keys unwrapped, values opened, values
    /// sealed and keys wrapped.
    #[must_use]
    pub const fn counted(&self) -> [u64; 5] {
        let counted = self.keys.counted;
        [
            counted.verified,
            counted.unwrapped,
            counted.opened,
            counted.sealed,
            counted.wrapped,
        ]
    }

    /// Seals `plaintext` to the audience row `row` of `table` as `place`'s field.
    ///
    /// # Errors
    /// What this device does not hold.
    pub fn seal(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.sealed(audience, place, plaintext, false)
    }

    /// Seals `plaintext` as a call while a session runs: what is still to be answered loads, so
    /// the call waits (docs/spec/fields/sealed.yaml, Unkeyed).
    ///
    /// # Errors
    /// `loading` while an answer it waits on is to come, else what this device does not hold.
    pub fn seal_online(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.sealed(audience, place, plaintext, true)
    }

    fn sealed(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        plaintext: &[u8],
        asking: bool,
    ) -> Result<Vec<u8>, String> {
        self.keys
            .seal(
                &mut self.entropy,
                audience,
                place,
                plaintext,
                &|_, row| Some(row.to_owned()),
                asking,
            )
            .map_err(|unsealed| match unsealed {
                Unopened::Unloaded => "loading".to_owned(),
                Unopened::Unheld(what) => what.to_owned(),
                Unopened::Forged => "forged".to_owned(),
            })
    }

    /// The membership row `member` of `user` in the audience row `audience`, delivered deleted.
    pub fn deleted(&mut self, audience: (&str, &str), user: &str, member: &str) {
        self.keys.deleted(audience.0, audience.1, user, member, 0);
    }

    /// The membership row `member` of `user` in the audience row `audience`, delivered deleted
    /// while the newest queued push held the commit sequence `queued`.
    pub fn deleted_at(&mut self, audience: (&str, &str), user: &str, member: &str, queued: u64) {
        self.keys
            .deleted(audience.0, audience.1, user, member, queued);
    }

    /// The audience whose sender key this device drew for `envelope`'s generation and handle, as
    /// a sealed file's read looks it up.
    #[must_use]
    pub fn own(&mut self, envelope: &[u8]) -> Option<(String, String)> {
        let (at, handle) = seal::sealed_under(envelope)?;
        self.keys.own(at, handle)
    }

    /// The generations sender records' ordinal lookups visited, the audiences own-sender lookups
    /// visited, and the audiences a member account's fresh generation was looked at in.
    #[must_use]
    pub const fn visited(&self) -> [u64; 3] {
        let counted = self.keys.counted;
        [counted.walked, counted.scanned, counted.restaled]
    }

    /// Opens `envelope`, sealed to the audience row `row` of `table` as `place`'s field.
    ///
    /// # Errors
    /// An envelope this device does not open.
    pub fn open(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.keys
            .open(audience, place, envelope, false)
            .map_err(|unopened| match unopened {
                Unopened::Unloaded => "loading".to_owned(),
                Unopened::Unheld(what) => format!("pending {what}"),
                Unopened::Forged => "forged".to_owned(),
            })
    }

    /// Opens `envelope` as a delivery while a session runs: a key still to be answered loads.
    ///
    /// # Errors
    /// An envelope this device does not open now.
    pub fn open_online(
        &mut self,
        audience: (&str, &str),
        place: (&str, &str),
        envelope: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.keys
            .open(audience, place, envelope, true)
            .map_err(|unopened| match unopened {
                Unopened::Unloaded => "loading".to_owned(),
                Unopened::Unheld(what) => format!("pending {what}"),
                Unopened::Forged => "forged".to_owned(),
            })
    }

    /// The answer of the audience row `row`'s log past what the keys hold: `entries`, verified
    /// past the tip alone.
    pub fn extend(&mut self, audience: (&str, &str), entries: Vec<KeyringEntry>) {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        if let Some(held) = self.keys.audiences.get_mut(&name) {
            for entry in entries {
                if held.ring.push(entry).is_err() {
                    break;
                }
            }
        }
        self.keys.verify_audience(&name);
    }

    /// The keys `store` keeps for the bench's partition, as an open loads them, their sealing
    /// stream the draw `drawn` this open hands them (docs/spec/sync/keys.yaml, Entropy).
    ///
    /// # Errors
    /// A store that could not be read, or a seed that is not a device key.
    pub fn reopen(
        seed: &[u8; 32],
        user: &str,
        store: &EmbeddedStore,
        drawn: [u8; 32],
    ) -> Result<Self, String> {
        let held = store
            .keyrings()
            .held("bench")
            .map_err(|error| error.to_string())?;
        let mut keys = Self::load(seed, user, held)?;
        keys.entropy = Entropy::new(drawn);
        Ok(keys)
    }

    /// Keeps in `store` what this turn verified or signed, as the end of a turn does.
    ///
    /// # Errors
    /// A store that could not keep it.
    pub fn keep(&mut self, store: &EmbeddedStore) -> Result<(), String> {
        self.keys.keep(store).map_err(|error| error.to_string())
    }

    /// The pending deletes, and account logs scanned for their users, the turns so far looked at.
    #[must_use]
    pub const fn pruned(&self) -> u64 {
        self.keys.counted.pruned
    }

    /// The owed memberships the turns so far looked at.
    #[must_use]
    pub const fn owing(&self) -> u64 {
        self.keys.counted.owing
    }

    /// The membership deletes the keys hold pending.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.keys.deleted.len()
    }

    /// The entries the keys would write to the store at the end of this turn.
    #[must_use]
    pub fn unkept(&self) -> usize {
        self.keys
            .unkept
            .logs
            .iter()
            .map(|(_, entries)| entries.len())
            .sum()
    }

    /// Adds `user`, whose account log the keys hold, to the audience row `row` of `table`: its
    /// `Add` signed and its one wrap.
    ///
    /// # Errors
    /// An audience or member the keys do not hold.
    pub fn add(
        &mut self,
        audience: (&str, &str),
        user: &str,
        root: [u8; 32],
        verified: bool,
    ) -> Result<(), String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys.users.insert(user.to_owned(), Some(vec![root]));
        self.keys.pin();
        let member = self
            .keys
            .member(user, verified)
            .ok_or("a member account held")?;
        let id = self
            .keys
            .audiences
            .get(&name)
            .and_then(|held| held.ring.log.as_ref())
            .and_then(Log::key)
            .map(|(id, _)| *id)
            .ok_or("an audience held")?;
        self.keys
            .join(
                &mut self.entropy,
                &name,
                (member, false),
                (&id, Vec::new()),
                None,
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Enrols `user`, whose account log the keys hold, as a sealer of the audience row `row` of
    /// `table`: its `Add` signed, wrapped nothing, and only once this account's log pins it
    /// (docs/spec/sync/keys.yaml, Sealer).
    ///
    /// # Errors
    /// An audience the keys do not hold, or a sealer this account never pinned.
    pub fn enrol(
        &mut self,
        audience: (&str, &str),
        user: &str,
        root: [u8; 32],
    ) -> Result<(), String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys.users.insert(user.to_owned(), Some(vec![root]));
        self.keys.pin();
        let member = self
            .keys
            .member(user, true)
            .ok_or("a sealer account this account pinned")?;
        let id = self
            .keys
            .audiences
            .get(&name)
            .and_then(|held| held.ring.log.as_ref())
            .and_then(Log::key)
            .map(|(id, _)| *id)
            .ok_or("an audience held")?;
        self.keys
            .join(
                &mut self.entropy,
                &name,
                (member, true),
                (&id, Vec::new()),
                None,
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Roots this user's account, as a turn does once `find` answered it has none.
    ///
    /// # Errors
    /// A root the keys could not sign.
    pub fn root(&mut self) -> Result<(), String> {
        self.keys.found = Some(Vec::new());
        let code = Code::fresh(&mut self.entropy);
        self.keys
            .root_account(&mut self.entropy, &code)
            .map_err(|error| error.to_string())
    }

    /// Roots this user's account under the recovery code `code`, as a turn does once its slot
    /// was filled with it.
    ///
    /// # Errors
    /// A root the keys could not sign.
    pub fn root_with(&mut self, code: [u8; seal::CODE]) -> Result<(), String> {
        self.keys.found = Some(Vec::new());
        self.keys
            .root_account(&mut self.entropy, &Code::new(code))
            .map_err(|error| error.to_string())
    }

    /// The answer of `find` for this user: the account roots its directory names.
    pub fn found(&mut self, roots: &[[u8; 32]]) -> bool {
        let value = Value::Array(
            roots
                .iter()
                .map(|root| Value::String(Hex::encode(root)))
                .collect(),
        );
        self.keys.took(vec![remote::KeyringAnswer::Read {
            key: "find".to_owned(),
            result: Ok(value),
        }])
    }

    /// The account root the keys pinned for `user`, if any.
    #[must_use]
    pub fn pinned(&self, user: &str) -> Option<[u8; 32]> {
        self.keys.pins.get(user).copied()
    }

    /// Whether the keys hold this user's account.
    #[must_use]
    pub const fn account(&self) -> bool {
        self.keys.account.is_some()
    }

    /// `user` owed to the audience row `row` of `table`, as a push after every one before it
    /// inserting its membership row `member` of `members` owes, or with `removed` as one deleting
    /// it.
    pub fn owe(&mut self, audience: (&str, &str), user: &str, member: (&str, &str), removed: bool) {
        let at = self.keys.length(audience.0, Some(audience.1.to_owned()));
        self.pushed = self.pushed.saturating_add(1);
        self.keys.owe(Owed {
            table: audience.0.to_owned(),
            row: audience.1.to_owned(),
            user: user.to_owned(),
            verified: false,
            removed,
            members: member.0.to_owned(),
            member: member.1.to_owned(),
            push: self.pushed,
            at,
            settled: false,
        });
    }

    /// The membership row `member` of `user` in the audience row `audience`, delivered live.
    pub fn deliver(&mut self, audience: (&str, &str), user: &str, member: &str) {
        self.keys.delivered(audience.0, audience.1, user, member);
    }

    /// Removes `user`, whose account log the keys hold, from the audience row `row` of `table`:
    /// its `Remove`, a fresh generation, and a wrap to each remaining member, as one removal a push
    /// after every one `owe` stood for owes, however many times it is signed again.
    ///
    /// # Errors
    /// A removal the keys could not sign.
    pub fn remove(&mut self, audience: (&str, &str), user: &str) -> Result<bool, String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let owed = Owed {
            table: name.0.clone(),
            row: name.1.clone(),
            user: user.to_owned(),
            verified: false,
            removed: true,
            members: String::new(),
            member: String::new(),
            push: u64::MAX,
            at: 0,
            settled: false,
        };
        self.keys
            .remove(&mut self.entropy, &name, owed, false)
            .map_err(|error| error.to_string())
    }

    /// Removes this account's device `device`: its `Remove` and a fresh account generation wrapped
    /// to every remaining member.
    ///
    /// # Errors
    /// A removal the keys could not sign.
    pub fn revoke(&mut self, device: &[u8; 32]) -> Result<bool, String> {
        self.keys
            .revoke(&mut self.entropy, device)
            .map_err(|error| error.to_string())
    }

    /// Appends the link this account owes, as a turn does (docs/spec/sync/keys.yaml, Linked).
    ///
    /// # Errors
    /// A link the keys could not sign.
    pub fn relink(&mut self) -> Result<bool, String> {
        self.keys
            .relink(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// Appends the `Labeled` a device an `Approved` added owes, as a turn does
    /// (docs/spec/sync/keys.yaml, Labeled, Approved).
    ///
    /// # Errors
    /// A label the keys could not seal.
    pub fn relabel(&mut self) -> Result<bool, String> {
        self.keys
            .relabel(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// The request `keys.state` shows, none while the device is unlocked.
    #[must_use]
    pub fn request(&self) -> Option<String> {
        match self.keys.status(true) {
            Read::Held(status) => status.request,
            Read::Unloaded | Read::Unheld | Read::Refused(_) => None,
        }
    }

    /// The link code this device shows, none while its account's log holds none it opens.
    #[must_use]
    pub fn shown(&self) -> Option<[u8; seal::CODE]> {
        self.keys.shown().map(|code| *code.bytes())
    }

    /// Re-keys each audience wrapped to an older generation of this account, as a turn does.
    ///
    /// # Errors
    /// A generation the keys could not sign.
    pub fn rotate(&mut self) -> Result<bool, String> {
        Ok(self.keys.rekey_stale(&mut self.entropy))
    }

    /// Appends a successor of each split audience, as a turn does (docs/spec/sync/keys.yaml,
    /// Succeeded).
    ///
    /// # Errors
    /// A successor the keys could not sign.
    pub fn reroot(&mut self) -> Result<bool, String> {
        self.keys
            .reroot(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// Re-appends, on each adopted successor, the entries held past its stated prefix, as a turn
    /// does (docs/spec/sync/keys.yaml, Reappended).
    ///
    /// # Errors
    /// An entry the keys could not sign.
    pub fn reappend(&mut self) -> Result<bool, String> {
        self.keys
            .reappend(&mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// The entries the keys re-appended on a successor, and those they dropped, by why: applied
    /// already, removed by the successor, signed for a non-member, a `Key` with nothing to rotate
    /// past, a void invite, a kind no successor takes.
    #[must_use]
    pub const fn reappended(&self) -> (u64, [u64; 6]) {
        (self.keys.counted.reappended, self.keys.counted.dropped)
    }

    /// Whether the log the keys seal to the audience row under names `account` a member, and
    /// whether it holds a removal no generation is keyed past yet.
    #[must_use]
    pub fn names(&self, audience: (&str, &str), account: &[u8; 32]) -> Option<(bool, bool)> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let audience = self.keys.audiences.get(&name)?;
        let (log, named) = (audience.ring.log.as_ref()?, audience.ring.name()?);
        Some((log.rooted(named, account).is_ok(), log.removing()))
    }

    /// The root of the log the keys seal to the audience row `row` under, and how many successors
    /// they adopted.
    #[must_use]
    pub fn sealing_root(&self, audience: (&str, &str)) -> (Option<[u8; 32]>, u64) {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        (
            self.keys.audiences.get(&name).and_then(Audience::root),
            self.keys.counted.succeeded,
        )
    }

    /// The memberships the keys owe.
    #[must_use]
    pub fn owed(&self) -> usize {
        self.keys.owed.len()
    }

    /// The memberships `store`'s queued pushes owe, as an open rebuilds them: each row of the
    /// membership table `table` whose `field` names a user and whose `audience` field names a row
    /// of the audience table `audiences`.
    pub fn queued(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        field: &str,
        audience: (&str, &str),
    ) {
        let readers = BTreeMap::from([(
            table.to_owned(),
            crate::sealer::Readers {
                field: field.to_owned(),
                audience: audience.0.to_owned(),
                table: audience.1.to_owned(),
                verified: false,
            },
        )]);
        crate::sealer::queued(&readers, store, &mut self.keys);
    }

    /// What the keys owe `store` now, appended as a turn does: each membership whose audience and
    /// member they hold.
    ///
    /// # Errors
    /// A membership the keys could not sign.
    pub fn advance(&mut self, store: &EmbeddedStore) -> Result<bool, String> {
        Ok(self.keys.add(store, &mut self.entropy))
    }

    /// One turn's advance over `store` as the core runs it: the account's root once `find`
    /// answered none, each membership owed, each stale audience re-keyed, all kept in `store`; a
    /// root waiting on its recovery code is answered a fresh one, as an empty slot is filled, and
    /// advanced again, as the turn the core owes then is.
    ///
    /// # Errors
    /// A store that could not keep them.
    pub fn turn(&mut self, store: &EmbeddedStore) -> Result<bool, String> {
        let moved = self
            .keys
            .advance(store, &mut self.entropy)
            .map_err(|error| error.to_string())?;
        let Some(root) = self.keys.recovering().copied() else {
            return Ok(moved);
        };
        let code = Code::fresh(&mut self.entropy);
        self.keys.recover(&root, &code);
        self.keys
            .advance(store, &mut self.entropy)
            .map_err(|error| error.to_string())
    }

    /// What the keys would write to the store at the end of this turn, taken.
    pub fn kept(&mut self) -> KeyringsHeld {
        std::mem::take(&mut self.keys.unkept)
    }

    /// The appends signed since this was last asked, as the driver carries them.
    pub fn appends(&mut self) -> Vec<remote::KeyringAppend> {
        self.keys.appends()
    }

    /// The reads the keys hold now, by the key each answer names.
    #[must_use]
    pub fn reads(&self) -> BTreeMap<String, remote::KeyringRead> {
        self.keys.reads()
    }

    /// Takes the deployment's answers as a keyring turn does, with no store to keep them in; the
    /// recipients an entries answer names inline on a `Key` answered after it as that `Key`'s
    /// recipients read, whole.
    pub fn answer(&mut self, answers: Vec<remote::KeyringAnswer>) -> bool {
        let mut answered = Vec::with_capacity(answers.len());
        for answer in answers {
            let read = match &answer {
                remote::KeyringAnswer::Read {
                    key,
                    result: Ok(value),
                } => key
                    .strip_prefix("entries:")
                    .map(|root| (root.to_owned(), value.clone())),
                _ => None,
            };
            answered.push(answer);
            let Some((root, Some(Value::Array(entries)))) =
                read.map(|(root, value)| (root, value.get("entries").cloned()))
            else {
                continue;
            };
            for entry in &entries {
                let (Some(Value::Array(recipients)), Some(bytes)) = (
                    entry.get("recipients"),
                    entry.get("bytes").and_then(bytes_of),
                ) else {
                    continue;
                };
                let mut input = Reader::new(bytes);
                let Ok(Entry {
                    body:
                        seal::layout::Body {
                            op: Op::Key { id, .. },
                            ..
                        },
                    ..
                }) = Entry::decode(&mut input)
                else {
                    continue;
                };
                let mut page = Object::with_capacity(2);
                page.insert("recipients", Value::Array(recipients.clone()));
                page.insert("done", Value::Boolean(true));
                answered.push(remote::KeyringAnswer::Read {
                    key: format!("recipients:{root}:{}", Hex::encode(&id)),
                    result: Ok(Value::Object(page)),
                });
            }
        }
        self.keys.took(answered)
    }

    /// `keys.unlock` of `text`: whether its act ended, or the code it was refused.
    ///
    /// # Errors
    /// The refusal's code and message.
    pub fn unlock(&mut self, text: &str) -> Result<bool, String> {
        Self::ended(self.keys.unlock(&mut self.entropy, text, true))
    }

    /// `keys.remove` of the device `device`, in hex: whether its act ended.
    ///
    /// # Errors
    /// The refusal's code and message.
    pub fn leave(&mut self, device: &str) -> Result<bool, String> {
        Self::ended(self.keys.leave(&mut self.entropy, device, true))
    }

    fn ended(moved: Moved) -> Result<bool, String> {
        match moved {
            Moved::Done | Moved::Linked(_) | Moved::Entered(_) => Ok(true),
            Moved::Waits => Ok(false),
            Moved::Refused(code, message) => Err(format!("{code}: {message}")),
        }
    }

    /// `keys.invite` of the audience row `audience` whose link `url` carries: its token once the
    /// log ordered the `Invite`, none while it waits.
    ///
    /// # Errors
    /// The refusal's code and message.
    pub fn invite(&mut self, audience: (&str, &str), url: &str) -> Result<Option<String>, String> {
        let name = Some((audience.0.to_owned(), audience.1.to_owned()));
        match self.keys.invite(&mut self.entropy, name, url, true) {
            Moved::Linked(linked) => Ok(Some(linked.token)),
            Moved::Done | Moved::Entered(_) | Moved::Waits => Ok(None),
            Moved::Refused(code, message) => Err(format!("{code}: {message}")),
        }
    }

    /// Hands each link a minted invite owes to `host`, the share a host implements.
    pub fn present(&mut self, host: &mut dyn Share) {
        self.keys.present(host);
    }

    /// The newest commit sequence a queued record may hold and still be pushed while a `Remove`
    /// this device owes is unordered, none while it owes none (docs/spec/sync/keys.yaml, Added).
    #[must_use]
    pub fn withheld(&self) -> Option<u64> {
        self.keys.withheld()
    }

    /// docs/spec/sync/peers.yaml, Room: each room the logs seat the device `device` in: the
    /// audience log's lengths the room order is fed from 0, and this device's own deletes.
    #[must_use]
    pub fn rooms(&self, device: &[u8; 32]) -> Vec<(usize, usize)> {
        self.keys
            .seated(device)
            .into_iter()
            .map(|seated| (seated.log.len(), seated.deleted.len()))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/keys.yaml, Approved
    #[must_use]
    pub fn approval(&self, device: &[u8; 32]) -> Option<Result<usize, (Digest, usize)>> {
        let own = (
            remote::link::room::Tables::new(),
            std::rc::Rc::new(|_: &str, _: &str, _: Option<&Value>| false)
                as remote::link::room::Rule,
        );
        match self.keys.account(device, own)? {
            crate::rooms::Approval::Approved(seated) => Some(Ok(seated.members.len())),
            crate::rooms::Approval::Awaited { root, length } => Some(Err((root, length))),
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: the era a room frame anchored at the tip of the audience
    /// row `row` of `table`'s newest verified log states, `(successions, removals)`.
    #[must_use]
    pub fn era(&self, (table, row): (&str, &str)) -> Option<(u32, u32)> {
        let held = self
            .keys
            .audiences
            .get(&(table.to_owned(), row.to_owned()))?;
        let (chain, _) = eras(held, held.ring.log.as_ref()?);
        chain.last().map(|(_, era)| (era.successions, era.removals))
    }

    /// A commit queued its push at the sequence `push`, as the core's commit tells the keys.
    pub fn bind(&mut self, push: u64) {
        self.keys.bind(push);
    }

    /// The devices restores found the store's keys held under, while their `Remove`s are owed
    /// (docs/spec/sync/keys.yaml, Slot).
    #[must_use]
    pub fn predecessors(&self) -> Vec<[u8; 32]> {
        self.keys.predecessors()
    }

    /// The newest commit sequence a restore's open found queued, which records past it wait on
    /// the predecessor's `Remove`.
    #[must_use]
    pub fn restored_at(&self) -> Option<u64> {
        self.keys.restored_at()
    }

    /// The open found the queue's newest commit sequence at `queued`, as the core's open does.
    pub fn restored(&mut self, queued: u64) {
        self.keys.restored(queued);
    }

    /// The other devices of this account a room's proof convicts, as the rooms hand them over each
    /// turn (docs/spec/sync/keys.yaml, Leave); whether they moved.
    pub fn convicted(&mut self, devices: &[[u8; 32]]) -> bool {
        self.keys.convict(devices.iter().copied().collect())
    }

    /// The keyless audiences an `Anchor{}` is owed in (docs/spec/sync/keys.yaml, Anchored).
    #[must_use]
    pub fn anchors(&self) -> usize {
        self.keys.anchors.len()
    }

    /// The heal a direct pin owes, as a turn signs it: whether it signed (docs/spec/sync/keys.yaml,
    /// Added).
    pub fn heal(&mut self) -> bool {
        self.keys.heal(&mut self.entropy)
    }

    /// The account root the keys pin for `user` and seal under, none while they pin none.
    #[must_use]
    pub fn account_of(&self, user: &str) -> Option<[u8; 32]> {
        self.keys.pins.get(user).copied()
    }

    /// The directory's answer for `user`: the account roots it names.
    pub fn directory(&mut self, user: &str, roots: &[[u8; 32]]) {
        self.keys
            .users
            .insert(user.to_owned(), Some(roots.to_vec()));
        self.keys.named.insert(user.to_owned());
        self.keys.pin();
    }

    /// The joins this device filed completed, the invites it shared before an open registered, and
    /// the removals and anchors it owes appended, as a turn does: whether any was signed.
    pub fn settle_owed(&mut self) -> bool {
        self.keys.prune();
        let unadded = self.keys.unadd(&mut self.entropy);
        let completed = self.keys.complete(&mut self.entropy);
        let registered = self.keys.register(&mut self.entropy);
        unadded | completed | registered | self.keys.reanchor()
    }

    /// The `via` an `Add` of the account `root` to the audience row `audience` would name, none
    /// while no pin of it fits there (docs/spec/sync/keys.yaml, Trusted, Added).
    #[must_use]
    pub fn fits(&self, audience: (&str, &str), root: &Digest) -> Option<Vec<Digest>> {
        let held = self
            .keys
            .audiences
            .get(&(audience.0.to_owned(), audience.1.to_owned()))?;
        let (log, named) = (held.ring.log.as_ref()?, held.ring.name()?);
        self.keys.fitting(log, named, root)
    }

    /// Whether this device trusts the audience row `audience`: seals to it.
    #[must_use]
    pub fn trusts(&self, audience: (&str, &str)) -> bool {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        let (Some(held), Some(own)) = (
            self.keys.audiences.get(&name),
            self.keys.account.as_ref().map(|account| account.root),
        ) else {
            return false;
        };
        held.ring.log.as_ref().is_some_and(|log| {
            self.keys
                .trusted(&name, log, &own, &|_, row| Some(row.to_owned()))
        })
    }

    /// A fresh generation of the audience row `audience` removing nobody, as a member account's
    /// newer generation owes one: its `Key` escrows every live invite.
    ///
    /// # Errors
    /// A generation the keys could not sign.
    pub fn rekey(&mut self, audience: (&str, &str)) -> Result<bool, String> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys
            .rekey(&mut self.entropy, &name, &[], Vec::new(), None)
            .map_err(|error| error.to_string())
    }

    /// The users `keys.state` lists as pending adds.
    #[must_use]
    pub fn unverified(&self) -> Vec<String> {
        match self.keys.status(true) {
            Read::Held(status) => status.unverified,
            Read::Unloaded | Read::Unheld | Read::Refused(_) => Vec::new(),
        }
    }

    /// `keys.state` as `(unlocked, link, recovery, fingerprint)`, none while it loads.
    #[must_use]
    pub fn state(&self) -> Option<Stated> {
        self.state_when(true).ok().flatten()
    }

    /// `keys.state` while the deployment is reachable (`answerable`) or not: none while it loads,
    /// and `EMBEDDED_UNHELD` where nothing can answer it.
    ///
    /// # Errors
    /// The refusal, whole: its code, refusal and words.
    pub fn state_when(&self, answerable: bool) -> Result<Option<Stated>, Failure> {
        match self.keys.status(answerable) {
            Read::Held(status) => Ok(Some((
                status.unlocked,
                status.link,
                status.recovery,
                status.fingerprint,
            ))),
            Read::Unloaded => Ok(None),
            Read::Unheld => Err(Failure::coded(
                "EMBEDDED_UNHELD",
                "the device's keys, which only the deployment answers",
            )),
            Read::Refused(failure) => Err(failure),
        }
    }

    /// The generations this device took as its account's newest.
    #[must_use]
    pub const fn adopted(&self) -> u64 {
        self.keys.counted.adopted
    }

    /// How many times what `_embedded/keys` reads moved: an answer, an append signed, a slot's
    /// answer or an act ending.
    #[must_use]
    pub const fn restatements(&self) -> u64 {
        self.keys.restatements()
    }

    /// What the recovery slot is asked: `mint`, `show`, `renew`, `forget` or `leave`.
    pub fn slot(&mut self) -> Option<&'static str> {
        self.keys.recovery_wanted().map(|wanted| match wanted {
            Wanted::Mint(_) => "mint",
            Wanted::Show(_) => "show",
            Wanted::Renew(_) => "renew",
            Wanted::Leave => "leave",
        })
    }

    /// The recovery slot answered `code` for the account root `root`.
    pub fn slotted(&mut self, root: &Digest, code: Option<[u8; seal::CODE]>) {
        let code = code.map(Code::new);
        if let Some(code) = &code {
            self.keys.recover(root, code);
        }
        self.keys.slotted(root, code.as_ref());
    }

    /// Both slots of a device that removed itself answered their `empty`.
    pub fn left(&mut self) {
        self.keys.left(Ok(()));
    }

    /// The audience row `row`'s log as the keys hold it, its verified prefix: each entry's bytes,
    /// in order. An entry a split left past the verified tip is not held
    /// (docs/spec/sync/keys.yaml, Held, Split).
    #[must_use]
    pub fn log(&self, audience: (&str, &str)) -> Vec<Vec<u8>> {
        let name = (audience.0.to_owned(), audience.1.to_owned());
        self.keys
            .audiences
            .get(&name)
            .map_or_else(Vec::new, |held| {
                let verified = held.ring.log.as_ref().map_or_default(Log::length);
                held.ring
                    .stored
                    .iter()
                    .take(usize::try_from(verified).unwrap_or(usize::MAX))
                    .map(|entry| entry.bytes.clone())
                    .collect()
            })
    }
}
