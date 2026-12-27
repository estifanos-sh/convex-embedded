//! docs/spec/fields/log.yaml, Stage

/// docs/spec/fields/merge.yaml, Versioned
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub counter: u64,
    pub nonce: u64,
}

impl Version {
    /// docs/spec/fields/log.yaml, Reseeded
    pub const FIRST: Self = Self {
        counter: 0,
        nonce: 0,
    };
}

/// docs/spec/fields/log.yaml, Digested
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pair {
    pub control: Option<Version>,
    pub row: Option<Version>,
    pub seed: Option<u128>,
}

impl Pair {
    /// docs/spec/fields/log.yaml, Reseeded
    #[must_use]
    pub fn replaced(self, seeded: Option<Version>) -> bool {
        let keyed = self.control.or_else(|| self.seed.map(|_| Version::FIRST));
        match (keyed, seeded) {
            (Some(keyed), Some(seeded)) => {
                keyed.counter < seeded.counter
                    || (keyed.counter == seeded.counter && keyed != seeded)
            }
            _ => false,
        }
    }

    /// docs/spec/mutations/revisions.yaml, Patch
    #[must_use]
    pub fn minted(self, keyed: Self) -> Self {
        match keyed.control {
            None => keyed,
            Some(control) => Self {
                control: Some(self.control.unwrap_or(control)),
                row: keyed.row,
                seed: self.seed.or(keyed.seed),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Local,
    Minted,
    Sent,
}

/// docs/spec/fields/log.yaml, Removed, Prepared
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Answer {
    #[default]
    Unanswered,
    Answered,
    /// docs/spec/fields/held.yaml, Retracted
    Retracted,
}

impl Answer {
    #[must_use]
    pub const fn answered(self) -> bool {
        !matches!(self, Self::Unanswered)
    }

    #[must_use]
    pub const fn retracted(self) -> bool {
        matches!(self, Self::Retracted)
    }
}

/// docs/spec/fields/log.yaml, Stage
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Local,
    Answered,
    Minted(Answer),
    Sent(Answer),
}

impl Stage {
    #[must_use]
    pub const fn phase(self) -> Phase {
        match self {
            Self::Local | Self::Answered => Phase::Local,
            Self::Minted(_) => Phase::Minted,
            Self::Sent(_) => Phase::Sent,
        }
    }

    #[must_use]
    pub const fn answer(self) -> Answer {
        match self {
            Self::Local => Answer::Unanswered,
            Self::Answered => Answer::Answered,
            Self::Minted(answer) | Self::Sent(answer) => answer,
        }
    }

    #[must_use]
    pub const fn answered(self) -> bool {
        self.answer().answered()
    }

    #[must_use]
    pub const fn retracted(self) -> bool {
        self.answer().retracted()
    }

    #[must_use]
    pub const fn landed(self) -> bool {
        matches!(self, Self::Sent(_)) || self.answered()
    }

    pub const fn mint(&mut self) {
        *self = Self::Minted(self.answer());
    }

    pub const fn send(&mut self) {
        *self = Self::Sent(self.answer());
    }

    pub const fn release(&mut self) {
        *self = Self::Local;
    }

    pub fn settle(&mut self, answer: Answer) {
        match self {
            Self::Local | Self::Answered => {
                if answer.answered() {
                    *self = Self::Answered;
                }
            }
            Self::Minted(held) | Self::Sent(held) => *held = answer.max(*held),
        }
    }

    /// docs/spec/fields/log.yaml, Prepared
    #[must_use]
    pub const fn kept(retracted: bool, row: bool) -> Option<Self> {
        match (row, retracted) {
            (false, false) => Some(Self::Local),
            (false, true) => None,
            (true, false) => Some(Self::Minted(Answer::Unanswered)),
            (true, true) => Some(Self::Minted(Answer::Retracted)),
        }
    }
}

/// docs/spec/sync/peers.yaml, Placed, Indexed
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Place {
    Own,
    Member(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Dot {
    pub place: Place,
    pub counter: i64,
}

impl Dot {
    #[must_use]
    pub const fn own(counter: i64) -> Self {
        Self {
            place: Place::Own,
            counter,
        }
    }

    #[must_use]
    pub const fn member(slot: u32, counter: i64) -> Self {
        Self {
            place: Place::Member(slot),
            counter,
        }
    }

    #[must_use]
    pub const fn owned(self) -> Option<i64> {
        match self.place {
            Place::Own => Some(self.counter),
            Place::Member(_) => None,
        }
    }
}

/// docs/spec/mutations/revisions.yaml, Origin
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mutation {
    pub id: String,
    pub time: f64,
    /// docs/spec/sync/reclaim.yaml, Wait
    pub push: Option<u64>,
}

impl Mutation {
    pub fn encode(&self, out: &mut value::Writer) {
        out.str(&self.id);
        out.u64(self.time.to_bits());
        out.option(self.push.as_ref(), &mut |out, push| out.u64(*push));
    }

    pub fn decode(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        Ok(Self {
            id: reader.str()?,
            time: f64::from_bits(reader.u64()?),
            push: reader.option(&mut |reader| reader.u64())?,
        })
    }
}

/// docs/spec/fields/log.yaml, Removed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Emptied {
    #[default]
    No,
    Written,
    Removed,
}

impl Emptied {
    #[must_use]
    pub const fn byte(self) -> u8 {
        match self {
            Self::No => 0,
            Self::Written => 1,
            Self::Removed => 2,
        }
    }

    #[must_use]
    pub const fn decode(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::No),
            1 => Some(Self::Written),
            2 => Some(Self::Removed),
            _ => None,
        }
    }

    /// docs/spec/fields/log.yaml, Prepared
    #[must_use]
    pub const fn flags(self, retracted: bool, began: bool) -> u8 {
        self.byte() | if retracted { RETRACTED } else { 0 } | if began { BEGAN } else { 0 }
    }

    #[must_use]
    pub const fn unflag(flags: u8) -> Option<(Self, bool, bool)> {
        match Self::decode(flags & !(RETRACTED | BEGAN)) {
            Some(emptied) => Some((emptied, flags & RETRACTED != 0, flags & BEGAN != 0)),
            None => None,
        }
    }
}

const RETRACTED: u8 = 4;

/// docs/spec/fields/log.yaml, Removed
const BEGAN: u8 = 8;
