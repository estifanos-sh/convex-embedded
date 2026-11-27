/// The run the core names when it starts a handler; it is handed back with the run's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RunId(pub u64);

/// An effect a handler awaits, which the core completes with [`crate::Engine::complete`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Effect(pub u64);

/// The core's clock as a run reads it: `Date.now()` and an argument-less `new Date()` answer
/// `wall_ms`, and `performance.now()` answers `mono_ms`, for the whole run. The engine reads no
/// clock of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub wall_ms: f64,
    pub mono_ms: f64,
}

/// What kind of function a run is, which decides what it may do as Convex decides it: a query's
/// `performance.now()` stays at its start, a mutation's and an action's advance with the work it
/// does, and only an action awaits effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Query,
    Mutation,
    Action,
}

/// A handler to run: its function's name and kind, its arguments' value encoding, the seed
/// `Math.random` and `crypto.getRandomValues` draw from for the run, and the time it reads.
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    pub id: RunId,
    pub function: &'a str,
    pub kind: Kind,
    pub args: &'a [u8],
    pub seed: [u8; 16],
    pub now: Now,
    /// Whether Convex's execution limit holds the run: a replicated query's or mutation's, which
    /// Convex also runs; a local function's never reaches it.
    pub bounded: bool,
}

/// What a port call or an effect is refused with: the `Error` the awaiting handler receives, its
/// message, its `name` (`Error`'s own when absent), the lexicon `code` and the `refusal` it names
/// as properties of the same names, and the data of a `ConvexError` as a value's encoding, which
/// the `Error` carries as its `data`.
#[derive(Clone, Copy, Debug)]
pub struct Rejected<'a> {
    pub name: Option<&'a str>,
    pub code: Option<&'a str>,
    pub refusal: Option<&'a str>,
    pub message: &'a str,
    pub data: Option<&'a [u8]>,
}

/// What a handler threw: the thrown value's `name`, `message` and `stack` as strings (empty when
/// it holds none), its `data` as a value's encoding when it carries one (a `ConvexError`), and the
/// lexicon `code` and `refusal` of a port refusal it let through.
#[derive(Clone, Copy, Debug)]
pub struct Thrown<'a> {
    pub code: Option<&'a str>,
    pub refusal: Option<&'a str>,
    pub name: &'a str,
    pub message: &'a str,
    pub stack: &'a str,
    pub data: Option<&'a [u8]>,
}

/// How a run ended: the value its handler returned, as the value encoding, what it threw, or its
/// execution budget spent ([`crate::Engine`]'s counted limit, Convex's execution time limit),
/// which the core refuses as `EMBEDDED_INADMISSIBLE` `limitExceeded` with the message held here,
/// Convex's own text for the limit.
#[derive(Clone, Copy, Debug)]
pub enum Outcome<'a> {
    Returned(&'a [u8]),
    Threw(Thrown<'a>),
    Exceeded(&'a str),
}

/// What a port call answers: a value's encoding, or the `Error` the handler's call throws.
pub type Answer<'a> = Result<Answered<'a>, Rejected<'a>>;

/// A port call's value: an encoding, and a row's encoding the engine sets on that object as its
/// `row`, so the core hands a row on as the store read it, never written again into the value's.
pub struct Answered<'a> {
    pub value: &'a [u8],
    pub row: Option<&'a [u8]>,
}

/// The core's half of the handler port, which the engine calls while a handler runs: `read`
/// answers synchronously from the run's version, `write` stages, `effect` hands the core work
/// whose answer arrives later, and `finish` takes a run's outcome. Each operation is named by a
/// number the core and the application's shim agree on, its argument a value's encoding.
pub trait Port {
    fn read(&mut self, op: u32, args: &[u8]) -> Answer<'_>;
    fn write(&mut self, op: u32, args: &[u8]) -> Answer<'_>;
    fn effect(&mut self, op: u32, args: &[u8], effect: Effect) -> Result<(), Rejected<'_>>;
    fn finish(&mut self, run: RunId, outcome: Outcome<'_>);
}
