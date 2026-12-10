//! What the keyring reads ask, and how each is settled.

use super::{
    Account, Asked, Audience, BTreeMap, BTreeSet, Digest, ENTRIES, EmbeddedStore, FIND, Found,
    HANDLE, Hex, KEY_ID, KeyringUnsent, Keys, Log, Object, PAGE, RECIPIENTS, Ring, SENDERS,
    StorageError, Value, WRAP, Wraps, args, fixed, float, ordinal, read, refused, roots_of, text,
};

impl Keys {
    /// The reads this device holds: its own account roots, each audience's root, entries, its
    /// wrap and the sender records a value waits on, each member account's log through the
    /// audience naming it, and each user's directory row a membership waits on.
    pub(crate) fn reads(&self) -> BTreeMap<String, remote::KeyringRead> {
        let mut reads = BTreeMap::new();
        reads.insert("find".to_owned(), read(FIND, Object::new()));
        if self.unkeyed().is_some() || self.stale() {
            let device = Hex::encode(&self.device.key());
            let roots = match &self.account {
                Some(account) => vec![account.root],
                None => self.found.clone().unwrap_or_default(),
            };
            for root in roots {
                let hex = Hex::encode(&root);
                let held = self.rings.get(&root).map_or_default(Ring::from);
                reads.insert(
                    format!("entries:{hex}"),
                    read(
                        ENTRIES,
                        args(&[
                            ("root", text(&hex)),
                            ("from", float(held)),
                            ("count", float(PAGE.unsigned_abs())),
                        ]),
                    ),
                );
                reads.insert(
                    format!("wrap:{hex}"),
                    read(
                        WRAP,
                        args(&[("root", text(&hex)), ("member", text(&device))]),
                    ),
                );
            }
        }
        if let Some(account) = &self.account {
            let root = Hex::encode(&account.root);
            let held = self.rings.get(&account.root).map_or_default(Ring::from);
            reads.insert(
                format!("entries:{root}"),
                read(
                    ENTRIES,
                    args(&[
                        ("root", text(&root)),
                        ("from", float(held)),
                        ("count", float(PAGE.unsigned_abs())),
                    ]),
                ),
            );
        }
        for ((table, row), audience) in &self.audiences {
            if audience.root().is_none() {
                let mut name = Object::with_capacity(2);
                name.insert("table", text(table));
                name.insert("row", text(row));
                reads.insert(
                    format!("find:{table}:{row}"),
                    read(FIND, args(&[("name", Value::Object(name))])),
                );
                continue;
            }
            self.read_audience(audience, true, &mut reads);
            if let Some(next) = &audience.next {
                self.read_audience(next, true, &mut reads);
            }
            let mut prior = audience.prior.as_deref();
            while let Some(each) = prior {
                self.read_audience(each, false, &mut reads);
                prior = each.prior.as_deref();
            }
        }
        for (user, roots) in &self.users {
            let mut name = Object::with_capacity(1);
            name.insert("user", text(user));
            reads.insert(
                format!("user:{user}"),
                read(FIND, args(&[("user", text(user))])),
            );
            for root in roots.iter().flatten() {
                if self.pins.get(user).is_some_and(|pin| pin != root) {
                    continue;
                }
                let account = Hex::encode(root);
                let held = self.rings.get(root).map_or_default(Ring::from);
                reads.insert(
                    format!("entries:{account}"),
                    read(
                        ENTRIES,
                        args(&[
                            ("root", text(&account)),
                            ("from", float(held)),
                            ("count", float(PAGE.unsigned_abs())),
                        ]),
                    ),
                );
            }
        }
        self.act_reads(&mut reads);
        self.invite_reads(&mut reads);
        reads
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn met(&mut self, table: &str, row: &str) -> bool {
        let name = (table.to_owned(), row.to_owned());
        if self.audiences.contains_key(&name) {
            return false;
        }
        self.audiences.insert(name, Audience::new());
        true
    }

    /// An audience log's entries, this account's wrap of it and its members' account logs.
    pub(super) fn read_log(
        &self,
        audience: &Audience,
        hex: &str,
        reads: &mut BTreeMap<String, remote::KeyringRead>,
    ) {
        // docs/spec/sync/keys.yaml, Invited: a joiner no member yet reads the audience's log, and
        // each member's account log through it, by its invite's token.
        let token = fixed::<32>(hex).and_then(|root| self.joining(&root));
        let named = |mut args: Object| {
            if let Some(token) = token {
                args.insert("token", text(token));
            }
            args
        };
        reads.insert(
            format!("entries:{hex}"),
            read(
                ENTRIES,
                named(args(&[
                    ("root", text(hex)),
                    ("from", float(audience.ring.from())),
                    ("count", float(PAGE.unsigned_abs())),
                ])),
            ),
        );
        if let Some(account) = &self.account {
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
        // docs/spec/sync/keys.yaml, Staged: each `Key` held without its recipients reads them from
        // the last member read, so a page filed is read once.
        for (id, (_, rows)) in &audience.ring.reading {
            let key = Hex::encode(id);
            let after = rows.last().map(|row| Hex::encode(&row.member));
            reads.insert(
                format!("recipients:{hex}:{key}"),
                read(
                    RECIPIENTS,
                    named(args(&[
                        ("root", text(hex)),
                        ("key", text(&key)),
                        ("after", Value::String(after.unwrap_or_default())),
                        ("count", float(PAGE.unsigned_abs())),
                    ])),
                ),
            );
        }
        for member in &audience.ring.named {
            let held = self.rings.get(member).map_or_default(Ring::from);
            let account = Hex::encode(member);
            reads.insert(
                format!("entries:{account}"),
                read(
                    ENTRIES,
                    named(args(&[
                        ("root", text(&account)),
                        ("from", float(held)),
                        ("count", float(PAGE.unsigned_abs())),
                        ("via", text(hex)),
                    ])),
                ),
            );
        }
    }

    /// The reads of one audience log `audience`: with `whole`, its entries, this account's wrap and
    /// its members' account logs; always the sender records a value waits on.
    pub(super) fn read_audience(
        &self,
        audience: &Audience,
        whole: bool,
        reads: &mut BTreeMap<String, remote::KeyringRead>,
    ) {
        let Some(root) = audience.root() else {
            return;
        };
        let hex = Hex::encode(&root);
        if whole {
            self.read_log(audience, &hex, reads);
        }
        // docs/spec/sync/keys.yaml, Sender: a handle's read pages the records its handle
        // prefixes, in id order from the prefix, past each whole page of them, so a record filed
        // after the last one held under a lower id is read all the same.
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

    /// Takes the deployment's answers: each verified before the store keeps it.
    pub(crate) fn answered(
        &mut self,
        store: &EmbeddedStore,
        answers: Vec<remote::KeyringAnswer>,
    ) -> Result<bool, StorageError> {
        let moved = self.took(answers);
        self.keep(store)?;
        Ok(moved)
    }

    /// Takes the deployment's answers, each verified before it moves a log.
    pub(super) fn took(&mut self, answers: Vec<remote::KeyringAnswer>) -> bool {
        let mut moved = false;
        let mut answering = false;
        let earlier: BTreeSet<Digest> = self
            .account_wraps
            .iter()
            .filter(|(_, wraps)| wraps.answered())
            .map(|(root, _)| *root)
            .collect();
        for answer in answers {
            answering |= matches!(
                &answer,
                remote::KeyringAnswer::Read { result: Ok(_), .. }
                    | remote::KeyringAnswer::Appended { result: Ok(_), .. }
            );
            match answer {
                remote::KeyringAnswer::Read {
                    key,
                    result: Ok(value),
                } => moved |= self.read_answered(&key, &value),
                remote::KeyringAnswer::Appended { id, result } => {
                    moved |= self.append_answered(id, result.as_ref());
                }
                remote::KeyringAnswer::Read {
                    key,
                    result: Err(refusal),
                } => moved |= self.read_refused(&key, &refusal),
            }
        }
        // docs/spec/sync/keys.yaml, Ordered: a sender record an append errored on is sent again
        // with the next answer the deployment gives, never in a loop of its own.
        if answering {
            for unsent in std::mem::take(&mut self.resending) {
                let bytes = self.held_record(&unsent);
                match bytes {
                    Some(bytes) => self.send(&unsent, bytes),
                    None => self.unkept.sent.push(unsent),
                }
            }
        }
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
            if self
                .account
                .as_ref()
                .is_none_or(|account| account.opened.is_none())
                || self.stale()
            {
                let wraps = std::mem::take(&mut self.account_wraps);
                self.adopt(&mut wraps.values().flat_map(Wraps::held));
                self.account_wraps = wraps;
                if self.unkeyed().is_none() {
                    audiences.extend(self.audiences.keys().cloned());
                }
            }
            for name in audiences {
                self.verify_audience(&name);
                self.open_audience(&name);
            }
            self.settle();
            self.anchor();
            self.restate();
        }
        moved
    }

    /// docs/spec/sync/keys.yaml, Ordered: each log's ordered entries of this device's, once the
    /// log verifies them: the memberships they carry paid and the generation they open taken at its
    /// verified ordinal; dropped and owed again once the log refuses them or splits.
    pub(super) fn settle(&mut self) {
        let mut settled = Vec::new();
        for (name, audience) in &mut self.audiences {
            let verified = audience.ring.log.as_ref().map_or_default(Log::length);
            let Some(ordered) = audience.ring.ordered.as_ref() else {
                continue;
            };
            if verified >= ordered.length
                || audience.ring.split
                || audience.ring.length() < ordered.length
            {
                let ordered = audience.ring.ordered.take();
                settled
                    .extend(ordered.map(|ordered| (Some(name.clone()), None, ordered, verified)));
            }
        }
        for (root, ring) in &mut self.rings {
            let verified = self.holdings.accounts.get(root).map_or_default(Log::length);
            let Some(ordered) = ring.ordered.as_ref() else {
                continue;
            };
            if verified >= ordered.length || ring.split || ring.length() < ordered.length {
                let ordered = ring.ordered.take();
                settled.extend(ordered.map(|ordered| (None, Some(*root), ordered, verified)));
            }
        }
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
            let Some((key, holder, wrap)) = ordered.rekeyed else {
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
                    audience.wrap = Asked::Answered(Some(wrap.clone()));
                    self.unkept.wraps.push(wrap);
                }
            } else if let Some(root) = account {
                let own = self.account.get_or_insert(Account {
                    root,
                    opened: None,
                    older: BTreeMap::new(),
                });
                if own.root == root {
                    self.counted.adopted += 1;
                    let public = *holder.public();
                    if let Some(before) = own.opened.replace((key, holder))
                        && *before.1.public() != public
                    {
                        own.older.insert(*before.1.public(), before);
                    }
                    self.unkept.wraps.push(wrap);
                }
            }
        }
    }

