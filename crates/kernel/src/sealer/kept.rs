//! docs/spec/fields/sealed.yaml, Opened, Image

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Digest, Domain, Value};

/// docs/spec/fields/sealed.yaml, Opened, Suited
const MARK: [u8; 2] = [0, b'o'];

/// docs/spec/fields/sealed.yaml, Opened
pub(crate) fn mark(n: u32) -> Vec<u8> {
    let mut out = MARK.to_vec();
    out.extend_from_slice(&n.to_le_bytes());
    out
}

/// docs/spec/fields/sealed.yaml, Opened
pub(crate) fn marked(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.strip_prefix(&MARK)?.try_into().ok()?,
    ))
}

/// docs/spec/fields/sealed.yaml, Opened, Envelope
#[derive(Clone, Debug)]
pub(crate) struct Place {
    pub(crate) audience: (String, String),
    pub(crate) table: String,
    pub(crate) field: String,
}

/// docs/spec/fields/sealed.yaml, Call
pub(crate) struct Argument {
    pub(crate) name: String,
    pub(crate) audience: Option<String>,
    /// docs/spec/fields/sealed.yaml, Audience
    pub(crate) table: String,
    /// docs/spec/fields/sealed.yaml, Bound
    pub(crate) placed: (String, String),
}

/// docs/spec/fields/sealed.yaml, Opened
#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    /// docs/spec/fields/sealed.yaml, Opened
    Open(Vec<Digest>),
    /// docs/spec/fields/sealed.yaml, Opened
    Plain,
}

/// docs/spec/fields/sealed.yaml, Call
pub(crate) type Marked = Vec<(Argument, Value)>;

/// docs/spec/fields/sealed.yaml, Opened, Image
#[derive(Default)]
pub(crate) struct Kept {
    opened: Vec<(Value, Vec<Digest>)>,
    /// docs/spec/fields/sealed.yaml, Call
    arguments: Vec<(u32, Argument)>,
    /// docs/spec/fields/sealed.yaml, Call
    args: Option<Value>,
    /// docs/spec/fields/sealed.yaml, Call, Opened
    argued: FxHashSet<Digest>,
    places: FxHashMap<Digest, Place>,
    phase: Phase,
    /// docs/spec/fields/sealed.yaml, Image
    pub(crate) written: Vec<(String, String, String)>,
}

impl Kept {
    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn place(&mut self, envelope: &[u8], place: Place) {
        self.places.insert(Domain::VALUE.hash(envelope), place);
    }

    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn placed(&self, envelope: &[u8]) -> Option<&Place> {
        self.places.get(&Domain::VALUE.hash(envelope))
    }

    /// docs/spec/fields/sealed.yaml, Call
    pub(crate) fn argue(&mut self, args: &Value, marked: Marked) {
        if marked.is_empty() {
            return;
        }
        self.args = Some(args.clone());
        for (argument, plain) in marked {
            let n = u32::try_from(self.opened.len()).unwrap_or(u32::MAX);
            self.opened.push((plain, Vec::new()));
            self.arguments.push((n, argument));
        }
    }

    /// docs/spec/fields/sealed.yaml, Call
    pub(crate) fn arguments(&self) -> impl Iterator<Item = (u32, &Argument, &Value)> + '_ {
        self.arguments.iter().filter_map(|(n, argument)| {
            let (plain, _) = self.opened.get(usize::try_from(*n).ok()?)?;
            Some((*n, argument, plain))
        })
    }

    /// docs/spec/fields/sealed.yaml, Call, Opened
    pub(crate) fn argument(&self, n: u32) -> Option<&Argument> {
        self.arguments
            .iter()
            .find_map(|(held, argument)| (*held == n).then_some(argument))
    }

    /// docs/spec/fields/sealed.yaml, Call
    pub(crate) fn args(&mut self) -> Option<Value> {
        self.args.take()
    }

    /// docs/spec/fields/sealed.yaml, Call, Opened
    pub(crate) fn argued(&mut self, envelope: &[u8]) {
        self.argued.insert(Domain::VALUE.hash(envelope));
    }

    /// docs/spec/fields/sealed.yaml, Call, Opened
    pub(crate) fn unread(&self, digest: &Digest) -> bool {
        self.argued.contains(digest)
    }

    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn plain(&self, n: u32) -> Option<(&Value, &[Digest])> {
        self.opened
            .get(usize::try_from(n).ok()?)
            .map(|(value, reads)| (value, reads.as_slice()))
    }

    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn read(&mut self, reads: Vec<Digest>) {
        self.phase = Phase::Open(reads);
    }

    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn bare(&mut self) {
        self.phase = Phase::Plain;
    }

    /// docs/spec/fields/sealed.yaml, Opened
    pub(crate) fn opened(&mut self, value: Value) -> Option<Value> {
        match std::mem::take(&mut self.phase) {
            Phase::Idle => None,
            Phase::Plain => Some(value),
            Phase::Open(reads) => {
                let n = u32::try_from(self.opened.len()).ok()?;
                self.opened.push((value, reads));
                Some(Value::Bytes(mark(n)))
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Image
    pub(crate) fn wrote(&mut self, table: &str, id: &str, field: &str) {
        if !self
            .written
            .iter()
            .any(|(held, row, name)| held == table && row == id && name == field)
        {
            self.written
                .push((table.to_owned(), id.to_owned(), field.to_owned()));
        }
    }
}
