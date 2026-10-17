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

/// A handler to run: its function's name, its arguments' value encoding, the seed `Math.random`
/// draws from for the run, and the time it reads.
#[derive(Clone, Copy, Debug)]
pub struct Run<'a> {
    pub id: RunId,
    pub function: &'a str,
    pub args: &'a [u8],
    pub seed: [u8; 16],
    pub now: Now,
}

/// What a handler threw: the thrown value's `name`, `message` and `stack` as strings (empty when
/// it holds none), and its `data` as a value's encoding when it carries one (a `ConvexError`).
#[derive(Clone, Copy, Debug)]
pub struct Thrown<'a> {
    pub name: &'a str,
    pub message: &'a str,
    pub stack: &'a str,
    pub data: Option<&'a [u8]>,
}

/// How a run ended: the value its handler returned, as the value encoding, or what it threw.
#[derive(Clone, Copy, Debug)]
pub enum Outcome<'a> {
    Returned(&'a [u8]),
    Threw(Thrown<'a>),
}

/// What a port call answers: a value's encoding, or the message of the `Error` the handler's
/// call throws.
pub type Answer<'a> = Result<&'a [u8], &'a str>;

/// The core's half of the handler port, which the engine calls while a handler runs: `read`
/// answers synchronously from the run's version, `write` stages, `effect` hands the core work
/// whose answer arrives later, and `finish` takes a run's outcome. Each operation is named by a
/// number the core and the application's shim agree on, its argument a value's encoding.
pub trait Port {
    fn read(&mut self, op: u32, args: &[u8]) -> Answer<'_>;
    fn write(&mut self, op: u32, args: &[u8]) -> Answer<'_>;
    fn effect(&mut self, op: u32, args: &[u8], effect: Effect) -> Result<(), &str>;
    fn finish(&mut self, run: RunId, outcome: Outcome<'_>);
}
