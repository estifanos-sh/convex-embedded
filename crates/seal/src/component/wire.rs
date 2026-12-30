//! docs/engineering/shape.yaml, Engines

use std::cell::RefCell;

use value::{Digest, Reader, Refusal as Unread, Writer};

use super::{Answer, Call, Head, Put, Ref, Refused, Rows, Session, Tenure, encoded, row, staging};
use crate::SealError;
use crate::audience::{Now, Row};
use crate::staging::{Claim, Stage};

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

/// docs/spec/sync/keys.yaml, Paged
#[must_use]
pub fn served(input: &[u8]) -> Vec<u8> {
    let answer = match row(input, decode_request) {
        Ok((call, rows)) => SESSION.with_borrow_mut(|session| {
            if let Some(call) = call {
                *session = Some(Session::new(call));
            }
            let Some(open) = session else {
                return Answer::Refused(Refused::from(SealError::malformed("rows of no call")));
            };
            let answer = open.lend(rows);
            if !matches!(answer, Answer::Asks(_)) {
                *session = None;
            }
            answer
        }),
        Err(error) => Answer::Refused(Refused::from(error)),
    };
    encoded(&mut |out| answer.encode(out))
}

/// docs/spec/sync/keys.yaml, Paged
#[must_use]
pub fn request(call: Option<&Call>, rows: &Rows) -> Vec<u8> {
    encoded(&mut |out| {
        out.option(call, &mut |out, call| call.write(out));
        out.list(rows, &mut |out, (of, rows)| {
            of.encode(out);
            out.list(rows, &mut |out, bytes| out.bytes(bytes));
        });
    })
}

fn decode_request(input: &mut Reader<'_>) -> Result<(Option<Call>, Rows), Unread> {
    let call = input.option(&mut |input| Call::decode(input))?;
    let rows = input.list(&mut |input| {
        let of = Ref::decode(input)?;
        let rows = input.list(&mut |input| input.bytes())?;
        Ok((of, rows))
    })?;
    Ok((call, rows))
}

impl Call {
    fn write(&self, out: &mut Writer) {
        match self {
            Self::Judge {
                head,
                entries,
                staging,
                claims,
            } => {
                out.byte(0);
                out.option(head.as_ref(), &mut |out, head| head.encode(out));
                out.list(entries, &mut |out, entry| out.bytes(entry));
                out.raw(staging);
                out.list(claims, &mut |out, claim| claim.encode(out));
            }
            Self::Stands { head, account } => {
                out.byte(1);
                head.encode(out);
                out.raw(account);
            }
            Self::Live { head, invite } => {
                out.byte(2);
                head.encode(out);
                out.raw(invite);
            }
            Self::Account { entry, at, open } => {
                out.byte(3);
                out.bytes(entry);
                out.u64(*at);
                out.list(open, &mut |out, held| held.encode(out));
            }
        }
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(4)? {
            0 => Self::Judge {
                head: input.option(&mut |input| Head::decode(input))?,
                entries: input.list(&mut |input| input.bytes())?,
                staging: input.array()?,
                claims: input.list(&mut |input| Claim::decode(input))?,
            },
            1 => Self::Stands {
                head: Head::decode(input)?,
                account: input.array()?,
            },
            2 => Self::Live {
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

impl Claim {
    pub fn encode(&self, out: &mut Writer) {
        match self {
            Self::Wrap(account, recipient) => {
                out.byte(0);
                out.raw(account);
                out.raw(recipient);
            }
            Self::Mark(account) => {
                out.byte(1);
                out.raw(account);
            }
            Self::Left(account) => {
                out.byte(2);
                out.raw(account);
            }
            Self::Node(at) => {
                out.byte(3);
                out.u32(*at);
            }
        }
    }

    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(4)? {
            0 => Self::Wrap(input.array()?, input.array()?),
            1 => Self::Mark(input.array()?),
            2 => Self::Left(input.array()?),
            _ => Self::Node(input.u32()?),
        })
    }
}

impl Ref {
    pub fn encode(&self, out: &mut Writer) {
        let pair = |out: &mut Writer, tag: u8, account: &Digest, length: u32| {
            out.byte(tag);
            out.raw(account);
            out.u32(length);
        };
        let lone = |out: &mut Writer, tag: u8, at: u32| {
            out.byte(tag);
            out.u32(at);
        };
        match *self {
            Self::Fold(of) => write_row(out, of),
            Self::Entry(account, length) => pair(out, 7, &account, length),
            Self::Tenure(account, device, length) => {
                out.byte(8);
                out.raw(&account);
                out.raw(&device);
                out.u32(length);
            }
            Self::Severed(account, after, before) => {
                pair(out, 9, &account, after);
                out.u32(before);
            }
            Self::Recipient(account, length) => pair(out, 10, &account, length),
            Self::Succeeded(length) => lone(out, 11, length),
            Self::Removes(after, before) => {
                lone(out, 12, after);
                out.u32(before);
            }
            Self::Stage(id) => {
                out.byte(13);
                out.raw(&id);
            }
            Self::Claim(id, account) => {
                out.byte(14);
                out.raw(&id);
                out.raw(&account);
            }
            Self::Fell(account, place) => pair(out, 15, &account, place),
            Self::Word(account, before) => pair(out, 16, &account, before),
            Self::Past(account, from) => pair(out, 17, &account, from),
            Self::Prior(at) => lone(out, 18, at),
            Self::Prefix(length) => lone(out, 19, length),
        }
    }

    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(20)? {
            0 => Self::Fold(Row::Member(input.array()?)),
            1 => Self::Fold(Row::Node(input.u32()?)),
            2 => Self::Fold(Row::Signed(input.array()?, input.array()?, input.u32()?)),
            3 => Self::Fold(Row::SignedBy(input.array()?)),
            4 => Self::Fold(Row::Invite(input.array()?)),
            5 => Self::Fold(Row::Id(input.array()?)),
            6 => Self::Fold(Row::Name(input.array()?)),
            7 => Self::Entry(input.array()?, input.u32()?),
            8 => Self::Tenure(input.array()?, input.array()?, input.u32()?),
            9 => Self::Severed(input.array()?, input.u32()?, input.u32()?),
            10 => Self::Recipient(input.array()?, input.u32()?),
            11 => Self::Succeeded(input.u32()?),
            12 => Self::Removes(input.u32()?, input.u32()?),
            13 => Self::Stage(input.array()?),
            14 => Self::Claim(input.array()?, input.array()?),
            15 => Self::Fell(input.array()?, input.u32()?),
            16 => Self::Word(input.array()?, input.u32()?),
            17 => Self::Past(input.array()?, input.u32()?),
            18 => Self::Prior(input.u32()?),
            _ => Self::Prefix(input.u32()?),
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
        Row::SignedBy(account) => {
            out.byte(3);
            out.raw(&account);
        }
        Row::Invite(entry) => {
            out.byte(4);
            out.raw(&entry);
        }
        Row::Id(id) => {
            out.byte(5);
            out.raw(&id);
        }
        Row::Name(name) => {
            out.byte(6);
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
                row,
            } => {
                out.byte(1);
                out.u32(*at);
                out.raw(account);
                out.raw(device);
                out.u32(*rests);
                out.bytes(row);
            }
            Self::Invite { entry, row } => {
                out.byte(2);
                out.raw(entry);
                out.bytes(row);
            }
            Self::Stage { id, stage, keyed } => {
                out.byte(3);
                out.bytes(&staging(id, *stage, *keyed));
                out.raw(id);
                out.u32(stage.base);
                out.u32(stage.claims);
                out.bool(*keyed);
            }
            Self::Fall {
                account,
                place,
                row,
            } => {
                out.byte(4);
                out.raw(account);
                out.u32(*place);
                out.bytes(row);
            }
            Self::Entry {
                at,
                account,
                member,
                name,
                row,
            } => {
                out.byte(5);
                out.u32(*at);
                out.raw(account);
                out.option(member.as_ref(), &mut |out, member| out.raw(member));
                out.option(name.as_ref(), &mut |out, name| out.raw(name));
                out.bytes(row);
            }
        }
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(6)? {
            0 => Self::Member {
                account: input.array()?,
                row: input.bytes()?,
            },
            1 => Self::Node {
                at: input.u32()?,
                account: input.array()?,
                device: input.array()?,
                rests: input.u32()?,
                row: input.bytes()?,
            },
            2 => Self::Invite {
                entry: input.array()?,
                row: input.bytes()?,
            },
            3 => {
                input.slice()?;
                Self::Stage {
                    id: input.array()?,
                    stage: Stage {
                        base: input.u32()?,
                        claims: input.u32()?,
                    },
                    keyed: input.bool()?,
                }
            }
            4 => Self::Fall {
                account: input.array()?,
                place: input.u32()?,
                row: input.bytes()?,
            },
            _ => Self::Entry {
                at: input.u32()?,
                account: input.array()?,
                member: input.option(&mut |input| input.array())?,
                name: input.option(&mut |input| input.array())?,
                row: input.bytes()?,
            },
        })
    }
}

