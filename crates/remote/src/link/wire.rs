//! What crosses a link (docs/spec/sync/peers.yaml, Link, Frozen): one message a frame of the
//! stream, its length first. `hello` is frozen; every other message is the wire contract's.

use std::collections::BTreeMap;

use storage::push::{FieldRow, Frame, HeldWrite, Image, Insert, Need, Push, Unset};
use storage::{
    Chain, KeyringEntry, KeyringRecipient, KeyringSender, KeyringWrap, Prior, Signature, Turn,
};
use value::{Reader, Refusal, Writer};

use super::senders::Range;

/// What an end holds of one author: its last turn and its chain through that frame, where it
/// knows the chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub author: u32,
    pub turn: Turn,
    pub chain: Option<Chain>,
}

/// An end's announcement that its link to another member opened or closed, by their keys, with
/// the author index its own frames carry, signed by `from`; a later generation of the same end
/// replaces an earlier one (docs/spec/sync/peers.yaml, Tree).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub from: [u8; 32],
    pub author: u32,
    pub to: [u8; 32],
    pub generation: u64,
    pub open: bool,
    pub signature: Signature,
}

/// What a statement's first byte names (docs/spec/sync/peers.yaml, Tree, Released).
const REJECTED: u8 = 1;
const NOTED: u8 = 2;

impl Note {
    /// What `from` signs of the note: all of it but the signature.
    #[must_use]
    pub fn statement(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.byte(NOTED);
        out.raw(&self.from);
        out.u32(self.author);
        out.raw(&self.to);
        out.u64(self.generation);
        out.bool(self.open);
        out.finish()
    }
}

/// The author's verdict on one of its records, with the hosted id its run gave each row it
/// inserted, `(table, minted, hosted)` (docs/spec/sync/peers.yaml, Placed, Released), and what
/// proves a `rejected` its author's.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub author: u32,
    pub counter: Turn,
    pub rejected: bool,
    pub inserts: Vec<(String, String, String)>,
    pub proof: Option<Proof>,
}

/// What proves a `rejected` its author's (docs/spec/sync/peers.yaml, Released, Signed).
#[derive(Clone, Debug, PartialEq)]
pub enum Proof {
    /// The author's signature of [`Verdict::statement`].
    Signed(Signature),
    /// Another frame the author signed at the record's turn, with its signature: the author
    /// equivocated.
    Forked(Box<(Frame, Signature)>),
}

impl Verdict {
    /// What an author signs of its record `counter` rejected.
    #[must_use]
    pub fn statement(author: u32, counter: Turn) -> Vec<u8> {
        let mut out = Writer::new();
        out.byte(REJECTED);
        out.u32(author);
        turn(&mut out, counter);
        out.finish()
    }
}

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

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// docs/spec/sync/peers.yaml, Link, Chain, Keyrings and Frozen: the end's vector, each
    /// author's chain at its counter, and the tip of each keyring it holds. The admissions it
    /// heard and the link notes it holds follow as their own messages.
    Hello {
        vector: Vec<Entry>,
        tips: Vec<Tip>,
    },
    /// An effect frame, with what its author's chain stood at before it where the far end may not
    /// hold the frame before it, its author's signature of it (docs/spec/sync/peers.yaml, Signed),
    /// and its barrier: each author's turn, below the frame's stamp,
    /// the sender holds and does not know the far end holds or will hold before it, which the far
    /// end holds before it places the frame (docs/spec/sync/peers.yaml, Link).
    Frame {
        prior: Option<Prior>,
        signature: Signature,
        frame: Frame,
        past: Vec<(u32, Turn)>,
    },
    Verdict(Verdict),
    /// docs/spec/sync/peers.yaml, Carried: whether the end takes records to push for a member
    /// whose lane is down, told on the link's open when it does and again on each change.
    Lane(bool),
    Note(Note),
    /// docs/spec/sync/peers.yaml, Carried: a record to push, in format (a), the push record whose
    /// ops are the effects: the frame's inserts and field rows are the record's, never sent
    /// twice, with the replica its author pushes it as. `to` names the member whose need sends
    /// it; custody names none.
    Carried {
        to: Option<u32>,
        replica: Replica,
        frame: Frame,
        push: Box<Push>,
    },
    /// The deployment admitted each author's records through a turn, as the sender heard it.
    Admitted(Vec<(u32, Turn)>),
    /// docs/spec/sync/peers.yaml, Link: the end takes each author's frames from the far end,
    /// those past the counter first, in stamp order, then each as the far end places it.
    Take(Vec<(u32, Turn)>),
    /// The end stops taking each author's frames from the far end, answered `Left`.
    Leave(Vec<u32>),
    /// The far end wrote each author's frames through the counter before this, and no more.
    Left(Vec<(u32, Turn)>),
    /// The end holds each author's frames through the counter: an author who left, whose frames
    /// the end that lacks them takes from the one that holds them.
    Holds(Vec<(u32, Turn)>),
    /// docs/spec/sync/peers.yaml, Released: the records of other members whose cells the end
    /// still shows, each answered by the far end's verdict where it holds one.
    Undecided(Vec<(u32, Turn)>),
    /// docs/spec/sync/peers.yaml, Keyrings: the keyrings the end holds, sent to every link again
    /// when one moves past what its `hello` told; `reply` answers the far end's.
    Tips {
        tips: Vec<Tip>,
        reply: bool,
    },
    /// docs/spec/sync/peers.yaml, Keyrings: key records the far end's tips showed it lacks.
    Keys(Vec<Records>),
}

