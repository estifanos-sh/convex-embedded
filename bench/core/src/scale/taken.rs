//! `taken <pack> [dir]`: docs/spec/queries/watches.yaml, Taken, on the native host loop every iOS,
//! Android and React Native store runs (`host::Host`), over the bench application's pack. The
//! gate is the application thread: the loop's performer posts each turn's application reply to it,
//! as a platform posts a turn to its main or JavaScript thread, and it lands them as every native
//! host does: it counts the mutations it makes and, while one is untaken, holds what it is posted
//! until a turn tells it took the last (`took`), each watch then hearing only its last answer; a
//! loop that tells no `took` is landed as it posts. One offline device shows a note's rich text
//! and writes it whole, as a typist does (docs/spec/fields/base.yaml, Device). It writes `a`,
//! waits until the loop posted the answer holding `a`, which it has not landed, then writes `ab`,
//! and writes the first answer it is handed after that with `c`. The note must end `abc`, and
//! every answer handed after `ab` must hold `b`. Each wait ends on the loop's post; the hang guard
//! bounds it. Beside it, the hold every native host lands through (`cem_hold_*`) must release
//! when the last untaken mutation is unmade, so an update due after its release drops.

use std::ffi::c_void;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Failure, Reply};
use host::abi::c::{
    cem_hold_close, cem_hold_held, cem_hold_land, cem_hold_make, cem_hold_open, cem_hold_release,
    cem_hold_unmake,
};
use host::{Host, Once, Performer, Turn};
use value::{Object, Value};

use super::device::{place, request, schema};
use super::driver::SIGNED_OUT;

const HANG: Duration = Duration::from_secs(20);
const WATCHED: &str = "notes:whole";

/// The application's end of the loop: each turn's application reply, as the loop posted it.
struct Post {
    posted: Sender<Vec<u8>>,
}

impl Performer for Post {
    fn perform(&mut self, turn: Turn) -> Result<(), Failure> {
        if let (_, Some(app)) = turn.split() {
            self.posted.send(app).ok();
        }
        Ok(())
    }

    fn failed(&mut self, failure: &Failure) {
        self.posted.send(Reply::failed(failure)).ok();
    }
}

/// The application thread, landing what the loop posts by the rule every native host keeps.
struct App {
    host: Host,
    posted: Receiver<Vec<u8>>,
    /// Replies posted and not yet read.
    waiting: Vec<Vec<u8>>,
    made: u32,
    taken: u32,
    told: bool,
    behind: Vec<CoreEffect>,
    held: Option<Vec<u8>>,
    watch: u32,
    /// Each text the watch was handed, in order.
    shown: Vec<String>,
    settled: Vec<(u32, CoreAnswer)>,
    replies: u64,
    holds: u64,
    took_bytes: u64,
}

impl App {
    fn give(&mut self, input: CoreInput<'static>) -> Result<u32, String> {
        if matches!(
            &input,
            CoreInput::Call { request, .. } if request.kind == CallKind::Mutation
        ) {
            self.made += 1;
        }
        self.host
            .give(vec![input])
            .map_err(|failure| failure.message)
    }

    fn call(&mut self, kind: CallKind, name: &str, args: &Value) -> Result<u32, String> {
        self.give(CoreInput::Call {
            call: 0,
            request: request(kind, name, args),
        })
    }

    /// The next reply the loop posts, without landing it.
    fn post(&mut self) -> Result<(), String> {
        let reply = self
            .posted
            .recv_timeout(HANG)
            .map_err(|_| "the loop posted nothing past the hang guard".to_owned())?;
        self.waiting.push(reply);
        Ok(())
    }

    /// Lands every reply posted so far, as one platform task does.
    fn land(&mut self) -> Result<(), String> {
        for reply in std::mem::take(&mut self.waiting) {
            self.replies += 1;
            let mut effects = Vec::new();
            Reply::decode(&reply, &mut |input| {
                input.bool()?;
                if input.bool()? {
                    input.f64()?;
                }
                while !input.rest().is_empty() {
                    let before = input.rest().len();
                    let effect = CoreEffect::decode(input)?;
                    if let CoreEffect::Took { writes } = effect {
                        self.took_bytes += (before - input.rest().len()) as u64;
                        self.taken += writes;
                        self.told = true;
                    }
                    effects.push(effect);
                }
                Ok(())
            })
            .map_err(|failure| failure.message)?;
            self.behind.extend(effects);
            if self.told && self.taken < self.made {
                self.holds += 1;
                continue;
            }
            self.hand()?;
        }
        Ok(())
    }