impl Answer {
    fn encode(&self, out: &mut Writer) {
        match self {
            Self::Asks(asks) => {
                out.byte(0);
                out.list(asks, &mut |out, of| of.encode(out));
            }
            Self::Ordered { head, put } => {
                out.byte(1);
                out.bytes(&encoded(&mut |out| head.encode(out)));
                out.u32(head.admitted);
                out.u32(head.shaken);
                out.list(put, &mut |out, put| put.encode(out));
            }
            Self::Stands {
                now,
                sealer,
                place,
                recipient,
                left,
            } => {
                out.byte(2);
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
                out.byte(3);
                out.bool(*live);
            }
            Self::Tenures(tenures) => {
                out.byte(4);
                out.list(tenures, &mut |out, held| held.encode(out));
            }
            Self::Refused(refused) => {
                out.byte(5);
                refused.encode(out);
            }
            Self::Unsettled { node, until } => {
                out.byte(6);
                out.u32(*node);
                out.u32(*until);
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
                input.u32()?;
                Box::new(Head::decode(&mut Reader::new(held))?)
            },
            put: input.list(&mut |input| Put::decode(input))?,
        },
        2 => Answer::Stands {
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
        3 => Answer::Live(input.bool()?),
        4 => Answer::Tenures(input.list(&mut |input| Tenure::decode(input))?),
        5 => Answer::Refused(Refused::decode(input)?),
        _ => Answer::Unsettled {
            node: input.u32()?,
            until: input.u32()?,
        },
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
            Self::Unsettled { log, node } => {
                out.byte(4);
                out.raw(log);
                out.u32(*node);
            }
        }
    }

    fn decode(input: &mut Reader<'_>) -> Result<Self, Unread> {
        Ok(match input.tag(5)? {
            0 => Self::Behind {
                log: input.array()?,
                length: input.u32()?,
            },
            1 => Self::Unsuited(input.u32()?),
            2 => Self::Unstaged,
            3 => Self::Invalid(input.str()?),
            _ => Self::Unsettled {
                log: input.array()?,
                node: input.u32()?,
            },
        })
    }
}
