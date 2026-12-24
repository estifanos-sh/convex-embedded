//! docs/spec/sync/sealer.yaml, Asked

use super::{
    Asker, Audience, BTreeMap, BTreeSet, Digest, ENTRIES, FIND, Found, HANDLE, Hex, KEY_ID,
    KeyringUnsent, Keys, Log, Need, Object, PAGE, RECIPIENTS, RING, Ring, SENDERS, Signed,
    StorageError, Tended, Value, WRAP, Wrapped, Wraps, args, fixed, float, number, ordinal, read,
    refused, roots_of, text,
};
use remote::KeyringSource as Source;

/// docs/spec/sync/sealer.yaml, Asked
type Rung = Vec<(Digest, [u8; KEY_ID], Value)>;

/// docs/spec/sync/sealer.yaml, Asked
type Reads = BTreeMap<String, remote::KeyringRead>;

/// docs/spec/sync/sealer.yaml, Asked
#[derive(Default)]
pub(super) struct Handed {
    audiences: u64,
    users: u64,
    rings: u64,
    /// docs/spec/sync/sealer.yaml, Asked
    named: BTreeMap<Source, BTreeSet<Digest>>,
    by: BTreeMap<Digest, BTreeSet<Source>>,
}

impl Handed {
    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn names(&mut self, source: &Source, roots: BTreeSet<Digest>) -> BTreeSet<Digest> {
        let mut moved = self.named.remove(source).unwrap_or_default();
        for root in moved.difference(&roots) {
            if let Some(by) = self.by.get_mut(root) {
                by.remove(source);
                if by.is_empty() {
                    self.by.remove(root);
                }
            }
        }
        for root in roots.difference(&moved) {
            self.by.entry(*root).or_default().insert(source.clone());
        }
        moved.extend(&roots);
        if !roots.is_empty() {
            self.named.insert(source.clone(), roots);
        }
        moved
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn accounts(
        &self,
        roots: BTreeSet<Digest>,
        read: &mut dyn FnMut(&Digest, &Source) -> Reads,
    ) -> BTreeMap<Source, Reads> {
        roots
            .into_iter()
            .map(|root| {
                let source = self.by.get(&root).and_then(BTreeSet::last);
                let reads = source.map_or_default(|source| read(&root, source));
                (Source::Account(root), reads)
            })
            .collect()
    }
}

/// docs/spec/sync/keys.yaml, Held
fn wrapped(answers: &[remote::KeyringAnswer]) -> BTreeSet<Digest> {
    answers
        .iter()
        .filter_map(|answer| match answer {
            remote::KeyringAnswer::Read { key, .. } => key.strip_prefix("wrap:"),
            _ => None,
        })
        .filter_map(fixed::<32>)
        .collect()
}

/// docs/spec/sync/sealer.yaml, Asked
pub(super) fn entries(ring: Option<&Ring>, hex: &str, extra: &Object, reads: &mut Reads) {
    let from = ring.map_or_default(Ring::from);
    let ahead = ring.into_iter().flat_map(Ring::ahead);
    for (key, from) in std::iter::once((format!("entries:{hex}"), from))
        .chain(ahead.map(|from| (format!("page:{hex}:{from}"), from)))
    {
        let mut fields = extra.clone();
        fields.insert("root", text(hex));
        fields.insert("from", float(from));
        fields.insert("count", float(PAGE.unsigned_abs()));
        reads.insert(key, read(ENTRIES, fields));
    }
}

impl Keys {
    /// docs/spec/sync/sealer.yaml, Asked
    pub(crate) fn unhanded(&mut self) {
        self.handed = None;
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(crate) fn reads(&mut self) -> Option<remote::KeyringReads> {
        let owed = self.reads_owed();
        let whole = self.handed.is_none();
        let mut handed = self.handed.take().unwrap_or_default();
        let mut moved = Vec::new();
        if owed || whole {
            moved.push((Source::Own, self.own_reads()));
        }
        for name in self.audiences.since(handed.audiences) {
            let source = Source::Audience(name.0.clone(), name.1.clone());
            moved.push((source, self.audience_reads(name)));
        }
        for user in self.users.since(handed.users) {
            moved.push((Source::User(user.clone()), self.user_reads(user)));
        }
        let mut accounts: BTreeSet<Digest> = self.rings.since(handed.rings).copied().collect();
        handed.audiences = self.audiences.last();
        handed.users = self.users.last();
        handed.rings = self.rings.last();
        let mut sourced = BTreeMap::new();
        for (source, (reads, roots)) in moved {
            accounts.extend(handed.names(&source, roots));
            sourced.insert(source, reads);
        }
        sourced.extend(handed.accounts(accounts, &mut |root, source| {
            self.account_reads(root, source)
        }));
        self.handed = Some(handed);
        if whole {
            Some(remote::KeyringReads::Whole(sourced))
        } else {
            (!sourced.is_empty()).then_some(remote::KeyringReads::Moved(sourced))
        }
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn own_reads(&self) -> (Reads, BTreeSet<Digest>) {
        let mut reads = BTreeMap::new();
        let mut roots = BTreeSet::new();
        reads.insert("find".to_owned(), read(FIND, Object::new()));
        if self.unkeyed().is_some() || self.stale() {
            let device = Hex::encode(&self.device.key());
            match &*self.account {
                Some(account) => roots.extend([account.root]),
                None => roots.extend(self.found.iter().flatten()),
            }
            for root in &roots {
                let hex = Hex::encode(root);
                reads.insert(
                    format!("wrap:{hex}"),
                    read(
                        WRAP,
                        args(&[("root", text(&hex)), ("member", text(&device))]),
                    ),
                );
            }
        }
        roots.extend(self.account.as_ref().map(|account| account.root));
        self.asking_reads(&mut reads);
        self.act_reads(&mut reads);
        self.invite_reads(&mut reads);
        (reads, roots)
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn user_reads(&self, user: &str) -> (Reads, BTreeSet<Digest>) {
        let Some(roots) = self.users.get(user) else {
            return Default::default();
        };
        let reads = BTreeMap::from([(
            format!("user:{user}"),
            read(FIND, args(&[("user", text(user))])),
        )]);
        let pin = self.pins.get(user);
        let roots = roots.iter().flatten().copied();
        (
            reads,
            roots
                .filter(|root| pin.is_none_or(|pin| pin == root))
                .collect(),
        )
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn account_reads(&self, root: &Digest, source: &Source) -> Reads {
        let mut extra = Object::new();
        if let Source::Audience(table, row) = source {
            let audience = self.audiences.get(&(table.clone(), row.clone()));
            let through = audience
                .into_iter()
                .flat_map(|held| held.next.held().into_iter().chain([&held.audience]))
                .find(|each| each.ring.named.contains(root))
                .and_then(Audience::root);
            let Some(through) = through else {
                return Reads::new();
            };
            extra.insert("via", text(&Hex::encode(&through)));
            // docs/spec/sync/keys.yaml, Invited
            if let Some(token) = self.joining(&through) {
                extra.insert("token", text(token));
            }
        }
        let mut reads = Reads::new();
        entries(self.rings.get(root), &Hex::encode(root), &extra, &mut reads);
        reads
    }

    /// docs/spec/sync/sealer.yaml, Asked, Needed
    fn audience_reads(&self, name: &(String, String)) -> (Reads, BTreeSet<Digest>) {
        let (table, row) = name;
        let mut reads = BTreeMap::new();
        let Some(audience) = self.audiences.get(name).filter(|audience| {
            audience.asked()
                || audience
                    .root()
                    .is_some_and(|root| self.signing.contains_key(&root))
        }) else {
            return Default::default();
        };
        // docs/spec/sync/sealer.yaml, Asked
        let ringed = audience.ring.log.is_none()
            && (audience.ring.length() == 0 || audience.asked.is_some())
            && audience.root().is_none_or(|root| {
                !self.signing.contains_key(&root) && self.joining(&root).is_none()
            });
        if ringed {
            let mut name = Object::with_capacity(2);
            name.insert("table", text(table));
            name.insert("row", text(row));
            let mut ring = args(&[
                ("name", Value::Object(name)),
                (
                    "from",
                    float(audience.asked.unwrap_or_else(|| audience.ring.from())),
                ),
                ("count", float(PAGE.unsigned_abs())),
            ]);
            if let Some(account) = &*self.account {
                ring.insert("member", text(&Hex::encode(&account.root)));
            }
            reads.insert(format!("ring:{table}:{row}"), read(RING, ring));
        }
        self.read_audience(audience, true, ringed, &mut reads);
        if let Some(next) = audience.next.held() {
            self.read_audience(next, true, false, &mut reads);
        }
        let mut prior = audience.prior.as_deref();
        while let Some(each) = prior {
            self.read_audience(each, false, false, &mut reads);
            prior = each.prior.as_deref();
        }
        let named = [Some(&audience.audience), audience.next.held()]
            .into_iter()
            .flatten()
            .filter(|each| {
                each.root()
                    .is_some_and(|root| !self.signing.contains_key(&root))
            })
            .flat_map(|each| each.ring.named.iter().copied())
            .collect();
        (reads, named)
    }

    /// docs/spec/sync/sealer.yaml, Asked, Needed
    pub(super) fn seat_signed(&mut self, name: &(String, String)) {
        self.audiences.touch(name);
        self.seats.touch(name);
    }

    /// docs/spec/sync/sealer.yaml, Asked, Needed
    pub(super) fn unlocks(&mut self) {
        self.audiences.touch_all();
        for (name, held) in &*self.audiences {
            self.seats.touch(name);
            // docs/spec/sync/peers.yaml, Room
            for root in held.links().filter_map(Audience::root) {
                self.keeps.touch(&root);
            }
        }
        // docs/spec/sync/keys.yaml, Trusted
        let names: Vec<(String, String)> = self.audiences.keys().cloned().collect();
        for name in &names {
            self.index(name);
        }
    }

    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Hosted
    pub(crate) fn seats_since(
        &self,
        seen: Option<&crate::sealer::Seen>,
    ) -> BTreeSet<(String, String)> {
        let Some(seen) = seen else {
            return self.audiences.keys().cloned().collect();
        };
        let touched: BTreeSet<&(String, String)> = self
            .audiences
            .since(seen.audiences)
            .chain(self.seats.since(seen.seats))
            .collect();
        touched
            .iter()
            .filter_map(|name| self.aliases.get(*name))
            .flatten()
            .chain(touched.iter().copied())
            .cloned()
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(crate) const fn seen(&self, load: u64) -> crate::sealer::Seen {
        crate::sealer::Seen {
            load,
            keeps: self.keeps.last(),
            seats: self.seats.last(),
            audiences: self.audiences.last(),
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn kept_since(&self, seen: u64) -> Vec<Digest> {
        self.keeps.since(seen).copied().collect()
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn leaning(&mut self, account: &Digest) {
        self.counted.leaned += 1;
        for name in self.leans.get(account).into_iter().flatten() {
            self.counted.leaned += 1;
            self.seats.touch(name);
        }
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn unsettled(&mut self, account: &Digest) {
        if self.direct(account) {
            self.counted.leaned += 1;
        } else {
            self.leaning(account);
        }
    }

    /// docs/spec/sync/keys.yaml, Trusted
    pub(super) fn named_user(&mut self, user: &str) {
        if !self.users.contains_key(user) {
            self.users.insert(user.to_owned(), None);
        }
    }

    /// docs/spec/sync/keys.yaml, Appended, Trusted
    pub(super) fn pin_user(&mut self, user: &str, root: Digest) {
        self.pins.insert(user.to_owned(), root);
        self.users.touch(&user.to_owned());
        self.reseat_user(user);
        self.wake_user(user);
    }

    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Added
    fn reseat_user(&mut self, user: &str) {
        let roots: BTreeSet<Digest> = (self.users.get(user).into_iter().flatten().flatten())
            .chain(self.pins.get(user))
            .chain(self.logs.get(user).into_iter().flatten())
            .copied()
            .collect();
        for root in roots {
            self.seats_of(&root);
        }
    }

    /// docs/spec/sync/keys.yaml, Owed
    pub(super) fn wake_user(&mut self, user: &str) {
        self.owed.wake_user(user);
    }

    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Trusted
    pub(super) fn seats_of(&mut self, account: &Digest) {
        if self
            .account
            .as_ref()
            .is_some_and(|own| own.root == *account)
        {
            for name in self.audiences.keys() {
                self.seats.touch(name);
            }
            return;
        }
        self.counted.leaned += 1;
        for name in self.membership.get(account).into_iter().flatten() {
            self.counted.leaned += 1;
            self.seats.touch(name);
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn met(&mut self, table: &str, row: &str) -> bool {
        self.wake_row(table, row);
        let name = (table.to_owned(), row.to_owned());
        let met = !self.audiences.contains_key(&name);
        self.need(&name) || met
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(crate) fn seat(&mut self, table: &str, row: &str) {
        self.wake_row(table, row);
        let name = (table.to_owned(), row.to_owned());
        let settled = self.audiences.get(&name).filter(|held| {
            held.ring.log.is_some() && !held.unwrapped() && self.owed.about(&name).next().is_none()
        });
        let Some(kept) = settled.map(|held| held.need == Need::Kept) else {
            self.need(&name);
            return;
        };
        if kept && let Some(held) = self.audiences.get_mut(&name) {
            held.need = Need::Seated;
            self.seats.touch(&name);
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(super) fn need(&mut self, name: &(String, String)) -> bool {
        if self.audiences.get(name).is_some_and(Tended::asked) {
            return false;
        }
        self.audiences.hold(name, Tended::kept).need = Need::Asked(Asker::Act);
        self.seats.touch(name);
        true
    }

    /// docs/spec/sync/sealer.yaml, Needed; docs/spec/sync/keys.yaml, Hosted
    pub(super) fn need_opened(&mut self, name: &(String, String)) {
        if self.audiences.get(name).is_some_and(Tended::valued) {
            return;
        }
        self.need(name);
        if let Some(held) = self.audiences.get_mut(name) {
            held.need = match held.need {
                Need::Read(_) => Need::Read(Asker::Value),
                Need::Kept | Need::Seated | Need::Asked(_) => Need::Asked(Asker::Value),
            };
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(super) fn needed(&mut self, name: &(String, String)) -> Option<&Audience> {
        let held = self.audiences.contains_key(name);
        self.need(name);
        self.audiences
            .get(name)
            .filter(|_| held)
            .map(|seated| &seated.audience)
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(super) fn current(&self, name: &(String, String)) -> bool {
        self.audiences.get(name).is_some_and(Tended::read)
            || self
                .audiences
                .get(name)
                .and_then(|held| held.root())
                .is_some_and(|root| self.signing.contains_key(&root))
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(super) fn restarted(&mut self) {
        let answered: Vec<(String, String)> = self
            .audiences
            .iter()
            .filter(|(_, held)| {
                held.read()
                    || held.ring.stood()
                    || held.next.held().is_some_and(|next| next.ring.stood())
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in answered {
            let Some(held) = self.audiences.get_mut(&name) else {
                continue;
            };
            held.restart();
            held.ring.named(true, None);
            if let Some(next) = held.next.held_mut() {
                next.ring.named(true, None);
            }
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed
    pub(super) fn answered_in_session(&mut self, root: &Digest) -> bool {
        if let Some(name) = self.roots.get(root)
            && self
                .audiences
                .get(name)
                .is_some_and(|held| held.asked() && held.root() == Some(*root))
            && let Some(seated) = self.audiences.get_mut(name)
        {
            return seated.answer();
        }
        false
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn read_log(
        &self,
        audience: &Audience,
        hex: &str,
        ringed: bool,
        reads: &mut BTreeMap<String, remote::KeyringRead>,
    ) {
        // docs/spec/sync/keys.yaml, Invited
        let token = fixed::<32>(hex).and_then(|root| self.joining(&root));
        let named = |mut args: Object| {
            if let Some(token) = token {
                args.insert("token", text(token));
            }
            args
        };
        if !ringed {
            entries(Some(&audience.ring), hex, &named(Object::new()), reads);
            // docs/spec/sync/keys.yaml, Sender
            if let Some(asked) = audience.ring.past() {
                let fields = args(&[
                    ("root", text(hex)),
                    ("from", float(audience.ring.from())),
                    ("count", float(PAGE.unsigned_abs())),
                ]);
                let key = format!("past:{hex}:{}:{asked}", self.session);
                reads.insert(key, read(ENTRIES, named(fields)));
            }
        }
        if !ringed
            && let Some(account) = &*self.account
            && audience.unwrapped()
        {
            reads.insert(
                format!("wrap:{hex}"),
                read(
                    WRAP,
                    args(&[
                        ("root", text(hex)),
                        ("member", text(&Hex::encode(&account.root))),
                    ]),
                ),
            );
        }
        // docs/spec/sync/keys.yaml, Staged
        for (id, reading) in &audience.ring.reading {
            let key = Hex::encode(id);
            for after in reading.asks() {
                let after = after.map_or_default(|after| Hex::encode(&after));
                reads.insert(
                    format!("recipients:{hex}:{key}:{after}"),
                    read(
                        RECIPIENTS,
                        named(args(&[
                            ("root", text(hex)),
                            ("key", text(&key)),
                            ("after", Value::String(after)),
                            ("count", float(PAGE.unsigned_abs())),
                        ])),
                    ),
                );
            }
        }
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn read_audience(
        &self,
        audience: &Audience,
        whole: bool,
        ringed: bool,
        reads: &mut BTreeMap<String, remote::KeyringRead>,
    ) {
        let Some(root) = audience.root() else {
            return;
        };
        // docs/spec/sync/sealer.yaml, Asked
        if self.signing.contains_key(&root) {
            return;
        }
        let hex = Hex::encode(&root);
        if whole {
            self.read_log(audience, &hex, ringed, reads);
        }
        // docs/spec/sync/keys.yaml, Sender; docs/spec/sync/sealer.yaml, Asked
        for (at, handles) in &audience.missing {
            let Some((id, _)) = audience
                .ring
                .log
                .as_ref()
                .and_then(|log| log.generation(*at))
            else {
                continue;
            };
            let id = Hex::encode(id);
            for handle in handles {
                let prefix = Hex::encode(handle);
                let after = audience
                    .paged
                    .get(&(*at, *handle))
                    .map_or_else(|| prefix.clone(), |last| Hex::encode(last));
                reads.insert(
                    format!("senders:{hex}:{id}:{prefix}"),
                    read(
                        SENDERS,
                        args(&[
                            ("root", text(&hex)),
                            ("key", text(&id)),
                            ("after", Value::String(after)),
                            ("count", float(PAGE.unsigned_abs())),
                        ]),
                    ),
                );
            }
        }
    }

    pub(crate) fn appends(&mut self) -> Vec<remote::KeyringAppend> {
        std::mem::take(&mut self.appends)
    }

    /// docs/spec/sync/keys.yaml, Borne
    fn unborne(
        &self,
        store: &storage::Step<'_>,
        queue: &crate::sealer::queue::Queue,
        answers: &[remote::KeyringAnswer],
    ) -> Result<BTreeSet<Digest>, StorageError> {
        let mut unqueued = BTreeSet::new();
        for answer in answers {
            let remote::KeyringAnswer::Read { key, .. } = answer else {
                continue;
            };
            let Some(root) = key.strip_prefix("entries:").and_then(fixed::<32>) else {
                continue;
            };
            if let Some(carrier) = self.borne.get(&root)
                && !(super::roots::unfiled_row(store, &carrier.0, &carrier.1)?
                    && queue.holds(carrier))
            {
                unqueued.insert(root);
            }
        }
        Ok(unqueued)
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(crate) fn answered(
        &mut self,
        store: &storage::Step<'_>,
        queue: &crate::sealer::queue::Queue,
        answers: Vec<remote::KeyringAnswer>,
    ) -> Result<bool, StorageError> {
        let unqueued = self.unborne(store, queue, &answers)?;
        let moved = self.took(answers, &unqueued);
        self.untold |= moved;
        self.keep(store)?;
        Ok(moved)
    }

    /// docs/spec/sync/sealer.yaml, Turn; docs/spec/storage/end.md, Failed
    pub(crate) const fn told(&mut self) -> bool {
        std::mem::replace(&mut self.untold, false)
    }

    /// docs/spec/sync/keys.yaml, Ordered; docs/spec/sync/sealer.yaml, Asked
    fn asking_reads(&self, reads: &mut BTreeMap<String, remote::KeyringRead>) {
        for (root, _) in self
            .signing
            .iter()
            .filter(|(_, signing)| matches!(signing, Signed::Asked(_)))
        {
            let hex = Hex::encode(root);
            reads.insert(
                format!("entries:{hex}"),
                read(
                    ENTRIES,
                    args(&[
                        ("root", text(&hex)),
                        ("from", float(0)),
                        ("count", float(PAGE.unsigned_abs())),
                    ]),
                ),
            );
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered
    fn asked_read(
        &mut self,
        answer: &remote::KeyringAnswer,
        unqueued: &BTreeSet<Digest>,
    ) -> Option<(bool, bool)> {
        let remote::KeyringAnswer::Read { key, result } = answer else {
            return None;
        };
        let root = key.strip_prefix("entries:").and_then(fixed::<32>)?;
        match self.signing.get(&root)? {
            Signed::Asked(_) => {}
            Signed::Sent { rooted, .. } if rooted.name.audience().is_some() => {
                return Some((false, true));
            }
            Signed::Sent { .. } => return None,
        }
        let asked = self.asked(&root, result.as_ref(), unqueued.contains(&root));
        Some((asked, result.is_err() || self.signing.contains_key(&root)))
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn unring(
        &mut self,
        answers: Vec<remote::KeyringAnswer>,
    ) -> (Vec<remote::KeyringAnswer>, Rung) {
        let mut taken = Vec::with_capacity(answers.len());
        let mut senders = Vec::new();
        for answer in answers {
            let remote::KeyringAnswer::Read { key, result } = answer else {
                taken.push(answer);
                continue;
            };
            let Some(name) = key.strip_prefix("ring:") else {
                taken.push(remote::KeyringAnswer::Read { key, result });
                continue;
            };
            let part = |kind: &str, result| remote::KeyringAnswer::Read {
                key: kind.to_owned(),
                result,
            };
            let ring = match result {
                Ok(ring) => ring,
                Err(refusal) => {
                    taken.push(part(&format!("find:{name}"), Err(refusal)));
                    continue;
                }
            };
            let roots = ring
                .get("roots")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()));
            taken.push(part(&format!("find:{name}"), Ok(roots)));
            let Some(hex) = ring
                .get("roots")
                .and_then(Value::as_array)
                .and_then(<[Value]>::first)
                .and_then(Value::as_str)
            else {
                continue;
            };
            if let Some(entries) = ring.get("entries") {
                let short = entries
                    .get("entries")
                    .and_then(Value::as_array)
                    .is_some_and(|page| (page.len() as u64) < PAGE.unsigned_abs());
                let from = number(ring.get("from"));
                if let Some((table, row)) = name.split_once(':')
                    && let Some(tended) =
                        self.audiences.get_mut(&(table.to_owned(), row.to_owned()))
                {
                    tended.audience.asked = from.filter(|_| short);
                }
                taken.push(part(&format!("entries:{hex}"), Ok(entries.clone())));
            }
            let refusals = ring.get("refusals");
            let refused = |kind: &str| {
                refusals
                    .and_then(|refusals| refusals.get(kind))
                    .and_then(remote::KeyringRefusal::decode)
            };
            if let Some(refusal) = refused("wrap") {
                taken.push(part(&format!("wrap:{hex}"), Err(refusal)));
            }
            if let Some(refusal) = refused("recipients")
                && let Some(id) = refusals
                    .and_then(|refusals| refusals.get("key"))
                    .and_then(Value::as_str)
            {
                taken.push(part(&format!("recipients:{hex}:{id}:"), Err(refusal)));
            }
            if let Some(wrap) = ring.get("wrap") {
                taken.push(part(&format!("wrap:{hex}"), Ok(wrap.clone())));
            }
            if let Some(recipients) = ring.get("recipients")
                && let Some(id) = recipients.get("key").and_then(Value::as_str)
            {
                taken.push(part(
                    &format!("recipients:{hex}:{id}:"),
                    Ok(recipients.clone()),
                ));
            }
            if let Some(held) = ring.get("senders")
                && let (Some(root), Some(id), Some(records)) = (
                    fixed::<32>(hex),
                    held.get("key")
                        .and_then(Value::as_str)
                        .and_then(fixed::<KEY_ID>),
                    held.get("records"),
                )
            {
                senders.push((root, id, records.clone()));
            }
        }
        (taken, senders)
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn sendered(&mut self, senders: &Rung, name: Option<&(String, String)>) -> bool {
        let mut moved = false;
        for (root, id, records) in senders {
            if name.is_none_or(|name| self.roots.get(root) == Some(name)) {
                moved |= self.senders_answered(*root, *id, None, records);
            }
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Held
    fn verify_answered(&mut self, name: &(String, String), wrapped: &BTreeSet<Digest>) -> bool {
        let newest = |held: &Audience| held.ring.log.as_ref()?.key().map(|(id, _)| *id);
        let before = self
            .audiences
            .get(name)
            .and_then(|held| held.root().zip(newest(held)))
            .filter(|(root, _)| !wrapped.contains(root));
        let waits = self.verify_audience(name);
        if let Some((root, key)) = before
            && let Some(audience) = self.audience(&root)
            && newest(audience) != Some(key)
        {
            audience.wrap.ask(&key);
        }
        waits
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn took(
        &mut self,
        answers: Vec<remote::KeyringAnswer>,
        unqueued: &BTreeSet<Digest>,
    ) -> bool {
        let (answers, senders) = self.unring(answers);
        let (mut moved, mut answering) = (false, false);
        let concerns = self.concerns(&answers);
        let earlier: BTreeSet<Digest> = self
            .account_wraps
            .iter()
            .filter(|(_, wraps)| wraps.answered())
            .map(|(root, _)| *root)
            .collect();
        let wrapped = wrapped(&answers);
        for answer in answers {
            // docs/spec/sync/sealer.yaml, Asked
            answering |= match &answer {
                remote::KeyringAnswer::Read { key, result: Ok(_) } => !key.starts_with("page:"),
                remote::KeyringAnswer::Appended { result, .. } => result.is_ok(),
                _ => false,
            };
            if let Some((asked, taken)) = self.asked_read(&answer, unqueued) {
                moved |= asked;
                if taken {
                    continue;
                }
            }
            match answer {
                remote::KeyringAnswer::Read {
                    key,
                    result: Ok(value),
                } => moved |= self.read_answered(&key, &value),
                remote::KeyringAnswer::Appended { id, result } => {
                    // docs/spec/sync/keys.yaml, Ordered
                    if result.is_ok() {
                        self.woken();
                    }
                    moved |= self.append_answered(id, result.as_ref());
                }
                remote::KeyringAnswer::Unanswered { id } => moved |= self.unanswered(id),
                remote::KeyringAnswer::Restarted => self.restarted(),
                remote::KeyringAnswer::Read {
                    key,
                    result: Err(refusal),
                } => moved |= self.read_refused(&key, &refusal),
            }
        }
        moved |= self.sendered(&senders, None);
        // docs/spec/sync/keys.yaml, Ordered
        moved |= answering && (self.refile() | self.resent());
        if moved {
            let touched: Vec<Digest> = self.touched.iter().copied().collect();
            let keyed: Vec<(Digest, Option<[u8; KEY_ID]>)> = touched
                .iter()
                .map(|root| {
                    let key = self.holdings.accounts.get(root).and_then(Log::key);
                    (*root, key.map(|(id, _)| *id))
                })
                .collect();
            self.verify_accounts();
            for (root, before) in keyed {
                let after = self
                    .holdings
                    .accounts
                    .get(&root)
                    .and_then(Log::key)
                    .map(|(id, _)| *id);
                if after == before {
                    continue;
                }
                if before.is_some() {
                    self.rotated(&root);
                }
                if earlier.contains(&root)
                    && let Some(wraps) = self.account_wraps.get_mut(&root)
                {
                    wraps.ask(after.as_ref());
                }
            }
            self.settle();
            let mut audiences: BTreeSet<(String, String)> = BTreeSet::new();
            for root in touched {
                audiences.extend(self.waiting.remove(&root).into_iter().flatten());
                audiences.extend(self.roots.get(&root).cloned());
            }
            self.pin();
            if self.account.is_none() || self.stale() {
                let wraps = std::mem::take(&mut *self.account_wraps);
                // docs/spec/sync/keys.yaml, Held
                let adopted = self.adopt(&mut wraps.values().flat_map(Wraps::held));
                self.unkept.wraps.extend(adopted);
                *self.account_wraps = wraps;
                if self.unkeyed().is_none() {
                    audiences.extend(self.audiences.keys().cloned());
                }
            }
            for name in audiences {
                let waits = self.verify_answered(&name, &wrapped);
                self.sendered(&senders, Some(&name));
                let opened = self.open_audience(&name, waits);
                self.unkept.wraps.extend(opened);
            }
            self.settle();
            self.anchor();
            self.restate();
        }
        self.concerned(concerns);
        moved
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn settle(&mut self) {
        let (names, roots) = self.settles;
        let mut settled = Vec::new();
        let mut taken = Vec::new();
        for name in self.audiences.since(names) {
            let Some(audience) = self.audiences.get(name) else {
                continue;
            };
            let verified = audience.ring.log.as_ref().map_or_default(Log::length);
            // docs/spec/sync/keys.yaml, Ordered, Hosted
            if audience.ring.settles(verified, audience.ring.split())
                && audience
                    .ring
                    .root()
                    .is_none_or(|root| !self.signing.contains_key(&root))
            {
                taken.push((name.clone(), verified));
            }
        }
        for (name, verified) in taken {
            let ordered = self
                .audiences
                .get_mut(&name)
                .and_then(|audience| audience.ring.ordered.take());
            settled.extend(ordered.map(|ordered| (Some(name), None, ordered, verified)));
        }
        let mut taken = Vec::new();
        for root in self.rings.since(roots) {
            let verified = self.holdings.accounts.get(root).map_or_default(Log::length);
            if self
                .rings
                .get(root)
                .is_some_and(|ring| ring.settles(verified, !ring.active()))
            {
                taken.push((*root, verified));
            }
        }
        for (root, verified) in taken {
            let ordered = self
                .rings
                .get_mut(&root)
                .and_then(|ring| ring.ordered.take());
            settled.extend(ordered.map(|ordered| (None, Some(root), ordered, verified)));
        }
        self.settles = (self.audiences.last(), self.rings.last());
        for (name, account, ordered, verified) in settled {
            if verified < ordered.length {
                self.reowe(ordered.owed);
                continue;
            }
            for each in ordered.owed {
                if each.removed {
                    self.readd(&each, ordered.length);
                }
                self.pay(each);
            }
            let Some((key, holder, wrap)) = ordered.generation.rekeyed() else {
                continue;
            };
            if let Some(audience) = name.and_then(|name| self.audiences.get_mut(&name)) {
                let at = audience
                    .ring
                    .log
                    .as_ref()
                    .and_then(|log| ordinal(log, key.id()));
                if let Some(at) = at {
                    audience.opened.insert(at, (key, holder));
                    audience.wrap = Wrapped::Answered(Some(wrap.clone()));
                    self.unkept.wraps.push(wrap);
                }
            } else if let Some(root) = account {
                // docs/spec/sync/keys.yaml, Trusted
                if self.account.as_ref().is_some_and(|own| own.root != root) {
                    continue;
                }
                self.counted.adopted += 1;
                self.open_account(root, (key, holder));
                self.unkept.wraps.push(wrap);
            }
        }
    }

    /// docs/spec/sync/keys.yaml, Ordered
    pub(super) fn held_record(&mut self, unsent: &KeyringUnsent) -> Option<Vec<u8>> {
        let audience = self.audience(&unsent.root)?;
        let log = audience.ring.log.as_ref()?;
        let at = ordinal(log, &unsent.key)?;
        audience
            .records
            .get(&at)?
            .get(&fixed::<KEY_ID>(&unsent.sender)?)
            .cloned()
    }

    /// docs/spec/sync/keys.yaml, Held, Unlocked; docs/spec/sync/sealer.yaml, Asked
    pub(super) fn read_refused(&mut self, key: &str, refusal: &remote::KeyringRefusal) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "find" if rest.is_empty() => {
                *self.blind = Some(refused(refusal));
                self.found.get_or_insert_with(Vec::new);
                true
            }
            "find" => {
                let Some((table, row)) = rest.split_once(':') else {
                    return false;
                };
                let Some(audience) = self.audiences.get_mut(&(table.to_owned(), row.to_owned()))
                else {
                    return false;
                };
                audience.fail();
                true
            }
            "entries" | "past" | "wrap" | "senders" | "recipients" => {
                let Some(root) = fixed::<32>(rest.split(':').next().unwrap_or("")) else {
                    return false;
                };
                if self
                    .account
                    .as_ref()
                    .is_some_and(|account| account.root == root)
                    || self
                        .found
                        .as_ref()
                        .is_some_and(|found| found.contains(&root))
                {
                    self.account_wraps
                        .entry(root)
                        .or_insert(Wraps::Asked(Vec::new()))
                        .answer();
                    *self.blind = Some(refused(refusal));
                    return true;
                }
                // docs/spec/sync/keys.yaml, Appended; docs/spec/sync/peers.yaml, Room
                let read = kind == "entries" && self.answered_in_session(&root);
                let removed = kind == "entries"
                    && refusal
                        .removed
                        .as_ref()
                        .is_some_and(|removed| self.entries_answered(root, removed, true));
                let Some(audience) = self.audience(&root) else {
                    return removed || read;
                };
                audience.fail();
                if !audience.wrap.answered() {
                    audience.wrap = Wrapped::Answered(None);
                }
                true
            }
            "link" | "rescue" => {
                fixed::<32>(rest).is_some_and(|root| self.act_wrapped(&root, &Value::Null))
            }
            // docs/spec/sync/keys.yaml, Approved
            "published" => {
                fixed::<32>(rest).is_some_and(|name| self.act_published(&name, &Value::Null))
            }
            "escrow" => self.unescrowed(rest, refusal),
            _ => false,
        }
    }

    pub(super) fn read_answered(&mut self, key: &str, value: &Value) -> bool {
        let recovered = self.recovered(key);
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let own = match kind {
            "find" => rest.is_empty(),
            "entries" | "wrap" => fixed::<32>(rest).is_some_and(|root| {
                self.account
                    .as_ref()
                    .is_some_and(|account| account.root == root)
                    || self
                        .found
                        .as_ref()
                        .is_some_and(|found| found.contains(&root))
            }),
            _ => false,
        };
        // docs/spec/sync/keys.yaml, Held
        let seen = own && self.blind.take().is_some();
        self.read_taken(key, value) || recovered || seen
    }

    /// docs/spec/sync/sealer.yaml, Asked
    pub(super) fn recovered(&mut self, key: &str) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let audience = match kind {
            "find" => rest.split_once(':').and_then(|(table, row)| {
                self.audiences
                    .get_mut(&(table.to_owned(), row.to_owned()))
                    .map(|tended| &mut tended.audience)
            }),
            "entries" | "past" | "wrap" | "senders" | "recipients" => {
                let Some(root) = fixed::<32>(rest.split(':').next().unwrap_or("")) else {
                    return false;
                };
                self.audience(&root)
            }
            _ => None,
        };
        audience.is_some_and(|audience| std::mem::take(&mut audience.failed))
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn entries_taken(&mut self, root: Digest, value: &Value, standing: bool) -> bool {
        let mut moved = self.entries_answered(root, value, standing);
        moved |= self.reread(root, value);
        moved |= self.reproposed(root, value);
        while let Some(page) = match self.audience(&root) {
            Some(audience) => audience.ring.held(),
            None => self.rings.get_mut(&root).and_then(Ring::held),
        } {
            moved |= self.entries_answered(root, &page, false);
            moved |= self.reread(root, &page);
            moved |= self.reproposed(root, &page);
        }
        moved
    }

    /// docs/spec/sync/sealer.yaml, Asked
    fn page_answered(&mut self, rest: &str, value: &Value) -> bool {
        let Some((root, from)) = rest
            .split_once(':')
            .and_then(|(root, from)| Some((fixed::<32>(root)?, from.parse::<u64>().ok()?)))
        else {
            return false;
        };
        let tip = match self.audience(&root) {
            Some(audience) => audience.ring.hold(from, value),
            None => self
                .rings
                .get_mut(&root)
                .is_some_and(|ring| ring.hold(from, value)),
        };
        tip && self.entries_taken(root, value, false)
    }

    /// docs/spec/sync/keys.yaml, Sender
    fn past_answered(&mut self, rest: &str, value: &Value) -> bool {
        let mut parts = rest.split(':');
        let (Some(root), Some(session), Some(read)) = (
            parts.next().and_then(fixed::<32>),
            parts.next().and_then(|session| session.parse::<u64>().ok()),
            parts.next().and_then(|read| read.parse::<u64>().ok()),
        ) else {
            return false;
        };
        let moved = self.entries_taken(root, value, false);
        // docs/spec/sync/keys.yaml, Sender
        let length = number(value.get("length")).filter(|_| session == self.session);
        let answered = length.is_some_and(|length| {
            self.audience(&root)
                .and_then(|audience| audience.ring.unordered())
                .is_some_and(|unordered| unordered.answered(read, length))
        });
        moved || answered
    }

    pub(super) fn read_taken(&mut self, key: &str, value: &Value) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "find" if rest.is_empty() => {
                let roots = roots_of(value);
                let moved = self.found.as_ref() != Some(&roots);
                if moved {
                    *self.unrooted = None;
                }
                *self.found = Some(roots);
                moved
            }
            "find" => {
                let Some((table, row)) = rest.split_once(':') else {
                    return false;
                };
                let Some(audience) = self.audiences.get_mut(&(table.to_owned(), row.to_owned()))
                else {
                    return false;
                };
                let found = match roots_of(value).first() {
                    Some(root) => Found::Rooted(*root),
                    None if audience.found == Found::Refused => Found::Refused,
                    None => Found::Unrooted,
                };
                let changed = audience.found != found;
                audience.found = found;
                // docs/spec/sync/sealer.yaml, Needed
                let moved = matches!(found, Found::Unrooted | Found::Refused)
                    && audience.ring.log.is_none()
                    && audience.answer()
                    || changed;
                if found == Found::Unrooted {
                    self.unrooted_rows
                        .insert((table.to_owned(), row.to_owned()));
                }
                if let Found::Rooted(root) = found {
                    self.roots.insert(root, (table.to_owned(), row.to_owned()));
                }
                moved
            }
            "user" => {
                let roots = roots_of(value);
                let moved = self.users.get(rest).and_then(Option::as_ref) != Some(&roots);
                if moved {
                    self.users.insert(rest.to_owned(), Some(roots));
                    self.reseat_user(rest);
                    self.named.insert(rest.to_owned());
                }
                moved
            }
            "entries" => {
                fixed::<32>(rest).is_some_and(|root| self.entries_taken(root, value, true))
            }
            "page" => self.page_answered(rest, value),
            "past" => self.past_answered(rest, value),
            "escrow" => self.escrowed(rest, value),
            "recipients" => {
                let mut parts = rest.split(':');
                match (
                    parts.next().and_then(fixed::<32>),
                    parts.next().and_then(fixed::<KEY_ID>),
                ) {
                    (Some(root), Some(id)) => {
                        let cursor = parts.next().map_or(super::paged::Cursor::Whole, |after| {
                            super::paged::Cursor::After(fixed::<32>(after))
                        });
                        self.recipients_answered(root, (&id, cursor), value)
                    }
                    _ => false,
                }
            }
            "wrap" => fixed::<32>(rest).is_some_and(|root| self.wrap_answered(root, value)),
            "link" | "rescue" => {
                fixed::<32>(rest).is_some_and(|root| self.act_wrapped(&root, value))
            }
            "published" => fixed::<32>(rest).is_some_and(|name| self.act_published(&name, value)),
            "senders" => {
                let mut parts = rest.split(':');
                match (
                    parts.next().and_then(fixed::<32>),
                    parts.next().and_then(fixed::<KEY_ID>),
                    parts.next().and_then(fixed::<HANDLE>),
                ) {
                    (Some(root), Some(id), Some(handle)) => {
                        self.senders_answered(root, id, Some(handle), value)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }
}