    /// Hands every effect held: each publication lands over the answer held, and the watch hears
    /// only the last.
    fn hand(&mut self) -> Result<(), String> {
        let mut moved = false;
        for effect in std::mem::take(&mut self.behind) {
            match effect {
                CoreEffect::Publish {
                    subscribers,
                    answer,
                    edits,
                    puts,
                    ..
                } if subscribers.contains(&self.watch) => {
                    if let Some(CoreAnswer::Returned { value }) = answer {
                        self.held = Some(value);
                    } else if let (Some(edits), Some(held)) = (edits, &self.held) {
                        self.held = Some(
                            super::edited::apply(held, &edits, &puts.unwrap_or_default())
                                .map_err(|refusal| format!("{refusal:?}"))?,
                        );
                    }
                    moved = true;
                }
                CoreEffect::Settle { call, answer } => self.settled.push((call, answer)),
                _ => {}
            }
        }
        if moved && let Some(text) = self.text() {
            self.shown.push(text);
        }
        Ok(())
    }

    fn text(&self) -> Option<String> {
        let row = Value::decode(self.held.as_ref()?).ok()?;
        match row.get("body")?.get("text")? {
            Value::String(text) => Some(text.clone()),
            _ => None,
        }
    }

    fn answer(&self, call: u32) -> Option<&CoreAnswer> {
        self.settled
            .iter()
            .find(|(settled, _)| *settled == call)
            .map(|(_, answer)| answer)
    }

    /// Lands what the loop posts until `call` settled.
    fn until(&mut self, call: u32) -> Result<CoreAnswer, String> {
        loop {
            if let Some(answer) = self.answer(call) {
                return Ok(answer.clone());
            }
            self.post()?;
            self.land()?;
        }
    }
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(name.to_owned(), value);
    }
    Value::Object(object)
}

fn rich(id: &Value, text: &str) -> Value {
    object(vec![
        ("id", id.clone()),
        (
            "body",
            object(vec![
                ("text", Value::String(text.to_owned())),
                ("marks", Value::Array(Vec::new())),
            ]),
        ),
    ])
}

fn opened(pack: &str, dir: &Path) -> Result<(Host, Receiver<Vec<u8>>, String), String> {
    std::fs::remove_dir_all(dir).ok();
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let placed = place(pack, &dir.join("pack"))?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    {
        let store = storage::EmbeddedStore::open(
            &db,
            "",
            SIGNED_OUT,
            [9; 32],
            crate::KEY,
            super::device::now(1),
        )
        .map_err(|error| error.to_string())?;
        store
            .migration()
            .prepare(&schema(&placed)?)
            .map_err(|error| error.to_string())?;
    }
    let (posted, posts) = mpsc::channel();
    let (opened, opening) = mpsc::channel();
    Host::open(
        db,
        None,
        Some(SIGNED_OUT.to_owned()),
        crate::KEY,
        Box::new(Post { posted }),
        Once::new(
            Box::new(move |host| {
                opened.send(host).ok();
            }),
            || {
                Err(Failure::coded(
                    "EMBEDDED_STORE_ENDED",
                    "the open was dropped",
                ))
            },
        ),
    );
    let host = opening
        .recv_timeout(HANG)
        .map_err(|_| "the store never opened".to_owned())?
        .map_err(|failure| failure.message)?;
    Ok((host, posts, placed.root))
}

fn returned(answer: &CoreAnswer, what: &str) -> Result<Value, String> {
    match answer {
        CoreAnswer::Returned { value } => {
            Value::decode(value).map_err(|_| format!("{what}: no value"))
        }
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => {
            Err(format!("{what} failed: {}", failure.message))
        }
        _ => Err(format!("{what} did not return")),
    }
}

/// The application over a fresh store of `pack`, its functions installed, offline, watching a new
/// note until it shows its empty text: the note's id.
fn watching(pack: &str, dir: &Path) -> Result<(App, Value), String> {
    let (host, posted, root) = opened(pack, dir)?;
    let mut app = App {
        host,
        posted,
        waiting: Vec::new(),
        made: 0,
        taken: 0,
        told: false,
        behind: Vec::new(),
        held: None,
        watch: 0,
        shown: Vec::new(),
        settled: Vec::new(),
        replies: 0,
        holds: 0,
        took_bytes: 0,
    };
    let install = app.give(CoreInput::Install {
        call: 0,
        root,
        files: Vec::new(),
        icu: None,
        key: None,
        cache: None,
    })?;
    app.give(CoreInput::Jobs { local: true })?;
    app.give(CoreInput::Network { online: false })?;
    if let CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } = app.until(install)? {
        return Err(format!("install: {}", failure.message));
    }
    let create = app.call(CallKind::Mutation, "notes:create", &object(Vec::new()))?;
    let id = returned(&app.until(create)?, "notes:create")?;
    app.watch = app.give(CoreInput::Watch {
        watch: 0,
        provider: 0,
        request: request(CallKind::Query, WATCHED, &object(vec![("id", id.clone())])),
        hosted: false,
    })?;
    while app.shown.last().is_none_or(|text| !text.is_empty()) {
        app.post()?;
        app.land()?;
    }
    Ok((app, id))
}

/// Whether a reply the loop posted and the application has not landed publishes an answer.
fn publishes(reply: &[u8]) -> bool {
    let mut found = false;
    Reply::decode(reply, &mut |input| {
        input.bool()?;
        if input.bool()? {
            input.f64()?;
        }
        while !input.rest().is_empty() {
            found |= matches!(CoreEffect::decode(input)?, CoreEffect::Publish { .. });
        }
        Ok(())
    })
    .ok();
    found
}