/// A frame's prior, its tag past 3 where a barrier follows the frame, which most frames lack.
fn prior(out: &mut Writer, prior: Option<Prior>, barrier: bool) {
    let past = if barrier { 3 } else { 0 };
    match prior {
        None => out.byte(past),
        Some(Prior::First) => out.byte(past + 1),
        Some(Prior::After(chain)) => {
            out.byte(past + 2);
            out.raw(&chain);
        }
    }
}

fn header(out: &mut Writer, frame: &Frame) {
    out.u32(frame.author);
    out.u64(frame.draw);
    out.u64(frame.counter);
    out.u64(frame.stamp);
    out.list(&frame.needs, &mut |out, need| need.encode(out));
    out.list(&frame.held, &mut |out, held| held.encode(out));
    out.option(frame.writer.as_ref(), &mut |out, writer| out.bytes(writer));
    out.option(frame.succeeds.as_ref(), &mut |out, succeeded| {
        out.bytes(succeeded);
    });
    out.list(&frame.images, &mut |out, image| image.encode(out));
    out.list(&frame.unset, &mut |out, unset| unset.encode(out));
}

fn note(out: &mut Writer, note: &Note) {
    out.raw(&note.from);
    out.u32(note.author);
    out.raw(&note.to);
    out.u64(note.generation);
    out.bool(note.open);
    out.raw(&note.signature);
}

fn proof(out: &mut Writer, proof: Option<&Proof>) {
    match proof {
        None => out.byte(0),
        Some(Proof::Signed(signature)) => {
            out.byte(1);
            out.raw(signature);
        }
        Some(Proof::Forked(forked)) => {
            out.byte(2);
            out.raw(&forked.1);
            forked.0.encode(out);
        }
    }
}

fn decode_proof(input: &mut Reader<'_>) -> Result<Option<Proof>, Refusal> {
    Ok(match input.tag(3)? {
        0 => None,
        1 => Some(Proof::Signed(input.array::<64>()?)),
        _ => {
            let signature = input.array::<64>()?;
            Some(Proof::Forked(Box::new((Frame::decode(input)?, signature))))
        }
    })
}

fn entries(out: &mut Writer, vector: &[Entry]) {
    out.list(vector, &mut |out, entry| {
        out.u32(entry.author);
        turn(out, entry.turn);
        out.option(entry.chain.as_ref(), &mut |out, chain| out.raw(chain));
    });
}

fn turn(out: &mut Writer, turn: Turn) {
    out.u64(turn.draw);
    out.u64(turn.counter);
}

fn decode_turn(input: &mut Reader<'_>) -> Result<Turn, Refusal> {
    Ok(Turn::new(input.u64()?, input.u64()?))
}

