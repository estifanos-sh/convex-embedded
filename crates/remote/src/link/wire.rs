//! What crosses a link (docs/spec/sync/peers.yaml, Link, Frozen): one message a frame of the
//! stream, its length first. `hello` is frozen; every other message is the wire contract's.

use storage::push::{FieldRow, Frame, HeldWrite, Image, Insert, Need, Push, Unset};
use storage::{Chain, Prior};
use value::{Reader, Refusal, Writer};

/// A distance to the deployment no lane reaches (docs/spec/sync/peers.yaml, Carried).
pub const UNREACHED: u64 = u64::MAX;

/// What an end holds of one author: its last counter and its chain through that frame, where it
/// knows the chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub author: u32,
    pub counter: u64,
    pub chain: Option<Chain>,
}

/// An end's announcement that its link to another member opened or closed, by their keys, with
/// the author index its own frames carry; a later generation of the same end replaces an earlier
/// one (docs/spec/sync/peers.yaml, Tree).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub from: [u8; 32],
    pub author: u32,
    pub to: [u8; 32],
    pub generation: u64,
    pub open: bool,
}

/// The author's verdict on one of its records, with the hosted id its run gave each row it
/// inserted, `(table, minted, hosted)` (docs/spec/sync/peers.yaml, Placed, Released).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub author: u32,
    pub counter: u64,
    pub rejected: bool,
    pub inserts: Vec<(String, String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// docs/spec/sync/peers.yaml, Link, Chain and Frozen: the end's vector, each author's chain
    /// at its counter. Its distance, the admissions it heard and the link notes it holds follow
    /// as their own messages.
    Hello {
        vector: Vec<Entry>,
    },
    /// An effect frame, with what its author's chain stood at before it where the far end may not
    /// hold the frame before it.
    Frame {
        prior: Option<Prior>,
        frame: Frame,
    },
    Verdict(Verdict),
    /// The end's distance to the deployment, re-sent on its lane's events.
    Distance(u64),
    Note(Note),
    /// docs/spec/sync/peers.yaml, Carried: a record to push, in format (a), the push record whose
    /// ops are the effects: the frame's inserts and field rows are the record's, never sent
    /// twice. `to` names the member whose need sends it; custody names none.
    Carried {
        to: Option<u32>,
        frame: Frame,
        push: Box<Push>,
    },
    /// The deployment admitted each author's records through a counter, as the sender heard it.
    Admitted(Vec<(u32, u64)>),
    /// The end's vector again, as `hello` carries it, and whether the link is in its tree: the
    /// far end streams its lack from it where the link is in both ends' trees, then answers
    /// `Lacked`. An end asks over one link at a time, so each lack it takes starts from what the
    /// ones before it brought.
    Have {
        vector: Vec<Entry>,
        tree: bool,
    },
    /// The lack a `have` asked for is streamed, before this on the stream, or none was, the link
    /// not being in this end's tree.
    Lacked {
        streamed: bool,
    },
    /// The link joined or left this end's tree, or, as an `answer`, the far end's place for it
    /// when a leave reached it: a leave is answered, and an answer never is, so frames the far
    /// end sent before it heard the leave are known to have crossed by the answer.
    Tree {
        tree: bool,
        answer: bool,
    },
}

fn prior(out: &mut Writer, prior: Option<Prior>) {
    match prior {
        None => out.byte(0),
        Some(Prior::First) => out.byte(1),
        Some(Prior::After(chain)) => {
            out.byte(2);
            out.raw(&chain);
        }
    }
}

fn header(out: &mut Writer, frame: &Frame) {
    out.u32(frame.author);
    out.u64(frame.counter);
    out.u64(frame.stamp);
    out.list(&frame.needs, &mut |out, need| need.encode(out));
    out.list(&frame.held, &mut |out, held| held.encode(out));
    out.list(&frame.images, &mut |out, image| image.encode(out));
    out.list(&frame.unset, &mut |out, unset| unset.encode(out));
}

fn note(out: &mut Writer, note: &Note) {
    out.raw(&note.from);
    out.u32(note.author);
    out.raw(&note.to);
    out.u64(note.generation);
    out.bool(note.open);
}

