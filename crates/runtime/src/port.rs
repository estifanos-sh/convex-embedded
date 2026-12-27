/// docs/spec/runtime/engine.yaml, Port
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RunId(pub u64);

/// docs/spec/runtime/engine.yaml, Port
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Effect(pub u64);

/// docs/spec/runtime/engine.yaml, Clock
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub wall_ms: f64,
    pub mono_ms: f64,
}

impl From<value::Time> for Now {
    fn from(time: value::Time) -> Self {
        Self {
            wall_ms: time.wall_ms(),
            mono_ms: time.mono_ms(),
        }
    }
}

/// docs/spec/runtime/engine.yaml, Clock, Port
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Query,
    Mutation,
    Action,
}

/// docs/spec/runtime/engine.yaml, Port, Clock
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    pub id: RunId,
    pub function: &'a str,
    pub kind: Kind,
    pub args: &'a [u8],
    pub seed: [u8; 16],
    pub now: Now,
    /// docs/spec/runtime/engine.yaml, Polled; docs/spec/runtime/limits/local.yaml, Unbound
    pub bounded: bool,
}

/// docs/spec/runtime/engine.yaml, Port
#[derive(Clone, Copy, Debug)]
pub struct Rejected<'a> {
    pub name: Option<&'a str>,
    pub code: Option<&'a str>,
    pub refusal: Option<&'a str>,
    pub message: &'a str,
    pub data: Option<&'a [u8]>,
}

/// docs/spec/runtime/engine.yaml, Returned
#[derive(Clone, Copy, Debug)]
pub struct Thrown<'a> {
    pub code: Option<&'a str>,
    pub refusal: Option<&'a str>,
    pub name: &'a str,
    pub message: &'a str,
    pub stack: &'a str,
    pub data: Option<&'a [u8]>,
}

/// docs/spec/runtime/engine.yaml, Returned, Ended
#[derive(Clone, Copy, Debug)]
pub enum Outcome<'a> {
    Returned(&'a [u8]),
    Threw(Thrown<'a>),
    Exceeded(&'a str),
    /// docs/spec/runtime/engine.yaml, Encoded
    Nested,
}

/// docs/spec/runtime/engine.yaml, Port
pub type Answer<'a> = Result<Answered<'a>, Rejected<'a>>;

/// docs/spec/runtime/engine.yaml, Port
pub struct Answered<'a> {
    pub value: &'a [u8],
    pub row: Option<&'a [u8]>,
    /// docs/spec/fields/disclosure.yaml, Accessors
    pub handed: Option<(&'a Handed, &'static str)>,
}

/// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
#[derive(Clone, Debug, Default)]
pub struct Handed {
    pub table: String,
    pub roots: Vec<Root>,
    pub stands: Vec<Stands>,
}

/// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    Absent,
    Held,
    Unbuilt,
}

/// docs/spec/fields/disclosure.yaml, Accessors
#[derive(Clone, Debug)]
pub struct Root {
    pub key: String,
    pub names: Vec<String>,
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
pub mod asked {
    pub const BUILT: u32 = 30;
    pub const DISCLOSE: u32 = 31;
}

/// docs/spec/runtime/engine.yaml, Port
pub trait Port {
    fn read(&mut self, op: u32, args: &[u8]) -> Answer<'_>;
    fn write(&mut self, op: u32, args: &[u8]) -> Answer<'_>;
    fn effect(&mut self, op: u32, args: &[u8], effect: Effect) -> Result<(), Rejected<'_>>;
    fn finish(&mut self, run: RunId, outcome: Outcome<'_>);
}
