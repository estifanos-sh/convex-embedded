//! What every scope's stream says of the keyrings (docs/spec/sync/peers.yaml, Keyrings), and the
//! replica a carried record pushes as (Carried).

use storage::{KeyringEntry, KeyringRecipient, KeyringSender, KeyringWrap};
use value::{Reader, Refusal, Writer};

use super::senders::Range;

/// The replica an author's records are pushed as and the root it was first minted as
/// (docs/spec/mutations/admission.yaml, Carried).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Replica {
    pub id: [u8; 16],
    pub root: [u8; 16],
}

/// What an end holds of one keyring (docs/spec/sync/peers.yaml, Keyrings): its root, its log's
/// length and the digest of its last entry, and the sender records it holds under it as one
/// range, their count and the sum (XOR) of their ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tip {
    pub root: [u8; 32],
    pub length: u64,
    pub tip: [u8; 32],
    pub senders: Range,
}

/// Key records of one keyring an end holds and the far end's tip showed it lacks
/// (docs/spec/sync/peers.yaml, Keyrings): the log's entries from `from`, the kept tip's place
/// first, with the recipients each `Key` filed, its newest wrap to the principal's account, its
/// sender records, and the ranges of sender records the far end answers ([`Senders::answer`](super::senders::Senders::answer)).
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
    });
}

pub(super) fn decode_tips(input: &mut Reader<'_>) -> Result<Vec<Tip>, Refusal> {
    input.list(&mut |input| {
        Ok(Tip {
            root: input.array::<32>()?,
            length: input.u64()?,
            tip: input.array::<32>()?,
            senders: Range::decode(input)?,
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
            out.raw(&recipient.recipient);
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

pub(super) fn decode_keys(input: &mut Reader<'_>) -> Result<Records, Refusal> {
    let root = input.array::<32>()?;
    let from = input.u64()?;
    let entries = input.list(&mut |input| {
        Ok(KeyringEntry {
            bytes: input.bytes()?,
            recipients: input.list(&mut |input| {
                Ok(KeyringRecipient {
                    kind: input.byte()?,
                    member: input.array::<32>()?,
                    recipient: input.array::<32>()?,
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