fn pairs(out: &mut Writer, pairs: &[(u32, Turn)]) {
    out.list(pairs, &mut |out, (author, at)| {
        out.u32(*author);
        turn(out, *at);
    });
}

impl Message {
    /// The message as its stream carries it: its length, then its body.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut body = Writer::new();
        self.body(&mut body);
        let body = body.finish();
        let mut out = Writer::with_capacity(body.len() + 10);
        out.count(body.len());
        out.raw(&body);
        out.finish()
    }

    fn body(&self, out: &mut Writer) {
        match self {
            Self::Hello { vector, tips } => {
                out.u64(0);
                entries(out, vector);
                self::tips(out, tips);
            }
            Self::Frame {
                prior: given,
                signature,
                frame,
                past,
            } => {
                out.u64(1);
                prior(out, *given, !past.is_empty());
                out.raw(signature);
                frame.encode(out);
                if !past.is_empty() {
                    pairs(out, past);
                }
            }
            Self::Verdict(verdict) => {
                out.u64(2);
                out.u32(verdict.author);
                turn(out, verdict.counter);
                out.bool(verdict.rejected);
                out.list(&verdict.inserts, &mut |out, (table, minted, hosted)| {
                    out.str(table);
                    out.id(minted);
                    out.id(hosted);
                });
                proof(out, verdict.proof.as_ref());
            }
            Self::Lane(takes) => {
                out.u64(3);
                out.bool(*takes);
            }
            Self::Note(entry) => {
                out.u64(4);
                note(out, entry);
            }
            Self::Carried {
                to,
                replica,
                frame,
                push,
            } => {
                out.u64(5);
                out.option(to.as_ref(), &mut |out, to| out.u32(*to));
                out.raw(&replica.id);
                out.raw(&replica.root);
                header(out, frame);
                push.encode(out);
            }
            Self::Admitted(admitted) => {
                out.u64(6);
                pairs(out, admitted);
            }
            Self::Take(take) => {
                out.u64(7);
                pairs(out, take);
            }
            Self::Leave(authors) => {
                out.u64(8);
                out.list(authors, &mut |out, author| out.u32(*author));
            }
            Self::Left(left) => {
                out.u64(9);
                pairs(out, left);
            }
            Self::Holds(holds) => {
                out.u64(10);
                pairs(out, holds);
            }
            Self::Undecided(records) => {
                out.u64(11);
                pairs(out, records);
            }
            Self::Tips { tips, reply } => {
                out.u64(12);
                out.bool(*reply);
                self::tips(out, tips);
            }
            Self::Keys(records) => {
                out.u64(13);
                out.list(records, &mut |out, records| keys(out, records));
            }
        }
    }

    /// The stamp of the frame the message carries, live or to push.
    #[must_use]
    pub const fn stamp(&self) -> Option<u64> {
        match self {
            Self::Frame { frame, .. } | Self::Carried { frame, .. } => Some(frame.stamp),
            _ => None,
        }
    }

    /// The message as far as it names only the authors the directory `signers` lists, by index
    /// and key: an entry naming another is dropped, and a verdict, a record to push or a note
    /// whose subject is another is none (docs/spec/sync/peers.yaml, Members). A frame stays whole,
    /// its signature deciding it (Signed).
    #[must_use]
    pub fn listed(self, signers: &BTreeMap<u32, [u8; 32]>) -> Option<Self> {
        let listed = |author: &u32| signers.contains_key(author);
        let pairs = |mut pairs: Vec<(u32, Turn)>| {
            pairs.retain(|(author, _)| listed(author));
            pairs
        };
        Some(match self {
            Self::Hello { mut vector, tips } => {
                vector.retain(|entry| listed(&entry.author));
                Self::Hello { vector, tips }
            }
            Self::Verdict(verdict) if !listed(&verdict.author) => return None,
            Self::Carried { ref frame, .. } if !listed(&frame.author) => return None,
            Self::Note(ref note)
                if signers.get(&note.author) != Some(&note.from)
                    || !signers.values().any(|key| *key == note.to) =>
            {
                return None;
            }
            Self::Admitted(admitted) => Self::Admitted(pairs(admitted)),
            Self::Take(take) => Self::Take(pairs(take)),
            Self::Leave(mut authors) => {
                authors.retain(listed);
                Self::Leave(authors)
            }
            Self::Left(left) => Self::Left(pairs(left)),
            Self::Holds(holds) => Self::Holds(pairs(holds)),
            Self::Undecided(records) => Self::Undecided(pairs(records)),
            other => other,
        })
    }

    /// Decodes one message's body.
    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let message = match input.tag(14)? {
            0 => Self::Hello {
                vector: decode_entries(&mut input)?,
                tips: decode_tips(&mut input)?,
            },
            1 => {
                let tag = input.tag(6)?;
                let prior = match tag % 3 {
                    0 => None,
                    1 => Some(Prior::First),
                    _ => Some(Prior::After(input.array::<8>()?)),
                };
                let signature = input.array::<64>()?;
                let frame = Frame::decode(&mut input)?;
                let past = if tag >= 3 {
                    decode_pairs(&mut input)?
                } else {
                    Vec::new()
                };
                Self::Frame {
                    prior,
                    signature,
                    frame,
                    past,
                }
            }
            2 => Self::Verdict(Verdict {
                author: input.u32()?,
                counter: decode_turn(&mut input)?,
                rejected: input.bool()?,
                inserts: input.list(&mut |input| Ok((input.str()?, input.id()?, input.id()?)))?,
                proof: decode_proof(&mut input)?,
            }),
            3 => Self::Lane(input.bool()?),
            4 => Self::Note(decode_note(&mut input)?),
            5 => {
                let to = input.option(&mut |input| input.u32())?;
                let replica = Replica {
                    id: input.array::<16>()?,
                    root: input.array::<16>()?,
                };
                let author = input.u32()?;
                let draw = input.u64()?;
                let counter = input.u64()?;
                let stamp = input.u64()?;
                let needs = input.list(&mut |input| Need::decode(input))?;
                let held = input.list(&mut |input| HeldWrite::decode(input))?;
                let writer = input.option(&mut |input| input.bytes())?;
                let succeeds = input.option(&mut |input| input.bytes())?;
                let images = input.list(&mut |input| Image::decode(input))?;
                let unset = input.list(&mut |input| Unset::decode(input))?;
                let push = Push::decode(&mut input)?;
                let frame = Frame {
                    author,
                    draw,
                    counter,
                    push: push.counter,
                    stamp,
                    needs,
                    inserts: push.inserts.iter().map(Insert::clone).collect(),
                    fields: push.fields.iter().map(FieldRow::clone).collect(),
                    held,
                    writer,
                    succeeds,
                    images,
                    unset,
                };
                Self::Carried {
                    to,
                    replica,
                    frame,
                    push: Box::new(push),
                }
            }
            6 => Self::Admitted(decode_pairs(&mut input)?),
            7 => Self::Take(decode_pairs(&mut input)?),
            8 => Self::Leave(input.list(&mut |input| input.u32())?),
            9 => Self::Left(decode_pairs(&mut input)?),
            10 => Self::Holds(decode_pairs(&mut input)?),
            11 => Self::Undecided(decode_pairs(&mut input)?),
            12 => Self::Tips {
                reply: input.bool()?,
                tips: decode_tips(&mut input)?,
            },
            _ => Self::Keys(input.list(&mut |input| decode_keys(input))?),
        };
        input.finish()?;
        Ok(message)
    }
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

fn decode_pairs(input: &mut Reader<'_>) -> Result<Vec<(u32, Turn)>, Refusal> {
    input.list(&mut |input| Ok((input.u32()?, decode_turn(input)?)))
}

fn decode_entries(input: &mut Reader<'_>) -> Result<Vec<Entry>, Refusal> {
    input.list(&mut |input| {
        Ok(Entry {
            author: input.u32()?,
            turn: decode_turn(input)?,
            chain: input.option(&mut |input| input.array::<8>())?,
        })
    })
}

fn decode_note(input: &mut Reader<'_>) -> Result<Note, Refusal> {
    Ok(Note {
        from: input.array::<32>()?,
        author: input.u32()?,
        to: input.array::<32>()?,
        generation: input.u64()?,
        open: input.bool()?,
        signature: input.array::<64>()?,
    })
}