fn entries(out: &mut Writer, vector: &[Entry]) {
    out.list(vector, &mut |out, entry| {
        out.u32(entry.author);
        out.u64(entry.counter);
        out.option(entry.chain.as_ref(), &mut |out, chain| out.raw(chain));
    });
}

fn pairs(out: &mut Writer, pairs: &[(u32, u64)]) {
    out.list(pairs, &mut |out, (author, counter)| {
        out.u32(*author);
        out.u64(*counter);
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
            Self::Hello { vector } => {
                out.u64(0);
                entries(out, vector);
            }
            Self::Frame {
                prior: given,
                frame,
            } => {
                out.u64(1);
                prior(out, *given);
                frame.encode(out);
            }
            Self::Verdict(verdict) => {
                out.u64(2);
                out.u32(verdict.author);
                out.u64(verdict.counter);
                out.bool(verdict.rejected);
                out.list(&verdict.inserts, &mut |out, (table, minted, hosted)| {
                    out.str(table);
                    out.id(minted);
                    out.id(hosted);
                });
            }
            Self::Distance(distance) => {
                out.u64(3);
                out.u64(*distance);
            }
            Self::Note(entry) => {
                out.u64(4);
                note(out, entry);
            }
            Self::Carried { to, frame, push } => {
                out.u64(5);
                out.option(to.as_ref(), &mut |out, to| out.u32(*to));
                header(out, frame);
                push.encode(out);
            }
            Self::Admitted(admitted) => {
                out.u64(6);
                pairs(out, admitted);
            }
            Self::Have { vector, tree } => {
                out.u64(7);
                entries(out, vector);
                out.bool(*tree);
            }
            Self::Lacked { streamed } => {
                out.u64(8);
                out.bool(*streamed);
            }
            Self::Tree { tree, answer } => {
                out.u64(9);
                out.bool(*tree);
                out.bool(*answer);
            }
        }
    }

    /// Decodes one message's body.
    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let message = match input.tag(10)? {
            0 => Self::Hello {
                vector: decode_entries(&mut input)?,
            },
            1 => {
                let prior = match input.tag(3)? {
                    0 => None,
                    1 => Some(Prior::First),
                    _ => Some(Prior::After(input.array::<8>()?)),
                };
                Self::Frame {
                    prior,
                    frame: Frame::decode(&mut input)?,
                }
            }
            2 => Self::Verdict(Verdict {
                author: input.u32()?,
                counter: input.u64()?,
                rejected: input.bool()?,
                inserts: input.list(&mut |input| Ok((input.str()?, input.id()?, input.id()?)))?,
            }),
            3 => Self::Distance(input.u64()?),
            4 => Self::Note(decode_note(&mut input)?),
            5 => {
                let to = input.option(&mut |input| input.u32())?;
                let author = input.u32()?;
                let counter = input.u64()?;
                let stamp = input.u64()?;
                let needs = input.list(&mut |input| Need::decode(input))?;
                let held = input.list(&mut |input| HeldWrite::decode(input))?;
                let images = input.list(&mut |input| Image::decode(input))?;
                let unset = input.list(&mut |input| Unset::decode(input))?;
                let push = Push::decode(&mut input)?;
                let frame = Frame {
                    author,
                    counter,
                    stamp,
                    needs,
                    inserts: push.inserts.iter().map(Insert::clone).collect(),
                    fields: push.fields.iter().map(FieldRow::clone).collect(),
                    held,
                    images,
                    unset,
                };
                Self::Carried {
                    to,
                    frame,
                    push: Box::new(push),
                }
            }
            6 => Self::Admitted(input.list(&mut |input| Ok((input.u32()?, input.u64()?)))?),
            7 => Self::Have {
                vector: decode_entries(&mut input)?,
                tree: input.bool()?,
            },
            8 => Self::Lacked {
                streamed: input.bool()?,
            },
            _ => Self::Tree {
                tree: input.bool()?,
                answer: input.bool()?,
            },
        };
        input.finish()?;
        Ok(message)
    }
}

fn decode_entries(input: &mut Reader<'_>) -> Result<Vec<Entry>, Refusal> {
    input.list(&mut |input| {
        Ok(Entry {
            author: input.u32()?,
            counter: input.u64()?,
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
    })
}
