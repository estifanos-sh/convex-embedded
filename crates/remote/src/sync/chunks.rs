//! docs/spec/sync/pages.yaml, Chunked

use std::collections::BTreeMap;

use storage::{WIRE_READ_ARGUMENT, WIRE_READ_MODULE};
use value::Limits;

use super::{
    result::{FunctionResult, Returned},
    value::{ConvexError, Value},
    wire::{QueryId, SerializedArgs, UdfPath},
};
use crate::{RemoteError, RemoteResult, codec::Number, fields::Spans};

/// docs/spec/sync/pages.yaml, Chunked; docs/spec/queries/pagination.yaml, Pass
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Drawn {
    seed: String,
    clock: i64,
    up_to: String,
    caller: bool,
    mac: String,
}

impl Drawn {
    fn decode(bytes: &[u8]) -> RemoteResult<Self> {
        let fields = Spans::exact(
            bytes,
            "read chunk drawn",
            &["seed", "clock", "upTo", "caller", "mac"],
        )?;
        Ok(Self {
            seed: fields.string("seed")?,
            clock: fields.integer("clock")?,
            up_to: fields.string("upTo")?,
            caller: fields.boolean("caller")?,
            mac: fields.string("mac")?,
        })
    }

    fn value(&self) -> Value {
        Value::Object(::value::Object::from([
            ("seed".to_owned(), Value::String(self.seed.clone())),
            (
                "clock".to_owned(),
                Value::Float64(Number::encode(self.clock)),
            ),
            ("upTo".to_owned(), Value::String(self.up_to.clone())),
            ("caller".to_owned(), Value::Boolean(self.caller)),
            ("mac".to_owned(), Value::String(self.mac.clone())),
        ]))
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Named {
    Whole {
        digest: String,
    },
    Part {
        chunks: usize,
        digest: String,
        drawn: Drawn,
    },
}

impl Named {
    fn digest(&self) -> &str {
        match self {
            Self::Whole { digest } | Self::Part { digest, .. } => digest,
        }
    }

    fn part(bytes: &[u8], at: usize) -> RemoteResult<Self> {
        let fields = Spans::exact(
            bytes,
            "read chunk part",
            &["chunk", "chunks", "digest", "drawn"],
        )?;
        let count = |name| {
            usize::try_from(fields.count(name)?).map_err(|_| fields.invalid(name, "a count"))
        };
        if count("chunk")? != at {
            return Err(fields.invalid("chunk", "the index it was asked"));
        }
        let chunks = count("chunks")?;
        if !(2..=Chunks::most()).contains(&chunks) {
            return Err(fields.invalid("chunks", "a count Convex's limits allow"));
        }
        Ok(Self::Part {
            chunks,
            digest: fields.string("digest")?,
            drawn: Drawn::decode(fields.required("drawn")?)?,
        })
    }
}

/// docs/spec/sync/pages.yaml, Chunked
struct Chunk {
    text: String,
    named: Named,
}

impl Chunk {
    /// docs/spec/sync/pages.yaml, Chunked
    fn decode(answer: &Returned, at: usize) -> RemoteResult<Self> {
        let fields = Spans::exact(answer.bytes(), "read chunk", &["text", "part"])?;
        let text = fields.string("text")?;
        let named = match fields.present("part") {
            Some(part) => Named::part(part, at)?,
            None => Named::Whole {
                digest: Self::digest(&text),
            },
        };
        Ok(Self { text, named })
    }

    fn digest(text: &str) -> String {
        value::Hex::encode(&value::Domain::CHUNK.hash(text.as_bytes()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Own,
    Set(usize),
}

/// docs/spec/sync/pages.yaml, Chunked
enum Slot {
    Asked,
    Failed(FunctionResult),
    Bad(String),
    Held(Chunk),
    Landed(Named),
}

impl Slot {
    fn take(answer: FunctionResult, at: usize) -> Self {
        match answer {
            FunctionResult::Value(answer) => match Chunk::decode(&answer, at) {
                Ok(chunk) => Self::Held(chunk),
                Err(error) => Self::Bad(error.to_string()),
            },
            failed => Self::Failed(failed),
        }
    }
    fn named(&self) -> Option<&Named> {
        match self {
            Self::Held(Chunk { named, .. }) | Self::Landed(named) => Some(named),
            Self::Asked | Self::Failed(_) | Self::Bad(_) => None,
        }
    }
}
enum Says {
    Wait,
    Refused(String),
    Failed(FunctionResult),
    Agree(Named),
}

impl Says {
    fn of<'a>(mut slots: impl Iterator<Item = &'a Slot> + Clone) -> Self {
        if slots.clone().any(|slot| matches!(slot, Slot::Asked)) {
            return Self::Wait;
        }
        if let Some(Slot::Bad(why)) = slots.clone().find(|slot| matches!(slot, Slot::Bad(_))) {
            return Self::Refused(why.clone());
        }
        let mut named = slots.clone().filter_map(Slot::named);
        let agreed = match named.next() {
            Some(first) if named.all(|other| other == first) => Some(first),
            Some(_) => {
                return Self::Refused(
                    "a read's chunks name more than one count, digest, seed or clock".to_owned(),
                );
            }
            None => None,
        };
        if let Some(Slot::Failed(failed)) = slots.find(|slot| matches!(slot, Slot::Failed(_))) {
            return Self::Failed(failed.clone());
        }
        match agreed {
            Some(named) => Self::Agree(named.clone()),
            None => Self::Refused("a read holds no chunk".to_owned()),
        }
    }
}

enum Phase {
    Own(Slot),
    Set(Vec<(QueryId, Slot)>),
}

impl Phase {
    fn slots(&self) -> impl Iterator<Item = &Slot> + Clone {
        let (own, set) = match self {
            Self::Own(slot) => (Some(slot), [].as_slice()),
            Self::Set(set) => (None, set.as_slice()),
        };
        own.into_iter().chain(set.iter().map(|(_, slot)| slot))
    }

    fn queries(&self) -> Vec<QueryId> {
        match self {
            Self::Own(_) => Vec::new(),
            Self::Set(set) => set.iter().map(|(query, _)| *query).collect(),
        }
    }

    /// docs/spec/sync/pages.yaml, Chunked
    fn joined(&self) -> Option<String> {
        self.slots()
            .map(|slot| match slot {
                Slot::Held(chunk) => Some(chunk.text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn let_go(&mut self, named: &Named) {
        match self {
            Self::Own(slot) => *slot = Slot::Landed(named.clone()),
            Self::Set(set) => {
                for (_, slot) in set {
                    *slot = Slot::Landed(named.clone());
                }
            }
        }
    }
}

#[derive(PartialEq, Eq)]
enum Shown {
    Blank,
    Landed(String),
    Failed,
    Refused,
}

/// docs/spec/sync/pages.yaml, Chunked
struct Read {
    phase: Phase,
    shown: Shown,
}

impl Read {
    /// docs/spec/sync/pages.yaml, Chunked
    fn hear(&mut self, source: Source, answer: FunctionResult) -> Vec<QueryId> {
        match (&mut self.phase, source) {
            (Phase::Own(slot), Source::Own) => *slot = Slot::take(answer, 0),
            (Phase::Set(set), Source::Set(at)) => {
                if let Some((_, slot)) = set.get_mut(at) {
                    *slot = Slot::take(answer, at);
                }
            }
            (Phase::Set(_), Source::Own) => {
                let dropped = self.phase.queries();
                self.phase = Phase::Own(Slot::take(answer, 0));
                return dropped;
            }
            (Phase::Own(_), Source::Set(_)) => {}
        }
        Vec::new()
    }

    /// docs/spec/sync/pages.yaml, Chunked
    fn land(&mut self, named: &Named, text: &str) -> Said {
        self.phase.let_go(named);
        if matches!(named, Named::Part { digest, .. } if *digest != Chunk::digest(text)) {
            return self.refuse(&RemoteError::protocol(
                "a read's chunks spell a text their digest does not name",
            ));
        }
        if matches!(&self.shown, Shown::Landed(shown) if shown == named.digest()) {
            return Said::Stands;
        }
        match Returned::read(text) {
            Ok(whole) => {
                self.shown = Shown::Landed(named.digest().to_owned());
                Said::Lands(FunctionResult::Value(whole))
            }
            Err(error) => self.refuse(&error),
        }
    }

    fn refuse(&mut self, error: &RemoteError) -> Said {
        self.shown = Shown::Refused;
        Said::Lands(Chunks::refused(error))
    }

    /// docs/spec/sync/pages.yaml, Chunked
    fn stands(&self, named: &Named) -> bool {
        self.phase
            .slots()
            .all(|slot| matches!(slot, Slot::Landed(_)))
            && match &self.shown {
                Shown::Landed(shown) => shown == named.digest(),
                Shown::Refused => true,
                Shown::Blank | Shown::Failed => false,
            }
    }
}

impl Default for Read {
    fn default() -> Self {
        Self {
            phase: Phase::Own(Slot::Asked),
            shown: Shown::Blank,
        }
    }
}

/// docs/spec/sync/pages.yaml, Chunked
pub(crate) struct Settled {
    pub(crate) read: QueryId,
    pub(crate) dropped: Vec<QueryId>,
    pub(crate) says: Said,
}

/// docs/spec/sync/link.yaml, Results
pub(crate) enum Said {
    Waits,
    Stands,
    Lands(FunctionResult),
}

/// docs/spec/sync/pages.yaml, Chunked
#[derive(Default)]
pub(crate) struct Chunks {
    reads: BTreeMap<QueryId, Read>,
    of: BTreeMap<QueryId, (QueryId, usize)>,
    staged: BTreeMap<QueryId, Vec<(Source, FunctionResult)>>,
}

/// docs/spec/sync/pages.yaml, Chunked
pub(crate) type Together<'a> = dyn FnMut(QueryId, usize, &Drawn) -> RemoteResult<Vec<QueryId>> + 'a;

impl Chunks {
    /// docs/spec/sync/pages.yaml, Chunked
    #[must_use]
    pub(crate) fn most() -> usize {
        let empty = Value::Object(::value::Object::from([
            ("text".to_owned(), Value::String(String::new())),
            (
                "part".to_owned(),
                Value::Object(::value::Object::from([
                    ("chunk".to_owned(), Value::Float64(f64::from(u32::MAX))),
                    ("chunks".to_owned(), Value::Float64(f64::from(u32::MAX))),
                    ("digest".to_owned(), Value::String("0".repeat(64))),
                    (
                        "drawn".to_owned(),
                        Drawn {
                            seed: "0".repeat(32),
                            clock: 1 << 53,
                            up_to: "0".repeat(20),
                            caller: true,
                            mac: "0".repeat(32),
                        }
                        .value(),
                    ),
                ])),
            ),
        ]));
        (2 * Limits::RUNTIME_MEMORY_BYTES).div_ceil(Limits::FUNCTION_RESULT_BYTES - empty.size())
    }

    /// docs/spec/sync/pages.yaml, Chunked
    pub(crate) fn reads(path: &UdfPath) -> bool {
        path.get()
            .strip_prefix(WIRE_READ_MODULE)
            .is_some_and(|rest| rest.starts_with('/'))
    }

    /// docs/spec/sync/pages.yaml, Chunked
    pub(crate) fn of(&self, query: QueryId) -> Option<(QueryId, Source)> {
        self.of
            .get(&query)
            .map(|(read, at)| (*read, Source::Set(*at)))
    }

    /// docs/spec/sync/pages.yaml, Chunked
    pub(crate) fn stage(&mut self, (read, source): (QueryId, Source), result: FunctionResult) {
        self.staged.entry(read).or_default().push((source, result));
    }

    /// docs/spec/sync/pages.yaml, Chunked
    pub(crate) fn settle(&mut self, together: &mut Together<'_>) -> Vec<Settled> {
        let mut settled = Vec::new();
        for (read, staged) in std::mem::take(&mut self.staged) {
            let held = self.reads.entry(read).or_default();
            let mut dropped = Vec::new();
            for (source, answer) in staged {
                dropped.extend(held.hear(source, answer));
            }
            let says = match Says::of(held.phase.slots()) {
                Says::Wait => Said::Waits,
                Says::Refused(why) => held.refuse(&RemoteError::protocol(&why)),
                Says::Failed(failed) => {
                    held.shown = Shown::Failed;
                    Said::Lands(failed)
                }
                Says::Agree(named) => {
                    let set = match &held.phase {
                        Phase::Own(_) => None,
                        Phase::Set(set) => Some(set.len()),
                    };
                    match (&named, set) {
                        (Named::Whole { .. }, Some(_)) => held.refuse(&RemoteError::protocol(
                            "a set's chunk names an answer of one chunk",
                        )),
                        (Named::Part { chunks, drawn, .. }, set) if set != Some(*chunks) => {
                            Self::fresh(
                                &mut self.of,
                                (read, held),
                                (*chunks, drawn),
                                together,
                                &mut dropped,
                            )
                        }
                        (named, _) if held.stands(named) => Said::Stands,
                        (named, _) => match (held.phase.joined(), named) {
                            (Some(text), named) => held.land(named, &text),
                            (None, Named::Part { chunks, drawn, .. }) => Self::fresh(
                                &mut self.of,
                                (read, held),
                                (*chunks, drawn),
                                together,
                                &mut dropped,
                            ),
                            (None, Named::Whole { .. }) => held.refuse(&RemoteError::protocol(
                                "a read let go the text it was to show",
                            )),
                        },
                    }
                }
            };
            for query in &dropped {
                self.of.remove(query);
            }
            settled.push(Settled {
                read,
                dropped,
                says,
            });
        }
        settled
    }

    /// docs/spec/sync/pages.yaml, Chunked
    fn fresh(
        of: &mut BTreeMap<QueryId, (QueryId, usize)>,
        (read, held): (QueryId, &mut Read),
        (chunks, drawn): (usize, &Drawn),
        together: &mut Together<'_>,
        dropped: &mut Vec<QueryId>,
    ) -> Said {
        match together(read, chunks, drawn) {
            Ok(queries) => {
                dropped.extend(held.phase.queries());
                for (at, query) in queries.iter().enumerate() {
                    of.insert(*query, (read, at));
                }
                held.phase = Phase::Set(
                    queries
                        .into_iter()
                        .map(|query| (query, Slot::Asked))
                        .collect(),
                );
                Said::Waits
            }
            Err(error) => held.refuse(&error),
        }
    }

    /// docs/spec/sync/pages.yaml, Chunked
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refused(error: &RemoteError) -> FunctionResult {
        let message = error.to_string();
        FunctionResult::ConvexError(ConvexError {
            message: message.clone(),
            data: Value::Object(::value::Object::from([
                (
                    "code".to_owned(),
                    Value::String("EMBEDDED_INVARIANT".to_owned()),
                ),
                ("message".to_owned(), Value::String(message)),
            ])),
        })
    }

    /// docs/spec/sync/pages.yaml, Chunked
    pub(crate) fn release(&mut self, read: QueryId) -> Vec<QueryId> {
        self.staged.remove(&read);
        let queries = self
            .reads
            .remove(&read)
            .map_or_else(Vec::new, |held| held.phase.queries());
        for query in &queries {
            self.of.remove(query);
        }
        queries
    }

    /// docs/spec/sync/pages.yaml, Chunked
    pub(crate) fn args(
        args: &SerializedArgs,
        at: usize,
        drawn: &Drawn,
    ) -> RemoteResult<::value::Object> {
        let at = i64::try_from(at).map_err(|_| RemoteError::protocol("a chunk index past i64"))?;
        let Ok(Value::Array(mut array)) = storage::json::value(args.text()) else {
            return Err(RemoteError::protocol("a read's arguments are no array"));
        };
        let (Some(Value::Object(mut args)), true) = (array.pop(), array.is_empty()) else {
            return Err(RemoteError::protocol("a read names one argument object"));
        };
        let Some(Value::Object(request)) = args.get_mut(WIRE_READ_ARGUMENT) else {
            return Err(RemoteError::protocol("a read names no request"));
        };
        request.insert("chunk".to_owned(), Value::Float64(Number::encode(at)));
        request.insert("drawn".to_owned(), drawn.value());
        Ok(args)
    }
}
