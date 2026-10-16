use crate::keyspace::Keys;

enum Write {
    Put(Vec<u8>, Vec<u8>),
    Delete(Vec<u8>),
    Range(Vec<u8>, Vec<u8>),
}

/// A field operation's writes, gathered while the engine reads through the keyspaces and staged
/// into the store's transaction once it succeeds: an operation that fails or finds a mismatch
/// stages nothing.
#[derive(Default)]
pub(crate) struct Writes(Vec<Write>);

impl Writes {
    pub(crate) fn put(&mut self, key: Vec<u8>, value: Vec<u8>) {
        self.0.push(Write::Put(key, value));
    }

    pub(crate) fn delete(&mut self, key: Vec<u8>) {
        self.0.push(Write::Delete(key));
    }

    pub(crate) fn range(&mut self, lower: Vec<u8>, upper: Vec<u8>) {
        self.0.push(Write::Range(lower, upper));
    }

    /// The bytes its puts write.
    pub(crate) fn weight(&self) -> u64 {
        self.0
            .iter()
            .map(|write| match write {
                Write::Put(key, value) => key.len() + value.len(),
                Write::Delete(_) | Write::Range(..) => 0,
            })
            .sum::<usize>()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    /// Moves `self`'s writes after `into`'s.
    pub(crate) fn append(self, into: &mut Self) {
        into.0.extend(self.0);
    }

    pub(crate) fn apply(self, keys: &mut Keys<'_>) {
        for write in self.0 {
            match write {
                Write::Put(key, value) => keys.write(key, value),
                Write::Delete(key) => keys.delete(key),
                Write::Range(lower, upper) => keys.delete_range(lower, upper),
            }
        }
    }
}