    /// The bytes of this device's own sender record `unsent` the keys hold.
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

    /// docs/spec/sync/keys.yaml, Held: a read the deployment refused ends the wait on it, so what
    /// it held back refuses rather than loading: an audience's `EMBEDDED_UNHELD`, this device's
    /// own account's with that refusal (docs/spec/sync/keys.yaml, Unlocked).
    pub(super) fn read_refused(&mut self, key: &str, refusal: &remote::KeyringRefusal) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "find" if rest.is_empty() => {
                self.blind = Some(refused(refusal));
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
                audience.failed = true;
                true
            }
            "entries" | "wrap" | "senders" | "recipients" => {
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
                    self.blind = Some(refused(refusal));
                    return true;
                }
                // docs/spec/sync/keys.yaml, Appended: a read refused for this account's `Remove`
                // carries the log through it, verified as an answer is, so the room it seated
                // leaves (docs/spec/sync/peers.yaml, Room).
                let removed = kind == "entries"
                    && refusal
                        .removed
                        .as_ref()
                        .is_some_and(|removed| self.entries_answered(root, removed));
                let Some(audience) = self.audience(&root) else {
                    return removed;
                };
                audience.failed = true;
                if !audience.wrap.answered() {
                    audience.wrap = Asked::Answered(None);
                }
                true
            }
            "link" | "rescue" => {
                fixed::<32>(rest).is_some_and(|root| self.act_wrapped(&root, &Value::Null))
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
        // docs/spec/sync/keys.yaml, Held: an answer of this device's own account ends a refused
        // read of it.
        let seen = own && self.blind.take().is_some();
        self.read_taken(key, value) || recovered || seen
    }

    /// Whether `key` read a keyring a refused read had failed: its answer is the event that ends
    /// the refusal, so what waited on it is delivered again.
    pub(super) fn recovered(&mut self, key: &str) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        let audience = match kind {
            "find" => rest.split_once(':').and_then(|(table, row)| {
                self.audiences.get_mut(&(table.to_owned(), row.to_owned()))
            }),
            "entries" | "wrap" | "senders" | "recipients" => {
                let Some(root) = fixed::<32>(rest.split(':').next().unwrap_or("")) else {
                    return false;
                };
                self.audience(&root)
            }
            _ => None,
        };
        audience.is_some_and(|audience| std::mem::take(&mut audience.failed))
    }

    pub(super) fn read_taken(&mut self, key: &str, value: &Value) -> bool {
        let (kind, rest) = key.split_once(':').unwrap_or((key, ""));
        match kind {
            "find" if rest.is_empty() => {
                let roots = roots_of(value);
                let moved = self.found.as_ref() != Some(&roots);
                if moved {
                    self.unrooted = None;
                }
                self.found = Some(roots);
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
                let found = roots_of(value)
                    .first()
                    .copied()
                    .map_or(Found::Unrooted, Found::Rooted);
                let moved = audience.found != found;
                audience.refused &= !moved;
                audience.found = found;
                if let Found::Rooted(root) = found {
                    self.roots.insert(root, (table.to_owned(), row.to_owned()));
                }
                moved
            }
            "user" => {
                let roots = roots_of(value);
                let entry = self.users.entry(rest.to_owned()).or_insert(None);
                let moved = entry.as_ref() != Some(&roots);
                *entry = Some(roots);
                if moved {
                    self.named.insert(rest.to_owned());
                }
                moved
            }
            "entries" => fixed::<32>(rest).is_some_and(|root| self.entries_answered(root, value)),
            "escrow" => self.escrowed(rest, value),
            "recipients" => {
                let mut parts = rest.split(':');
                match (
                    parts.next().and_then(fixed::<32>),
                    parts.next().and_then(fixed::<KEY_ID>),
                ) {
                    (Some(root), Some(id)) => self.recipients_answered(root, &id, value),
                    _ => false,
                }
            }
            "wrap" => fixed::<32>(rest).is_some_and(|root| self.wrap_answered(root, value)),
            "link" | "rescue" => {
                fixed::<32>(rest).is_some_and(|root| self.act_wrapped(&root, value))
            }
            "senders" => {
                let mut parts = rest.split(':');
                match (
                    parts.next().and_then(fixed::<32>),
                    parts.next().and_then(fixed::<KEY_ID>),
                    parts.next().and_then(fixed::<HANDLE>),
                ) {
                    (Some(root), Some(id), Some(handle)) => {
                        self.senders_answered(root, id, handle, value)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }
}
