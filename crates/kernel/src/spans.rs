//! docs/spec/sync/status.yaml, Emitted

use std::collections::BTreeMap;

use binding::{
    CallKind, CallRequest, CoreEffect, CoreInput, Failure, ReplicationPhase, Settlement, Span,
    SpanAttribute, SpanEvent, SpanPhase, SpanValue, Status, Tick, TickEvent, WatchChange, Writer,
};
use value::Time;

use crate::calls::CallId;
use crate::quoted::Recorded;

/// docs/spec/sync/status.yaml, Observed
#[derive(Default)]
pub(crate) enum Spans {
    #[default]
    Off,
    On(Box<Traced>),
}

impl Spans {
    pub(crate) fn observe(&mut self, now: Time, on: bool) {
        match (on, &*self) {
            (false, _) => *self = Self::Off,
            (true, Self::Off) => *self = Self::On(Box::new(Traced::new(now))),
            (true, Self::On(_)) => {}
        }
    }

    pub(crate) fn at(&mut self, now: Time) {
        if let Self::On(traced) = self {
            traced.now = now.wall_ms();
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Traced
pub(crate) struct Traced {
    /// docs/spec/runtime/kernel.yaml, Traced; docs/spec/sync/status.yaml, Emitted
    now: f64,
    next: u32,
    calls: BTreeMap<CallId, Called>,
    mutations: BTreeMap<String, Open>,
    watches: BTreeMap<u32, Open>,
    links: BTreeMap<u32, Link>,
    connect: Connect,
    drain: Drain,
    push: Push,
}

impl Traced {
    fn new(now: Time) -> Self {
        Self {
            now: now.wall_ms(),
            next: 0,
            calls: BTreeMap::new(),
            mutations: BTreeMap::new(),
            watches: BTreeMap::new(),
            links: BTreeMap::new(),
            connect: Connect::Up,
            drain: Drain::Empty,
            push: Push::Idle,
        }
    }
}

/// docs/spec/sync/status.yaml, Emitted
enum Called {
    Open(Open),
    Applied(String),
}

struct Open {
    id: u32,
    parent: Option<u32>,
    name: &'static str,
    start: f64,
    attributes: Vec<SpanAttribute>,
    events: Vec<SpanEvent>,
}

/// docs/spec/sync/status.yaml, Phase
#[derive(Default)]
enum Connect {
    #[default]
    Up,
    Down(Open),
}

/// docs/spec/sync/status.yaml, Phase
#[derive(Default)]
enum Drain {
    #[default]
    Empty,
    Queued {
        open: Open,
        sent: u32,
        accepted: u32,
    },
}

/// docs/spec/sync/status.yaml, Phase
#[derive(Default)]
enum Push {
    #[default]
    Idle,
    Sent {
        open: Open,
        sent: u32,
        accepted: u32,
        failed: u32,
    },
}

struct Link {
    open: Open,
    received: u32,
    frames: u32,
    sent: u32,
    transmits: u32,
}

/// docs/spec/runtime/kernel.yaml, Traced
pub(crate) struct Trace<'a> {
    pub(crate) traced: &'a mut Traced,
    pub(crate) out: &'a mut Writer<'static>,
}

fn text(key: &str, value: &str) -> SpanAttribute {
    SpanAttribute {
        key: key.to_owned(),
        value: SpanValue::Text {
            value: value.to_owned(),
        },
    }
}

fn number(key: &str, value: impl Into<f64>) -> SpanAttribute {
    SpanAttribute {
        key: key.to_owned(),
        value: SpanValue::Number {
            value: value.into(),
        },
    }
}

fn texts(key: &str, value: &[String]) -> SpanAttribute {
    SpanAttribute {
        key: key.to_owned(),
        value: SpanValue::Texts {
            value: value.to_vec(),
        },
    }
}

fn flag(key: &str, value: bool) -> SpanAttribute {
    SpanAttribute {
        key: key.to_owned(),
        value: SpanValue::Flag { value },
    }
}

impl Trace<'_> {
    fn emit(&mut self, span: Span) {
        super::outbox::sized(&CoreEffect::Span { span }, self.out);
    }

    fn open(
        &mut self,
        name: &'static str,
        parent: Option<u32>,
        attributes: Vec<SpanAttribute>,
    ) -> Open {
        let traced = &mut *self.traced;
        traced.next = traced.next.wrapping_add(1);
        let open = Open {
            id: traced.next,
            parent,
            name,
            start: traced.now,
            attributes,
            events: Vec::new(),
        };
        self.emit(Span {
            id: open.id,
            parent,
            name: name.to_owned(),
            start: open.start,
            attributes: open.attributes.clone(),
            phase: SpanPhase::Open,
        });
        open
    }

    fn close(
        &mut self,
        mut open: Open,
        attributes: Vec<SpanAttribute>,
        recorded: Option<Recorded>,
    ) {
        open.attributes.extend(attributes);
        let end = self.traced.now;
        self.emit(Span {
            id: open.id,
            parent: open.parent,
            name: open.name.to_owned(),
            start: open.start,
            attributes: open.attributes,
            phase: match recorded {
                None => SpanPhase::Closed {
                    end,
                    events: open.events,
                },
                Some(recorded) => SpanPhase::Failed {
                    end,
                    events: open.events,
                    failure: recorded.failure(),
                },
            },
        });
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    fn whole(
        &mut self,
        name: &'static str,
        attributes: Vec<SpanAttribute>,
        events: Vec<SpanEvent>,
    ) {
        let traced = &mut *self.traced;
        traced.next = traced.next.wrapping_add(1);
        let (id, now) = (traced.next, traced.now);
        self.emit(Span {
            id,
            parent: None,
            name: name.to_owned(),
            start: now,
            attributes,
            phase: SpanPhase::Closed { end: now, events },
        });
    }

    fn event(&self, name: &str, attributes: Vec<SpanAttribute>) -> SpanEvent {
        SpanEvent {
            name: name.to_owned(),
            at: self.traced.now,
            attributes,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn call(&mut self, call: CallId, request: &CallRequest) {
        let name = match request.kind {
            CallKind::Query => "client.query",
            CallKind::Mutation => "client.mutation",
            CallKind::Action => "client.action",
        };
        let open = self.open(name, None, vec![text("function", &request.name)]);
        self.traced.calls.insert(call, Called::Open(open));
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn applied(&mut self, call: CallId, mutation: &str) {
        let Some(Called::Open(mut open)) = self.traced.calls.remove(&call) else {
            return;
        };
        let applied = self.event("applied", Vec::new());
        open.events.push(applied);
        open.attributes.push(text("mutation", mutation));
        self.traced.mutations.insert(mutation.to_owned(), open);
        self.traced
            .calls
            .insert(call, Called::Applied(mutation.to_owned()));
    }

    /// docs/spec/sync/status.yaml, Emitted
    pub(crate) fn forwarded(&mut self, call: CallId, refusal: &str) {
        let forwarded = self.event("forwarded", vec![text("refusal", refusal)]);
        if let Some(Called::Open(open)) = self.traced.calls.get_mut(&call) {
            open.events.push(forwarded);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn settled(&mut self, call: CallId, recorded: Option<Recorded>) {
        match self.traced.calls.remove(&call) {
            Some(Called::Open(open)) => self.close(open, Vec::new(), recorded),
            Some(Called::Applied(mutation)) => {
                let settled = self.event("settled", Vec::new());
                if let Some(open) = self.traced.mutations.get_mut(&mutation) {
                    open.events.push(settled);
                }
            }
            None => {}
        }
    }

    pub(crate) fn watch(&mut self, subscriber: u32, request: &CallRequest, hosted: bool) {
        let open = self.open(
            "query.load",
            None,
            vec![text("function", &request.name), flag("hosted", hosted)],
        );
        if let Some(replaced) = self.traced.watches.insert(subscriber, open) {
            self.close(replaced, vec![flag("abandoned", true)], None);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn published(&mut self, subscriber: u32, answered: bool) {
        if !answered {
            return;
        }
        if let Some(open) = self.traced.watches.remove(&subscriber) {
            self.close(open, Vec::new(), None);
        }
    }

    pub(crate) fn unwatched(&mut self, subscriber: u32) {
        if let Some(open) = self.traced.watches.remove(&subscriber) {
            self.close(open, vec![flag("abandoned", true)], None);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn committed(&mut self, source: &str, change: &WatchChange) {
        let attributes = vec![
            text("source", source),
            number("rows", u32::try_from(change.rows.len()).unwrap_or(u32::MAX)),
            texts("tables", &change.tables),
        ];
        self.whole("store.commit", attributes, Vec::new());
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    fn deployed(&mut self, settlement: &Settlement) {
        let Some(open) = self.traced.mutations.remove(&settlement.mutation_id) else {
            return;
        };
        let applied = matches!(settlement.outcome, binding::Outcome::Applied);
        let recorded = (!applied).then(|| {
            Recorded::Whole(Failure {
                code: settlement.code.clone(),
                refusal: settlement.refusal.clone(),
                message: settlement.cause.as_ref().map_or_else(
                    || settlement.code.clone().unwrap_or_default(),
                    |cause| cause.message.clone(),
                ),
                name: None,
                data: None,
                path: None,
            })
        });
        self.close(
            open,
            vec![
                text("outcome", if applied { "applied" } else { "rejected" }),
                number("hosted_ms", settlement.hosted_ms),
                number("rows", settlement.rows),
                texts(
                    "revisions",
                    &settlement
                        .retained_revisions
                        .iter()
                        .map(|reroot| reroot.archived_rev_id.clone())
                        .collect::<Vec<_>>(),
                ),
            ],
            recorded,
        );
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn tick(&mut self, tick: &Tick, reconnected: bool, hosted: &[remote::Hosted]) {
        let mut events = Vec::new();
        for event in &tick.events {
            match event {
                TickEvent::Settlement { settlement } => self.deployed(settlement),
                TickEvent::Refusal { refusal } => {
                    let cause = refusal.message.as_deref().unwrap_or_default();
                    events.push(self.event(
                        "refused",
                        vec![
                            text("result", &refusal.result_cache_key),
                            text("cause", cause),
                        ],
                    ));
                }
                TickEvent::Revision { reroot, cause } => events.push(self.event(
                    "retained",
                    vec![
                        text("table", &reroot.table),
                        text("id", &reroot.local_document_id),
                        text("rev", &reroot.archived_rev_id),
                        text("cause", cause),
                    ],
                )),
                TickEvent::Result { .. }
                | TickEvent::Diagnostic { .. }
                | TickEvent::PushError { .. } => {}
            }
        }
        let pending = tick.pending.as_ref();
        let queued = pending.map_or_default(|pending| pending.mutations);
        let inflight = pending.map_or_default(|pending| pending.inflight);
        let mut attributes = vec![
            number("pull.attempted", tick.pull_attempted),
            number("pull.changes", tick.pull_changes_applied),
            number("pull.snapshots", tick.pull_snapshots),
            number("pull.diagnostics", tick.pull_diagnostics),
            number("push.attempted", tick.push_attempted),
            number("push.accepted", tick.push_accepted),
            number("push.rebases", tick.push_rebases),
            number("push.failed", tick.push_failed),
            number("rows_applied", tick.rows_applied),
            number("rows_changed", tick.rows_changed),
            number("received", tick.received),
            number("sent", tick.sent),
            number("pushed", tick.pushed),
            number("store.jobs", tick.store_jobs),
            number("stale", tick.stale),
            number("hosted.push_ms_max", tick.push_hosted_ms_max),
            flag("reconnected", reconnected),
        ];
        if let Some(cause) = tick.events.iter().rev().find_map(|event| match event {
            TickEvent::Diagnostic { cause } => Some(cause.message.as_str()),
            _ => None,
        }) {
            attributes.push(text("error", cause));
        }
        if let Some(cause) = tick.events.iter().find_map(|event| match event {
            TickEvent::PushError { cause } => Some(cause.clone()),
            // docs/spec/sync/link.yaml, Failed
            TickEvent::Settlement { settlement } => settlement.cause.as_ref().map(stated),
            _ => None,
        }) {
            attributes.push(text("push.error", &cause));
        }
        if let Some(pending) = pending {
            attributes.extend([
                number("queued.inflight", pending.inflight),
                number("queued.mutations", pending.mutations),
                number("queued.settlements", pending.settlements),
                number("queued.uploads", pending.uploads),
                number("queued.scope", pending.scope),
            ]);
            if let Some(paused) = pending.paused {
                let paused = match paused {
                    remote::Paused::Token => "token",
                    remote::Paused::Identity => "identity",
                };
                attributes.push(text("queued.paused", paused));
            }
        }
        attributes.push(texts("changed_tables", &tick.tables));
        self.whole("remote.tick", attributes, events);
        if !tick.tables.is_empty() {
            self.committed(
                "remote",
                &WatchChange {
                    tables: tick.tables.clone(),
                    rows: Vec::new(),
                },
            );
        }
        self.drain(tick, reconnected, queued, inflight);
        self.push(tick, inflight, hosted);
    }

    fn drain(&mut self, tick: &Tick, reconnected: bool, queued: u32, inflight: u32) {
        let drain = std::mem::take(&mut self.traced.drain);
        self.traced.drain = match drain {
            Drain::Empty if reconnected && queued + inflight > 0 => Drain::Queued {
                open: self.open(
                    "remote.drain",
                    None,
                    vec![number("queued", queued + inflight)],
                ),
                sent: tick.push_attempted,
                accepted: tick.push_accepted,
            },
            Drain::Empty => Drain::Empty,
            Drain::Queued {
                mut open,
                sent,
                accepted,
            } => {
                if reconnected {
                    let event = self.event("reconnected", vec![number("queued", queued)]);
                    open.events.push(event);
                }
                let sent = sent + tick.push_attempted;
                let accepted = accepted + tick.push_accepted;
                if queued + inflight == 0 {
                    self.close(
                        open,
                        vec![number("pushes", sent), number("accepted", accepted)],
                        None,
                    );
                    Drain::Empty
                } else {
                    Drain::Queued {
                        open,
                        sent,
                        accepted,
                    }
                }
            }
        };
    }

    fn push(&mut self, tick: &Tick, inflight: u32, hosted: &[remote::Hosted]) {
        let parent = match &self.traced.drain {
            Drain::Queued { open, .. } => Some(open.id),
            Drain::Empty => None,
        };
        let push = std::mem::take(&mut self.traced.push);
        let (open, sent, accepted, failed) = match push {
            Push::Idle if tick.push_attempted == 0 => return,
            Push::Idle => (
                self.open("remote.push", parent, Vec::new()),
                tick.push_attempted,
                tick.push_accepted,
                tick.push_failed,
            ),
            Push::Sent {
                open,
                sent,
                accepted,
                failed,
            } => (
                open,
                sent + tick.push_attempted,
                accepted + tick.push_accepted,
                failed + tick.push_failed,
            ),
        };
        for each in hosted {
            self.hosted(open.id, each);
        }
        if inflight == 0 && accepted + failed > 0 {
            self.close(
                open,
                vec![
                    number("sent", sent),
                    number("accepted", accepted),
                    number("failed", failed),
                ],
                None,
            );
        } else {
            self.traced.push = Push::Sent {
                open,
                sent,
                accepted,
                failed,
            };
        }
    }

    /// docs/spec/runtime/kernel.yaml, Traced; docs/spec/sync/status.yaml, Hosted
    fn hosted(&mut self, parent: u32, hosted: &remote::Hosted) {
        let total = hosted
            .segments
            .iter()
            .find(|(name, _)| name == "call")
            .map_or_else(
                || hosted.segments.iter().map(|(_, ms)| ms).sum(),
                |(_, ms)| *ms,
            );
        let end = self.traced.now;
        let start = end - total;
        let id = self.closed(
            "remote.push.hosted".to_owned(),
            parent,
            (start, end),
            vec![
                number("read", u32::try_from(hosted.read).unwrap_or(u32::MAX)),
                number("written", u32::try_from(hosted.written).unwrap_or(u32::MAX)),
                number(
                    "contexts",
                    u32::try_from(hosted.contexts).unwrap_or(u32::MAX),
                ),
            ],
        );
        let mut laid: Vec<(&str, u32, f64)> = Vec::new();
        let mut at = start;
        for (name, ms) in hosted.segments.iter().filter(|(name, _)| name != "call") {
            let within = name
                .rsplit_once('.')
                .and_then(|(parent, _)| laid.iter_mut().find(|(laid, ..)| *laid == parent));
            let (owner, from) = if let Some((_, owner, cursor)) = within {
                let from = *cursor;
                *cursor += ms;
                (*owner, from)
            } else {
                let from = at;
                at += ms;
                (id, from)
            };
            let child = self.closed(format!("push.{name}"), owner, (from, from + ms), Vec::new());
            laid.push((name, child, from));
        }
        if at < end {
            self.closed("push.other".to_owned(), id, (at, end), Vec::new());
        }
    }

    fn closed(
        &mut self,
        name: String,
        parent: u32,
        (start, end): (f64, f64),
        attributes: Vec<SpanAttribute>,
    ) -> u32 {
        let traced = &mut *self.traced;
        traced.next = traced.next.wrapping_add(1);
        let id = traced.next;
        self.emit(Span {
            id,
            parent: Some(parent),
            name,
            start,
            attributes,
            phase: SpanPhase::Closed {
                end,
                events: Vec::new(),
            },
        });
        id
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn status(&mut self, status: &Status) {
        let online = matches!(status.phase, ReplicationPhase::Online);
        let connect = std::mem::take(&mut self.traced.connect);
        self.traced.connect = match (connect, online) {
            (Connect::Up, false) => Connect::Down(self.open("remote.connect", None, Vec::new())),
            (Connect::Down(open), true) => {
                self.close(
                    open,
                    vec![
                        number("retries", status.connection_retries),
                        number("connections", status.connection_count),
                    ],
                    None,
                );
                Connect::Up
            }
            (connect, _) => connect,
        };
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn peer(&mut self, input: &CoreInput<'_>) {
        match input {
            CoreInput::Linked { link, dialed, .. } => {
                let open = self.open("peer.link", None, vec![flag("dialed", *dialed)]);
                if let Some(replaced) = self.traced.links.insert(
                    *link,
                    Link {
                        open,
                        received: 0,
                        frames: 0,
                        sent: 0,
                        transmits: 0,
                    },
                ) {
                    self.unlink(replaced, "replaced");
                }
            }
            CoreInput::Received { link, bytes, .. } => {
                if let Some(held) = self.traced.links.get_mut(link) {
                    held.received = held
                        .received
                        .saturating_add(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
                    held.frames += 1;
                }
            }
            CoreInput::Unlinked { link, ended } => {
                if let Some(held) = self.traced.links.remove(link) {
                    self.unlink(held, ended);
                }
            }
            _ => {}
        }
    }

    /// docs/spec/runtime/kernel.yaml, Traced
    pub(crate) fn transmitted(&mut self, link: u32, bytes: usize) {
        if let Some(held) = self.traced.links.get_mut(&link) {
            held.sent = held
                .sent
                .saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX));
            held.transmits += 1;
        }
    }

    fn unlink(&mut self, link: Link, ended: &str) {
        self.close(
            link.open,
            vec![
                number("received.bytes", link.received),
                number("received.frames", link.frames),
                number("sent.bytes", link.sent),
                number("sent.frames", link.transmits),
                text("ended", ended),
            ],
            None,
        );
    }
}

/// docs/spec/sync/link.yaml, Failed
fn stated(cause: &remote::RemoteMutationCause) -> String {
    match &cause.code {
        Some(code) if *code != cause.message => format!("{code}: {}", cause.message),
        _ => cause.message.clone(),
    }
}
