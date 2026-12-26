use sequence::{WRITER, Writer};
use value::{Reader, Refusal, Writer as Bytes};

/// docs/spec/fields/feeds.yaml, Birth
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    pub(crate) cap: String,
    pub(crate) up_to: i64,
}

impl Grant {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.str(&self.cap);
        out.i64(self.up_to);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let cap = reader.str()?;
        let up_to = reader.i64()?;
        reader.finish()?;
        Ok(Self { cap, up_to })
    }
}

/// docs/spec/sync/pages.yaml, Paired
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) base: String,
    pub(crate) grant: Grant,
}

impl Kept {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.str(&self.base);
        out.str(&self.grant.cap);
        out.i64(self.grant.up_to);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let base = reader.str()?;
        let cap = reader.str()?;
        let up_to = reader.i64()?;
        reader.finish()?;
        Ok(Self {
            base,
            grant: Grant { cap, up_to },
        })
    }
}

/// docs/spec/sync/peers.yaml, Moved
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Move {
    pub writer: Writer,
    pub from: u64,
    pub succeeds: Writer,
}

/// docs/spec/sync/reclaim.yaml, Rotate, Fresh; docs/spec/sync/peers.yaml, Moved, Stamp;
/// docs/spec/fields/base.yaml, Landed
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Replica {
    pub(crate) writer: Option<Writer>,
    pub(crate) next: u64,
    pub(crate) clock: u64,
    pub(crate) reclaimed: Option<u64>,
    pub(crate) moved: Option<Move>,
    pub(crate) base: u64,
    pub(crate) landed: u64,
    /// docs/spec/fields/base.yaml, Unwritten
    pub(crate) gone: u64,
    pub(crate) draw: u64,
    pub(crate) drawn: u64,
    /// docs/spec/fields/ids.yaml, Prefix
    pub(crate) rows: u64,
}

impl Replica {
    /// docs/spec/sync/peers.yaml, Stamp
    pub(crate) fn redraw(&mut self) {
        if self.writer.is_some() {
            self.base += self.next;
            self.draw += 1;
            self.drawn = self.base;
        }
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut measured = Bytes::measure();
        self.write(&mut measured);
        let mut out = Bytes::with_capacity(measured.size());
        self.write(&mut out);
        out.finish()
    }

    fn write(&self, out: &mut Bytes) {
        out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.u64(self.next);
        out.u64(self.clock);
        out.option(self.reclaimed.as_ref(), &mut |out, through| {
            out.u64(*through);
        });
        out.option(self.moved.as_ref(), &mut |out, moved| {
            out.raw(&moved.writer.0);
            out.u64(moved.from);
            out.raw(&moved.succeeds.0);
        });
        out.u64(self.base);
        out.u64(self.landed);
        out.u64(self.gone);
        out.u64(self.draw);
        out.u64(self.drawn);
        out.u64(self.rows);
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let writer = reader.option(&mut |reader| Ok(Writer(reader.array::<WRITER>()?)))?;
        let next = reader.u64()?;
        let clock = reader.u64()?;
        let reclaimed = reader.option(&mut |reader| reader.u64())?;
        let moved = reader.option(&mut |reader| {
            Ok(Move {
                writer: Writer(reader.array::<WRITER>()?),
                from: reader.u64()?,
                succeeds: Writer(reader.array::<WRITER>()?),
            })
        })?;
        let base = reader.u64()?;
        let landed = reader.u64()?;
        let gone = reader.u64()?;
        let draw = reader.u64()?;
        let drawn = reader.u64()?;
        let rows = reader.u64()?;
        reader.finish()?;
        Ok(Self {
            writer,
            next,
            clock,
            reclaimed,
            moved,
            base,
            landed,
            gone,
            draw,
            drawn,
            rows,
        })
    }
}
