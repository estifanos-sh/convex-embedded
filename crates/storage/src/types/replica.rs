/// docs/spec/fields/ids.yaml, Owner
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replica {
    pub id: [u8; 16],
    pub key: Option<[u8; 32]>,
}

impl Replica {
    /// docs/spec/fields/ids.yaml, Owner
    #[must_use]
    pub fn writer(&self) -> sequence::Writer {
        sequence::Writer::owner(&value::Hex::spelled(&self.id), self.key.as_ref())
    }

    /// docs/spec/sync/push.yaml, Sent
    #[must_use]
    pub fn name(&self) -> ReplicaName {
        let mut text = [b'.'; ReplicaName::KEYED];
        let (id, key) = text.split_at_mut(ReplicaName::BARE);
        id.copy_from_slice(value::Hex::spelled(&self.id).as_bytes());
        let len = match &self.key {
            Some(bytes) => {
                key[1..].copy_from_slice(value::Hex::spelled(bytes).as_bytes());
                ReplicaName::KEYED
            }
            None => ReplicaName::BARE,
        };
        ReplicaName { text, len }
    }
}

/// docs/spec/sync/push.yaml, Sent
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReplicaName {
    text: [u8; Self::KEYED],
    len: usize,
}

impl ReplicaName {
    const BARE: usize = 32;
    const KEYED: usize = 32 + 1 + 64;

    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.text[..self.len]).unwrap_or_default()
    }
}
