//! docs/spec/storage/outbox.md, Seals

/// docs/spec/storage/outbox.md, Seals
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seals {
    /// docs/spec/sync/keys.yaml, Borne, Sender
    pub entries: Vec<SealEntry>,
    /// docs/spec/fields/sealed.yaml, Call
    pub secrets: Vec<Secret>,
    /// docs/spec/storage/outbox.md, Seals
    pub owed: Vec<crate::KeyringOwed>,
}

/// docs/spec/sync/keys.yaml, Borne, Sender
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealEntry {
    pub root: [u8; 32],
    pub bytes: Vec<u8>,
}

/// docs/spec/storage/outbox.md, Seals
#[derive(Clone, PartialEq, Eq)]
pub struct Secret {
    pub root: [u8; 32],
    pub key: [u8; 16],
    /// docs/spec/storage/outbox.md, Seals
    pub wrapped: Vec<u8>,
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secret")
            .field("root", &self.root)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl Seals {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.secrets.is_empty() && self.owed.is_empty()
    }

    pub(crate) fn write(&self, out: &mut value::Writer) {
        out.count(self.entries.len());
        for entry in &self.entries {
            out.raw(&entry.root);
            out.bytes(&entry.bytes);
        }
        out.count(self.secrets.len());
        for secret in &self.secrets {
            out.raw(&secret.root);
            out.raw(&secret.key);
            out.bytes(&secret.wrapped);
        }
        out.count(self.owed.len());
        for owed in &self.owed {
            out.str(&owed.table);
            out.str(&owed.row);
            out.str(&owed.user);
            out.bool(owed.verified);
            out.str(&owed.members);
            out.str(&owed.member);
            out.u64(owed.at);
        }
    }

    pub(crate) fn read(input: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let count = input.count()?;
        let mut entries = Vec::with_capacity(count.min(input.rest().len()));
        for _ in 0..count {
            entries.push(SealEntry {
                root: input.array()?,
                bytes: input.bytes()?,
            });
        }
        let count = input.count()?;
        let mut secrets = Vec::with_capacity(count.min(input.rest().len()));
        for _ in 0..count {
            secrets.push(Secret {
                root: input.array()?,
                key: input.array()?,
                wrapped: input.bytes()?,
            });
        }
        let count = input.count()?;
        let mut owed = Vec::with_capacity(count.min(input.rest().len()));
        for _ in 0..count {
            owed.push(crate::KeyringOwed {
                table: input.str()?,
                row: input.str()?,
                user: input.str()?,
                verified: input.bool()?,
                removed: true,
                members: input.str()?,
                member: input.str()?,
                at: input.u64()?,
                push: 0,
                settled: false,
            });
        }
        Ok(Self {
            entries,
            secrets,
            owed,
        })
    }
}
