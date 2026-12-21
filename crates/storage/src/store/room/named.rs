//! docs/spec/sync/peers.yaml, Projected

use std::collections::BTreeSet;

use sequence::room::{Author, Header};
use value::{Reader, Refusal, Value, Writer};

use crate::room::{Effect, Epoch, Facts, Motion, Write};

/// docs/spec/sync/peers.yaml, Departed
pub type Keyed = (Vec<Write>, Vec<(u32, Motion)>);

/// docs/spec/sync/peers.yaml, Projected
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub table: String,
    pub row: String,
    pub field: String,
    pub own: bool,
    pub effect: Effect,
    pub epoch: Option<Epoch>,
    pub motion: Motion,
    pub value: Option<Value>,
}

impl Named {
    pub fn encode(&self, out: &mut Writer) {
        out.str(&self.table);
        out.str(&self.row);
        out.str(&self.field);
        out.bool(self.own);
        match self.effect {
            Effect::Reset => out.byte(0),
            Effect::Sum(amount) => {
                out.byte(1);
                out.i64(amount);
            }
        }
        out.option(self.epoch.as_ref(), &mut |out, epoch| {
            out.u32(epoch.author.account);
            out.u32(epoch.author.device);
            out.u32(epoch.turn);
            out.raw(&epoch.digest);
        });
        match self.motion {
            Motion::Stay => out.byte(0),
            Motion::Depart => out.byte(1),
            Motion::Arrive(departure) => {
                out.byte(2);
                out.raw(&departure);
            }
            Motion::Withdraw(arrival) => {
                out.byte(3);
                out.raw(&arrival);
            }
        }
        out.option(self.value.as_ref(), &mut |out, value| {
            out.bytes(&value.encode());
        });
    }

    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let (table, row, field, own) = (input.str()?, input.str()?, input.str()?, input.bool()?);
        let effect = match input.byte()? {
            0 => Effect::Reset,
            1 => Effect::Sum(input.i64()?),
            _ => return Err(input.refusal_at(input.at(), "a room write's effect")),
        };
        let epoch = input.option(&mut |input| {
            Ok(Epoch {
                author: Author {
                    account: input.u32()?,
                    device: input.u32()?,
                },
                turn: input.u32()?,
                digest: input.array()?,
            })
        })?;
        let motion = match input.byte()? {
            0 => Motion::Stay,
            1 => Motion::Depart,
            2 => Motion::Arrive(input.array()?),
            3 => Motion::Withdraw(input.array()?),
            _ => return Err(input.refusal_at(input.at(), "a room write's motion")),
        };
        let at = input.at();
        let value = input.option(&mut |input| Value::decode(&input.bytes()?))?;
        // docs/spec/sync/peers.yaml, Projected, Bounded; docs/spec/errors/codes.yaml, PeerRefused
        if own && !Self::logged(value.as_ref()) {
            return Err(input.refusal_at(at, "an own write's field row"));
        }
        Ok(Self {
            table,
            row,
            field,
            own,
            effect,
            epoch,
            motion,
            value,
        })
    }

    /// docs/spec/sync/peers.yaml, Projected, Bounded
    fn logged(value: Option<&Value>) -> bool {
        match value {
            None => true,
            Some(Value::Bytes(row)) => sequence::fold::Row::decode(row).is_ok(),
            Some(record) => {
                super::render::record_of(Some(record)).is_some_and(|(writer, _, rows, ..)| {
                    crate::held::framed(rows, writer.tie()).is_ok()
                })
            }
        }
    }
}

impl Facts<'_, '_> {
    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn keyed(&self, header: &Header, named: &[Named]) -> Option<Keyed> {
        let opened = Epoch {
            author: header.author,
            turn: header.turn,
            digest: header.digest,
        };
        let arrived: BTreeSet<(&str, &str)> = named
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        named
            .iter()
            .map(|write| {
                let epoch = if arrived.contains(&(write.table.as_str(), write.row.as_str())) {
                    Some(opened)
                } else {
                    write.epoch
                };
                self.write(
                    (&write.table, &write.row, &write.field),
                    write.own,
                    epoch,
                    write.effect,
                )
            })
            .collect::<Option<Vec<Write>>>()
            .map(|writes| {
                let motions = named
                    .iter()
                    .enumerate()
                    .filter(|(_, write)| write.motion != Motion::Stay)
                    .filter_map(|(op, write)| Some((u32::try_from(op).ok()?, write.motion)))
                    .collect();
                (writes, motions)
            })
    }
}
