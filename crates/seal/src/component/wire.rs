//! docs/engineering/shape.yaml, Engines

use value::{Digest, Reader, Refusal as Unread, Writer};

use super::{
    Answer, Call, Head, Put, Ref, Refused, Tenure, answered, columns, encoded, row, staging,
};
use crate::SealError;
use crate::audience::{Now, Row};
use crate::staging::Stage;

type Lent = Vec<(Ref, Vec<Vec<u8>>)>;

/// docs/spec/sync/keys.yaml, Paged
#[must_use]
pub fn served(input: &[u8]) -> Vec<u8> {
    let answer = match row(input, decode_request) {
        Ok((call, lent)) => answered(&call, lent),
        Err(error) => Answer::Refused(Refused::from(error)),
    };
    encoded(&mut |out| answer.encode(out))
}

fn decode_request(input: &mut Reader<'_>) -> Result<(Call, Lent), Unread> {
    let call = Call::decode(input)?;
    let lent = input.list(&mut |input| {
        let of = Ref::decode(input)?;
        let rows = input.list(&mut |input| input.bytes())?;
        Ok((of, rows))
    })?;
    Ok((call, lent))
}

impl Call {
    #[must_use]
    pub fn encode(&self, lent: &Lent) -> Vec<u8> {
        encoded(&mut |out| {
            self.write(out);
            out.list(lent, &mut |out, (of, rows)| {
                of.encode(out);
                out.list(rows, &mut |out, bytes| out.bytes(bytes));
            });
        })
    }

    fn write(&self, out: &mut Writer) {
        match self {
            Self::Judge { head, entry, wraps } => {
                out.byte(0);
                out.option(head.as_ref(), &mut |out, head| head.encode(out));
                out.bytes(entry);
                write_wraps(out, wraps);
            }
            Self::File { head, id, wraps } => {
                out.byte(1);
                head.encode(out);
                out.raw(id);
                write_wraps(out, wraps);
            }
            Self::Stands { head, account } => {
                out.byte(2);
                head.encode(out);
                out.raw(account);
            }
            Self::Live { head, invite } => {
                out.byte(3);
                head.encode(out);
                out.raw(invite);
            }
            Self::Account { entry, at, open } => {
                out.byte(4);
                out.bytes(entry);
                out.u64(*at);
                out.list(open, &mut |out, held| held.encode(out));
            }
        }
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(5)? {
            0 => Self::Judge {
                head: input.option(&mut |input| Head::decode(input))?,
                entry: input.bytes()?,
                wraps: read_wraps(input)?,
            },
            1 => Self::File {
                head: Head::decode(input)?,
                id: input.array()?,
                wraps: read_wraps(input)?,
            },
            2 => Self::Stands {
                head: Head::decode(input)?,
                account: input.array()?,
            },
            3 => Self::Live {
                head: Head::decode(input)?,
                invite: input.array()?,
            },
            _ => Self::Account {
                entry: input.bytes()?,
                at: input.u64()?,
                open: input.list(&mut |input| Tenure::decode(input))?,
            },
        })
    }
}

fn write_wraps(out: &mut Writer, wraps: &[(Digest, [u8; 32])]) {
    out.list(wraps, &mut |out, (account, recipient)| {
        out.raw(account);
        out.raw(recipient);
    });
}

fn read_wraps(input: &mut Reader<'_>) -> Result<Vec<(Digest, [u8; 32])>, Unread> {
    input.list(&mut |input| Ok((input.array()?, input.array()?)))
}

