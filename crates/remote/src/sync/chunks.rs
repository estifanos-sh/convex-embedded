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

/// docs/spec/sync/pages.yaml, Chunked
struct Chunk {
    text: String,
    chunks: usize,
    digest: String,
    drawn: Option<Drawn>,
}

impl Chunk {
    /// docs/spec/sync/pages.yaml, Chunked
    fn decode(answer: &Returned, at: usize) -> RemoteResult<Self> {
        let fields = Spans::exact(
            answer.bytes(),
            "read chunk",
            &["text", "chunk", "chunks", "digest", "drawn"],
        )?;
        let count = |name| {
            usize::try_from(fields.count(name)?).map_err(|_| fields.invalid(name, "a count"))
        };
        if count("chunk")? != at {
            return Err(fields.invalid("chunk", "the index it was asked"));
        }
        let chunks = count("chunks")?;
        if !(1..=Chunks::most()).contains(&chunks) {
            return Err(fields.invalid("chunks", "a count Convex's limits allow"));
        }
        let drawn = fields.present("drawn").map(Drawn::decode).transpose()?;
        if chunks > 1 && drawn.is_none() {
            return Err(fields.invalid("drawn", "a seed and clock for more than one chunk"));
        }
        Ok(Self {
            text: fields.string("text")?,
            chunks,
            digest: fields.string("digest")?,
            drawn,
        })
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
    Landed {
        chunks: usize,
        digest: String,
        drawn: Option<Drawn>,
    },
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
    fn named(&self) -> Option<(usize, &str, &Option<Drawn>)> {
        match self {
            Self::Held(chunk) => Some((chunk.chunks, &chunk.digest, &chunk.drawn)),
            Self::Landed {
                chunks,
                digest,
                drawn,
            } => Some((*chunks, digest, drawn)),
            Self::Asked | Self::Failed(_) | Self::Bad(_) => None,
        }
    }
    fn let_go(&mut self) {
        if let Self::Held(chunk) = self {
            *self = Self::Landed {
                chunks: chunk.chunks,
                digest: std::mem::take(&mut chunk.digest),
                drawn: chunk.drawn.clone(),
            };
        }
    }
}
enum Says {
    Wait,
    Refused(String),
    Failed(FunctionResult),
    Agree(usize, String, Option<Drawn>),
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
            Some((count, digest, drawn)) => Self::Agree(count, digest.to_owned(), drawn.clone()),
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

    fn count(&self) -> usize {
        match self {
            Self::Own(_) => 1,
            Self::Set(set) => set.len(),
        }
    }

    fn queries(&self) -> Vec<QueryId> {
        match self {
            Self::Own(_) => Vec::new(),
            Self::Set(set) => set.iter().map(|(query, _)| *query).collect(),
        }
    }

    /// docs/spec/sync/pages.yaml, Chunked
    /// docs/spec/sync/pages.yaml, Chunked
    fn joined(&self, count: usize, digest: &str) -> RemoteResult<Returned> {
        let mut text = String::new();
        for slot in self.slots().take(count) {
            if let Slot::Held(chunk) = slot {
                text.push_str(&chunk.text);
            }
        }
        if value::Hex::encode(&value::Domain::CHUNK.hash(text.as_bytes())) != digest {
            return Err(RemoteError::protocol(
                "a read's chunks spell a text their digest does not name",
            ));
        }
        Returned::read(&text)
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
pub(crate) type Together<'a> =
    dyn FnMut(QueryId, usize, Option<&Drawn>) -> RemoteResult<Vec<QueryId>> + 'a;

impl Chunks {
    /// docs/spec/sync/pages.yaml, Chunked
    #[must_use]
    pub(crate) fn most() -> usize {
        let empty = Value::Object(::value::Object::from([
            ("text".to_owned(), Value::String(String::new())),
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
                Says::Refused(why) => {
                    held.shown = Shown::Refused;
                    Said::Lands(Self::refused(&RemoteError::protocol(&why)))
                }
                Says::Failed(failed) => {
                    held.shown = Shown::Failed;
                    Said::Lands(failed)
                }
                Says::Agree(count, digest, drawn) => {
                    let count_held = count == held.phase.count();
                    let all = held.phase.slots().all(|slot| matches!(slot, Slot::Held(_)));
                    let kept = held
                        .phase
                        .slots()
                        .all(|slot| matches!(slot, Slot::Landed { .. }))
                        && (held.shown == Shown::Landed(digest.clone())
                            || held.shown == Shown::Refused);
                    let first =
                        held.phase.slots().next().is_some_and(
                            |slot| matches!(slot, Slot::Held(chunk) if chunk.chunks == 1),
                        );
                    if count_held && kept {
                        Said::Stands
                    } else if count_held && all || count == 1 && first {
                        let says = match held.phase.joined(count, &digest) {
                            Ok(_) if held.shown == Shown::Landed(digest.clone()) => Said::Stands,
                            Ok(whole) => {
                                held.shown = Shown::Landed(digest.clone());
                                Said::Lands(FunctionResult::Value(whole))
                            }
                            Err(error) => {
                                held.shown = Shown::Refused;
                                Said::Lands(Self::refused(&error))
                            }
                        };
                        if count == 1 {
                            dropped.extend(held.phase.queries());
                            held.phase = Phase::Own(Slot::Landed {
                                chunks: 1,
                                digest,
                                drawn,
                            });
                        } else if let Phase::Set(set) = &mut held.phase {
                            for (_, slot) in set {
                                slot.let_go();
                            }
                        }
                        says
                    } else {
                        match together(read, count, drawn.as_ref()) {
                            Ok(queries) => {
                                dropped.extend(held.phase.queries());
                                for (at, query) in queries.iter().enumerate() {
                                    self.of.insert(*query, (read, at));
                                }
                                held.phase = Phase::Set(
                                    queries
                                        .into_iter()
                                        .map(|query| (query, Slot::Asked))
                                        .collect(),
                                );
                                Said::Waits
                            }
                            Err(error) => {
                                held.shown = Shown::Refused;
                                Said::Lands(Self::refused(&error))
                            }
                        }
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
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn unseeded() -> RemoteError {
        RemoteError::protocol("a read of more than one chunk names no seed")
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
