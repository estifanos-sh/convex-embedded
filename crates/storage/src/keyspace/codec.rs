//! docs/spec/storage/layout.md, Keys, Tables

#![allow(
    dead_code,
    unused_macros,
    unused_imports,
    reason = "docs/spec/storage/layout.md, Tables"
)]

use std::borrow::Cow;
use std::ops::ControlFlow;

use value::{DocId, MutationId, QueryKey, RowKey, TableId, Version};

use super::Keys;
use super::key::{Fields, Key};
use super::table::Table;
use crate::error::StorageError;

const MINTED: u8 = 0;
const HOSTED: u8 = 1;

pub(crate) type Each<'v, R> = dyn FnMut(R, &[u8]) -> Result<ControlFlow<()>, StorageError> + 'v;

pub(crate) trait Field<'k>: Sized {
    fn put(&self, key: Key) -> Key;
    fn take(fields: &mut Fields<'k>) -> Option<Self>;
}

pub(crate) trait Record: Sized {
    fn encode(&self, out: &mut Vec<u8>);
    fn decode(bytes: &[u8]) -> Result<Self, StorageError>;
}

impl Record for () {
    fn encode(&self, _: &mut Vec<u8>) {}

    fn decode(_: &[u8]) -> Result<Self, StorageError> {
        Ok(())
    }
}

pub(crate) trait Space {
    const TABLE: Table;
    type Key<'k>: Field<'k>;
    type Record: Record;
}

macro_rules! space {
    ($name:ident = $table:expr, $key:ty => $record:ty) => {
        pub(crate) struct $name;

        impl $crate::keyspace::codec::Space for $name {
            const TABLE: $crate::keyspace::table::Table = $table;
            type Key<'k> = $key;
            type Record = $record;
        }
    };
}
pub(crate) use space;

impl Field<'_> for u32 {
    fn put(&self, key: Key) -> Key {
        key.ordinal(u64::from(*self))
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        Self::try_from(fields.ordinal().ok()?).ok()
    }
}

impl Field<'_> for u64 {
    fn put(&self, key: Key) -> Key {
        key.ordinal(*self)
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        fields.ordinal().ok()
    }
}

impl Field<'_> for i64 {
    fn put(&self, key: Key) -> Key {
        key.int(*self)
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        fields.int().ok()
    }
}

impl<'k> Field<'k> for Cow<'k, str> {
    fn put(&self, key: Key) -> Key {
        key.text(self)
    }

    fn take(fields: &mut Fields<'k>) -> Option<Self> {
        fields.text().ok().map(Cow::Owned)
    }
}

impl<'k> Field<'k> for Cow<'k, [u8]> {
    fn put(&self, key: Key) -> Key {
        key.bytes(self)
    }

    fn take(fields: &mut Fields<'k>) -> Option<Self> {
        fields.bytes().ok().map(Cow::Owned)
    }
}

impl Field<'_> for TableId {
    fn put(&self, key: Key) -> Key {
        key.ordinal(u64::from(self.ordinal()))
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        u32::take(fields).map(Self::new)
    }
}

impl Field<'_> for RowKey {
    fn put(&self, key: Key) -> Key {
        match self {
            Self::Minted(bits) => key.tag(MINTED).fixed(bits),
            Self::Hosted { number, internal } => number.put(key.tag(HOSTED)).fixed(internal),
        }
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        match fields.tag().ok()? {
            MINTED => fields.fixed(16).ok()?.try_into().ok().map(Self::Minted),
            HOSTED => {
                let number = u32::take(fields)?;
                let internal = fields.fixed(16).ok()?.try_into().ok()?;
                Some(Self::Hosted { number, internal })
            }
            _ => None,
        }
    }
}

impl Field<'_> for DocId {
    fn put(&self, key: Key) -> Key {
        self.row.put(self.table.put(key))
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        Some(Self {
            table: TableId::take(fields)?,
            row: RowKey::take(fields)?,
        })
    }
}

impl Field<'_> for QueryKey {
    fn put(&self, key: Key) -> Key {
        key.fixed(self.as_bytes())
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        fields
            .fixed(32)
            .ok()?
            .try_into()
            .ok()
            .map(Self::from_digest)
    }
}

impl Field<'_> for Version {
    fn put(&self, key: Key) -> Key {
        key.int(self.nanos())
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        fields.int().ok().map(Self::new)
    }
}

impl Field<'_> for MutationId {
    fn put(&self, key: Key) -> Key {
        key.packed(self.text())
    }

    fn take(fields: &mut Fields<'_>) -> Option<Self> {
        fields.packed().ok().map(Self::new)
    }
}

macro_rules! tuple {
    ($($part:ident $at:tt),+) => {
        impl<'k, $($part: Field<'k>),+> Field<'k> for ($($part,)+) {
            fn put(&self, key: Key) -> Key {
                $(let key = self.$at.put(key);)+
                key
            }

            fn take(fields: &mut Fields<'k>) -> Option<Self> {
                Some(($($part::take(fields)?,)+))
            }
        }
    };
}
tuple!(A 0, B 1);
tuple!(A 0, B 1, C 2);
tuple!(A 0, B 1, C 2, D 3);

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(table: Table) -> StorageError {
    StorageError::corrupt("a keyspace's key", format!("{table:?}"))
}

impl Keys<'_> {
    pub(crate) fn get<S: Space>(
        &self,
        key: &S::Key<'_>,
    ) -> Result<Option<S::Record>, StorageError> {
        self.decoded(key.put(self.table(S::TABLE)), S::Record::decode)
    }

    pub(crate) fn put<S: Space>(&mut self, key: &S::Key<'_>, record: &S::Record) {
        let key = key.put(self.table(S::TABLE));
        let mut value = Vec::new();
        record.encode(&mut value);
        self.write(key, value);
    }

    pub(crate) fn remove<S: Space>(&mut self, key: &S::Key<'_>) {
        let key = key.put(self.table(S::TABLE));
        self.delete(key);
    }

    /// docs/spec/storage/layout.md, Keys
    pub(crate) fn each<S: Space, R>(
        &self,
        prefix: &dyn Fn(Key) -> Key,
        visit: &mut Each<'_, R>,
    ) -> Result<(), StorageError>
    where
        R: for<'r> Field<'r>,
    {
        self.each_after::<S, R>(prefix, None, visit)
    }

    /// docs/spec/storage/layout.md, Keys
    pub(crate) fn each_after<S: Space, R>(
        &self,
        prefix: &dyn Fn(Key) -> Key,
        after: Option<&S::Key<'_>>,
        visit: &mut Each<'_, R>,
    ) -> Result<(), StorageError>
    where
        R: for<'r> Field<'r>,
    {
        let base = prefix(self.table(S::TABLE));
        let after = after.map(|key| key.put(self.table(S::TABLE)).into_bytes());
        self.range(
            base,
            after.as_deref(),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let rest = R::take(&mut fields).ok_or_else(|| corrupt(S::TABLE))?;
                Ok(visit(rest, value)?.is_continue())
            },
        )
    }
}