impl Ref {
    pub fn encode(&self, out: &mut Writer) {
        match *self {
            Self::Fold(of) => write_row(out, of),
            Self::Entry(account, length) => {
                out.byte(8);
                out.raw(&account);
                out.u32(length);
            }
            Self::Tenure(account, device, length) => {
                out.byte(9);
                out.raw(&account);
                out.raw(&device);
                out.u32(length);
            }
            Self::Dismissed(account, after, before) => {
                out.byte(10);
                out.raw(&account);
                out.u32(after);
                out.u32(before);
            }
            Self::Recipient(account, length) => {
                out.byte(11);
                out.raw(&account);
                out.u32(length);
            }
            Self::Succeeded(length) => {
                out.byte(12);
                out.u32(length);
            }
            Self::Removes(after, before) => {
                out.byte(13);
                out.u32(after);
                out.u32(before);
            }
            Self::Stagings => out.byte(14),
            Self::Stage(id) => {
                out.byte(15);
                out.raw(&id);
            }
            Self::Wrapped(id, account) => {
                out.byte(16);
                out.raw(&id);
                out.raw(&account);
            }
        }
    }

    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(17)? {
            0 => Self::Fold(Row::Member(input.array()?)),
            1 => Self::Fold(Row::Node(input.u32()?)),
            2 => Self::Fold(Row::Signed(input.array()?, input.array()?, input.u32()?)),
            3 => Self::Fold(Row::SignedBy(input.array()?, input.array()?)),
            4 => Self::Fold(Row::Under(input.u32()?)),
            5 => Self::Fold(Row::Invite(input.array()?)),
            6 => Self::Fold(Row::Id(input.array()?)),
            7 => Self::Fold(Row::Name(input.array()?)),
            8 => Self::Entry(input.array()?, input.u32()?),
            9 => Self::Tenure(input.array()?, input.array()?, input.u32()?),
            10 => Self::Dismissed(input.array()?, input.u32()?, input.u32()?),
            11 => Self::Recipient(input.array()?, input.u32()?),
            12 => Self::Succeeded(input.u32()?),
            13 => Self::Removes(input.u32()?, input.u32()?),
            14 => Self::Stagings,
            15 => Self::Stage(input.array()?),
            _ => Self::Wrapped(input.array()?, input.array()?),
        })
    }
}

fn write_row(out: &mut Writer, of: Row) {
    match of {
        Row::Member(account) => {
            out.byte(0);
            out.raw(&account);
        }
        Row::Node(at) => {
            out.byte(1);
            out.u32(at);
        }
        Row::Signed(account, device, rests) => {
            out.byte(2);
            out.raw(&account);
            out.raw(&device);
            out.u32(rests);
        }
        Row::SignedBy(account, device) => {
            out.byte(3);
            out.raw(&account);
            out.raw(&device);
        }
        Row::Under(node) => {
            out.byte(4);
            out.u32(node);
        }
        Row::Invite(entry) => {
            out.byte(5);
            out.raw(&entry);
        }
        Row::Id(id) => {
            out.byte(6);
            out.raw(&id);
        }
        Row::Name(name) => {
            out.byte(7);
            out.raw(&name);
        }
    }
}

impl Put {
    fn encode(&self, out: &mut Writer) {
        match self {
            Self::Member { account, row } => {
                out.byte(0);
                out.raw(account);
                out.bytes(row);
            }
            Self::Node {
                at,
                account,
                device,
                rests,
                alive,
                row,
            } => {
                out.byte(1);
                out.u32(*at);
                out.raw(account);
                out.raw(device);
                out.u32(*rests);
                out.bool(*alive);
                out.bytes(row);
            }
            Self::Invite { entry, row } => {
                out.byte(2);
                out.raw(entry);
                out.bytes(row);
            }
            Self::Stage { id, stage } => {
                out.byte(3);
                write_staging(out, id, *stage);
            }
        }
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(4)? {
            0 => Self::Member {
                account: input.array()?,
                row: input.bytes()?,
            },
            1 => Self::Node {
                at: input.u32()?,
                account: input.array()?,
                device: input.array()?,
                rests: input.u32()?,
                alive: input.bool()?,
                row: input.bytes()?,
            },
            2 => Self::Invite {
                entry: input.array()?,
                row: input.bytes()?,
            },
            _ => {
                let (id, stage) = read_staging(input)?;
                Self::Stage { id, stage }
            }
        })
    }
}

