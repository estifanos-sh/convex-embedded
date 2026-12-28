//! docs/spec/sync/peers.yaml, Keyrings

use storage::{KeyringEntry, KeyringRecipient, KeyringSender, KeyringWrap};
use value::{Reader, Refusal, Writer};

use super::senders::Range;

/// docs/spec/mutations/admission.yaml, Carried
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replica {
    pub id: [u8; 16],
    pub root: [u8; 16],
    /// docs/spec/fields/ids.yaml, Owner
    pub key: Option<[u8; 32]>,
}

impl Replica {
    /// docs/spec/fields/ids.yaml, Owner
    #[must_use]
    pub const fn writer(&self) -> storage::Replica {
        storage::Replica {
            id: self.id,
            key: self.key,
        }
    }
}

/// docs/spec/sync/peers.yaml, Keyrings
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tip {
    pub root: [u8; 32],
    pub length: u64,
    pub tip: [u8; 32],
    pub senders: Range,
    /// docs/spec/sync/peers.yaml, Room
    pub wrapless: bool,
}

/// docs/spec/sync/peers.yaml, Keyrings
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Records {
    pub root: [u8; 32],
    pub from: u64,
    pub entries: Vec<KeyringEntry>,
    pub wrap: Option<KeyringWrap>,
    pub senders: Vec<KeyringSender>,
    pub ranges: Vec<Range>,
}

pub(super) fn tips(out: &mut Writer, tips: &[Tip]) {
    out.list(tips, &mut |out, tip| {
        out.raw(&tip.root);
        out.u64(tip.length);
        out.raw(&tip.tip);
        tip.senders.encode(out);
        out.bool(tip.wrapless);
    });
}

/// docs/spec/sync/peers.yaml, Keyrings
pub fn decode_tips(input: &mut Reader<'_>) -> Result<Vec<Tip>, Refusal> {
    input.list(&mut |input| {
        Ok(Tip {
            root: input.array::<32>()?,
            length: input.u64()?,
            tip: input.array::<32>()?,
            senders: Range::decode(input)?,
            wrapless: input.bool()?,
        })
    })
}

pub(super) fn keys(out: &mut Writer, records: &Records) {
    out.raw(&records.root);
    out.u64(records.from);
    out.list(&records.entries, &mut |out, entry| {
        out.bytes(&entry.bytes);
        out.list(&entry.recipients, &mut |out, recipient| {
            out.byte(recipient.kind);
            out.raw(&recipient.member);
            out.u32(recipient.length);
            out.raw(&recipient.tip);
        });
    });
    out.option(records.wrap.as_ref(), &mut |out, wrap| {
        out.raw(&wrap.key);
        out.raw(&wrap.member);
        out.raw(&wrap.recipient);
        out.bytes(&wrap.bytes);
    });
    out.list(&records.senders, &mut |out, sender| {
        out.raw(&sender.key);
        out.str(&sender.sender);
        out.bytes(&sender.bytes);
    });
    out.list(&records.ranges, &mut |out, range| range.encode(out));
}

pub fn decode_keys(input: &mut Reader<'_>) -> Result<Records, Refusal> {
    let root = input.array::<32>()?;
    let from = input.u64()?;
    let entries = input.list(&mut |input| {
        Ok(KeyringEntry {
            bytes: input.bytes()?,
            recipients: input.list(&mut |input| {
                Ok(KeyringRecipient {
                    kind: input.byte()?,
                    member: input.array::<32>()?,
                    length: input.u32()?,
                    tip: input.array::<32>()?,
                })
            })?,
        })
    })?;
    let wrap = input.option(&mut |input| {
        Ok(KeyringWrap {
            root,
            key: input.array::<16>()?,
            member: input.array::<32>()?,
            recipient: input.array::<32>()?,
            bytes: input.bytes()?,
        })
    })?;
    let senders = input.list(&mut |input| {
        Ok(KeyringSender {
            root,
            key: input.array::<16>()?,
            sender: input.str()?,
            bytes: input.bytes()?,
        })
    })?;
    let ranges = input.list(&mut |input| Range::decode(input))?;
    Ok(Records {
        root,
        from,
        entries,
        wrap,
        senders,
        ranges,
    })
}