fn typed(pack: &str, dir: &Path) -> Result<bool, String> {
    let (mut app, id) = watching(pack, dir)?;
    let first = app.call(CallKind::Mutation, "notes:write", &rich(&id, "a"))?;
    let posted = app.replies;
    while !app.waiting.iter().any(|reply| publishes(reply)) {
        app.post()?;
    }
    let second = app.call(CallKind::Mutation, "notes:write", &rich(&id, "ab"))?;
    let after = app.shown.len();
    app.land()?;
    while app.shown.len() == after {
        app.post()?;
        app.land()?;
    }
    let read = app.shown[after].clone();
    let keystroke = app.call(
        CallKind::Mutation,
        "notes:write",
        &rich(&id, &format!("{read}c")),
    )?;
    for call in [first, second, keystroke] {
        returned(&app.until(call)?, "notes:write")?;
    }
    let handed = &app.shown[after..];
    let lacking = handed.iter().filter(|text| !text.contains('b')).count();
    let ended = app.shown.last().cloned().unwrap_or_default();
    println!(
        "H8 host taken: handed [{}] after `ab`, {lacking} of {} lack `b`, ends \"{ended}\"; \
         {} replies landed from `a`'s answer on, {} of them held; `took` {} bytes over {} mutations ({} told)",
        handed.join(", "),
        handed.len(),
        app.replies - posted,
        app.holds,
        app.took_bytes,
        app.made,
        app.taken,
    );
    let (stopped, stopping) = mpsc::channel();
    app.host.close(Once::new(
        Box::new(move |closed| {
            stopped.send(closed).ok();
        }),
        || Ok(()),
    ));
    stopping.recv_timeout(HANG).ok();
    let lost = u64::from(ended != "abc");
    for (name, unit, count) in [
        (
            "answers handed after a later write that lack it",
            "answers",
            u64::try_from(lacking).unwrap_or(u64::MAX),
        ),
        ("notes not ending as typed", "notes", lost),
    ] {
        println!(
            "{}",
            super::gate(
                "Taken",
                name,
                unit,
                (1, 1),
                (count, count),
                "= 0",
                count == 0
            )
        );
    }
    Ok(lacking == 0 && lost == 0)
}

/// docs/spec/sync/peers.yaml, Members: a session handle the application opens on a fresh store,
/// nobody signed in, under the number 0 the loop numbers as every call's, is answered.
fn session(pack: &str, dir: &Path) -> Result<bool, String> {
    let (mut app, _) = watching(pack, dir)?;
    let call = app.give(CoreInput::Session {
        call: 0,
        open: true,
    })?;
    let answered = matches!(app.until(call), Ok(CoreAnswer::Done));
    let (stopped, stopping) = mpsc::channel();
    app.host.close(Once::new(
        Box::new(move |closed| {
            stopped.send(closed).ok();
        }),
        || Ok(()),
    ));
    stopping.recv_timeout(HANG).ok();
    let count = u64::from(answered);
    println!(
        "{}",
        super::gate(
            "Members",
            &format!("a session opened before sign-in, numbered {call}, is answered"),
            "answers",
            (1, 1),
            (count, count),
            "= 1",
            answered
        )
    );
    Ok(answered)
}

extern "C" fn unhanded(_: *mut c_void) {}

extern "C" fn unreleased(_: *mut c_void, _: bool) {}

/// docs/spec/mutations/optimistic.yaml, Native: a mutation settled while another is untaken leaves
/// its update due until the hold's next release. When the other is unmade before the store takes
/// it, the hold releases, so the count moves past the one the update is due after.
fn unmade() -> bool {
    let hold = cem_hold_open();
    let mut at = 0;
    cem_hold_make(hold, &mut at);
    cem_hold_make(hold, &mut at);
    // SAFETY: a count of 0 reads neither slice.
    unsafe {
        cem_hold_land(
            hold,
            false,
            0,
            1,
            std::ptr::null(),
            std::ptr::null(),
            0,
            unhanded,
            unreleased,
        );
    }
    let (mut due, mut after) = (0, 0);
    let holding = cem_hold_held(hold, &mut due);
    if cem_hold_unmake(hold) {
        cem_hold_release(hold);
    }
    let still = cem_hold_held(hold, &mut after);
    cem_hold_close(hold);
    let released = holding && !still && after > due;
    println!(
        "{}",
        super::gate(
            "Native",
            "a hold whose last untaken mutation is unmade releases past its due update",
            "releases",
            (1, 1),
            (after.wrapping_sub(due), after.wrapping_sub(due)),
            "= 1",
            released
        )
    );
    released
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale taken <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("taken-host"),
        std::path::PathBuf::from,
    );
    let unmade = unmade();
    let gated = typed(pack, &dir).and_then(|typed| Ok(session(pack, &dir)? && typed && unmade));
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("H8 host taken: {error}");
            ExitCode::FAILURE
        }
    }
}