/// docs/spec/sync/keys.yaml, Staged
fn write_staging(out: &mut Writer, id: &[u8; 16], stage: Stage) {
    let (tag, wraps) = columns(stage);
    out.bytes(&staging(id, stage));
    out.byte(tag);
    out.u32(wraps);
}

fn read_staging(input: &mut Reader<'_>) -> Result<([u8; 16], Stage), Unread> {
    let held = input.slice()?;
    input.byte()?;
    input.u32()?;
    super::decode_staging(&mut Reader::new(held))
}

impl Answer {
    fn encode(&self, out: &mut Writer) {
        match self {
            Self::Asks(asks) => {
                out.byte(0);
                out.list(asks, &mut |out, of| of.encode(out));
            }
            Self::Ordered {
                head,
                put,
                out: gone,
            } => {
                out.byte(1);
                out.bytes(&encoded(&mut |out| head.encode(out)));
                out.u32(head.count);
                out.list(put, &mut |out, put| put.encode(out));
                out.list(gone, &mut |out, at| out.u32(*at));
            }
            Self::Filed { id, stage } => {
                out.byte(2);
                write_staging(out, id, *stage);
            }
            Self::Stands {
                now,
                sealer,
                place,
                recipient,
                left,
            } => {
                out.byte(3);
                out.byte(match now {
                    None => 0,
                    Some(Now::Member) => 1,
                    Some(Now::Dropped) => 2,
                    Some(Now::Gone) => 3,
                });
                out.bool(*sealer);
                out.u32(*place);
                out.option(recipient.as_ref(), &mut |out, name| out.raw(name));
                out.option(left.as_ref(), &mut |out, at| out.u32(*at));
            }
            Self::Live(live) => {
                out.byte(4);
                out.bool(*live);
            }
            Self::Tenures(tenures) => {
                out.byte(5);
                out.list(tenures, &mut |out, held| held.encode(out));
            }
            Self::Refused(refused) => {
                out.byte(6);
                refused.encode(out);
            }
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SealError> {
        row(bytes, decode_answer)
    }
}

fn decode_answer(input: &mut Reader<'_>) -> Result<Answer, Unread> {
    Ok(match input.tag(7)? {
        0 => Answer::Asks(input.list(&mut |input| Ref::decode(input))?),
        1 => Answer::Ordered {
            head: {
                let held = input.slice()?;
                input.u32()?;
                Box::new(Head::decode(&mut Reader::new(held))?)
            },
            put: input.list(&mut |input| Put::decode(input))?,
            out: input.list(&mut |input| input.u32())?,
        },
        2 => {
            let (id, stage) = read_staging(input)?;
            Answer::Filed { id, stage }
        }
        3 => Answer::Stands {
            now: match input.tag(4)? {
                0 => None,
                1 => Some(Now::Member),
                2 => Some(Now::Dropped),
                _ => Some(Now::Gone),
            },
            sealer: input.bool()?,
            place: input.u32()?,
            recipient: input.option(&mut |input| input.array())?,
            left: input.option(&mut |input| input.u32())?,
        },
        4 => Answer::Live(input.bool()?),
        5 => Answer::Tenures(input.list(&mut |input| Tenure::decode(input))?),
        _ => Answer::Refused(Refused::decode(input)?),
    })
}

impl Refused {
    fn encode(&self, out: &mut Writer) {
        match self {
            Self::Behind { log, length } => {
                out.byte(0);
                out.raw(log);
                out.u32(*length);
            }
            Self::Unsuited(suite) => {
                out.byte(1);
                out.u32(*suite);
            }
            Self::Unstaged => out.byte(2),
            Self::Invalid(text) => {
                out.byte(3);
                out.str(text);
            }
        }
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(4)? {
            0 => Self::Behind {
                log: input.array()?,
                length: input.u32()?,
            },
            1 => Self::Unsuited(input.u32()?),
            2 => Self::Unstaged,
            _ => Self::Invalid(input.str()?),
        })
    }
}
