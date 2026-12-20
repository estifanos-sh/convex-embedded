//! `heavy <pack> <socket> [dir]`: the reads check's `heavy` stage (`packages/embedded/bench/reads.ts`)
//! in process, over the deployment's own code: the core speaks to the bench application's
//! deployment behind one sync socket (`packages/embedded/bench/oracle/socket.ts`, run as `node
//! <socket>`), whose `embedded:push` replays the device's records and whose `embedded:pull` answers
//! its reads. Cut, the device writes `n` rows (`reads:bulk`, 100 a call) and runs a query taking
//! them; raised, its pushes settle, then it watches the same query hosted: the watch must be
//! handed the deployment's count (docs/spec/queries/watches.yaml, Online; Principle 4), at 210
//! and 2,100 rows.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};

/// Which mutations' responses [`Socket::answering_late`] keeps back, by their request's kind, and
/// the responses it kept.
type Late<'a> = (&'a dyn Fn(&str) -> bool, &'a mut Vec<CoreInput<'static>>);

/// The rows one `reads:bulk` call inserts.
const BATCH: u32 = 100;
/// The exchanges the core and the socket may trade before the gate calls the run unquiet.
const ROUNDS: usize = 10_000;
/// The session [`Socket::read`] speaks for, no device core's.
const READER: u32 = u32::MAX;

/// The deployment's socket: the process running it, and the frames the core sent it by type.
pub(super) struct Socket {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    current: u32,
    pub(super) sent: BTreeMap<String, u64>,
    /// The frames the core sent and the deployment answered, in order, kept only for a gate that
    /// reads them.
    pub(super) heard: Option<Vec<String>>,
    /// The documents the last [`Self::write`]'s transaction read and wrote, as the deployment
    /// counted them.
    pub(super) spent: Option<(u64, u64)>,
    /// The close the last exchange answered instead of frames: its code and reason.
    closed: Option<(u32, String)>,
    /// The sockets the deployment closed, each with the reason its close named.
    pub(super) closes: Vec<String>,
    /// The code and message of each `embedded:push` the deployment failed, in order.
    pub(super) failed: Vec<String>,
    /// Whether the transition to a mutation's commit is handed before the mutation's response, as
    /// Convex's sync worker sends one when a query the commit invalidated reran before the
    /// mutation's own answer reached it.
    pub(super) early: bool,
    /// What the deployment answered that [`Self::framed`] has not handed the core yet.
    queued: std::collections::VecDeque<CoreInput<'static>>,
    /// Whether the last frame [`Self::framed`] handed was a mutation's response.
    responded: bool,
    /// The deployment's session every line speaks for, one a device core, and the socket each
    /// other session's core last connected.
    session: u32,
    seated: BTreeMap<u32, u32>,
    /// Whether each page answer the deployment sends carries its first changed row twice, as the
    /// live checks' tamper (`packages/embedded/bench/linear/tamper.ts`, `rows`) breaks it, and the
    /// answers broken so.
    pub(super) breaks: bool,
    pub(super) tampered: u64,
    /// The sessions whose socket the deployment sends no `Transition` on, as Convex's sync worker
    /// sends none while it retries a query update that fell out of retention, still answering
    /// every mutation and ping; until that session's socket reopens.
    pub(super) stalled: std::collections::BTreeSet<u32>,
}

impl Socket {
    pub(super) fn open(program: &str) -> Result<Self, String> {
        Self::serving(program, "bench", 0)
    }

    /// The socket over `application`'s deployment (`socket.ts`, `APPLICATIONS`): `bench`, or the
    /// notes demo's own functions, `notes`, drawing every random value from `entropy`.
    pub(super) fn serving(program: &str, application: &str, entropy: u64) -> Result<Self, String> {
        let mut child = Command::new("node")
            .arg(program)
            .arg(application)
            .arg(entropy.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| format!("node {program}: {error}"))?;
        let input = child.stdin.take().ok_or("the socket has no stdin")?;
        let output = BufReader::new(child.stdout.take().ok_or("the socket has no stdout")?);
        Ok(Self {
            child,
            input,
            output,
            current: 0,
            sent: BTreeMap::new(),
            heard: None,
            spent: None,
            closed: None,
            closes: Vec::new(),
            failed: Vec::new(),
            early: false,
            queued: std::collections::VecDeque::new(),
            responded: false,
            session: 0,
            seated: BTreeMap::new(),
            breaks: false,
            tampered: 0,
            stalled: std::collections::BTreeSet::new(),
        })
    }

    /// Speaks for session `session` from here on, a device core of its own beside the others on
    /// the one deployment: each is handed only its own session's transitions.
    pub(super) fn seat(&mut self, session: u32) {
        self.seated.insert(self.session, self.current);
        self.session = session;
        self.current = self.seated.get(&session).copied().unwrap_or(u32::MAX);
    }

    fn line(&mut self, line: &str) -> Result<serde_json::Value, String> {
        let mut asked: serde_json::Value =
            serde_json::from_str(line).map_err(|error| error.to_string())?;
        asked["session"] = self.session.into();
        writeln!(self.input, "{asked}").map_err(|error| error.to_string())?;
        let mut answer = String::new();
        self.output
            .read_line(&mut answer)
            .map_err(|error| error.to_string())?;
        serde_json::from_str(&answer).map_err(|error| format!("the socket answered {error}"))
    }

    /// The scheduled jobs the deployment ran so far, by function name.
    pub(super) fn ran(&mut self) -> Result<BTreeMap<String, u64>, String> {
        let answer = self.line(r#"{"ran":true}"#)?;
        Ok(answer["ran"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, runs)| runs.as_u64().map(|runs| (name.clone(), runs)))
            .collect())
    }

    /// The scheduled jobs the deployment ran so far, and the documents they read and wrote.
    pub(super) fn jobs(&mut self) -> Result<(u64, u64, u64), String> {
        let answer = self.line(r#"{"ran":true}"#)?;
        let count = |key: &str| answer["jobs"][key].as_u64().unwrap_or(0);
        Ok((count("runs"), count("read"), count("written")))
    }

    /// The documents the deployment's scheduled jobs of function `name` read and wrote so far.
    pub(super) fn spent(&mut self, name: &str) -> Result<(u64, u64), String> {
        let answer = self.line(r#"{"ran":true}"#)?;
        let count = |key: &str| answer["jobs"]["spent"][name][key].as_u64().unwrap_or(0);
        Ok((count("read"), count("written")))
    }

    /// The jobs the deployment's releases ran whose reads an earlier job of the same release wrote
    /// into, each one Convex, running a release's jobs at once, would retry, by function name.
    pub(super) fn conflicted(&mut self) -> Result<BTreeMap<String, u64>, String> {
        let answer = self.line(r#"{"ran":true}"#)?;
        Ok(answer["jobs"]["conflicted"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, runs)| runs.as_u64().map(|runs| (name.clone(), runs)))
            .collect())
    }

    /// The runs of the core's subscriptions so far that a commit since each one's last run wrote
    /// into what it read, the runs Convex makes, by the request's kind (an `embedded:pull`'s) or
    /// the function's path.
    pub(super) fn invalidated(&mut self) -> Result<BTreeMap<String, u64>, String> {
        let answer = self.line(r#"{"pulls":true}"#)?;
        Ok(answer["pulls"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(kind, runs)| {
                runs["invalidated"]
                    .as_u64()
                    .map(|runs| (kind.clone(), runs))
            })
            .collect())
    }

    /// The runs of the core's subscriptions so far and the documents they read, by the request's
    /// kind (an `embedded:pull`'s) or the function's path.
    pub(super) fn pulls(&mut self) -> Result<BTreeMap<String, (u64, u64)>, String> {
        let answer = self.line(r#"{"pulls":true}"#)?;
        Ok(answer["pulls"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(kind, runs)| {
                let count = |key: &str| runs[key].as_u64().unwrap_or(0);
                (kind.clone(), (count("runs"), count("read")))
            })
            .collect())
    }

    /// The runs of the core's subscriptions of `kind` so far, the documents they read, the index
    /// ranges they spent and the component calls they made.
    pub(super) fn pulled(&mut self, kind: &str) -> Result<[u64; 4], String> {
        let answer = self.line(r#"{"pulls":true}"#)?;
        let count = |key: &str| answer["pulls"][kind][key].as_u64().unwrap_or(0);
        Ok([
            count("runs"),
            count("read"),
            count("ranges"),
            count("components"),
        ])
    }

    /// The runs of the core's `embedded:pull` `identity` subscription so far that answered
    /// `diverged` (docs/spec/sync/drift.yaml, Diverged).
    pub(super) fn diverged(&mut self) -> Result<u64, String> {
        let answer = self.line(r#"{"pulls":true}"#)?;
        Ok(answer["pulls"]["identity"]["diverged"]
            .as_u64()
            .unwrap_or(0))
    }

    /// The bytes of the values the deployment handed session `seat` so far, by the request's kind
    /// (an `embedded:pull`'s) or the function's path.
    pub(super) fn handed(&mut self, seat: u32) -> Result<BTreeMap<String, u64>, String> {
        let answer = self.line(r#"{"pulls":true}"#)?;
        Ok(answer["handed"][seat.to_string()]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(kind, bytes)| bytes.as_u64().map(|bytes| (kind.clone(), bytes)))
            .collect())
    }

    /// Each `embedded:push` a device core ran so far, in commit order, as the socket counted it.
    pub(super) fn pushes(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"pushes":true}"#)?;
        Ok(answer["pushes"].as_array().cloned().unwrap_or_default())
    }

    /// Each scheduled job the deployment ran so far, in commit order, with its calls and documents.
    pub(super) fn settles(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"settles":true}"#)?;
        Ok(answer["settles"].as_array().cloned().unwrap_or_default())
    }

    /// The bytes every committed mutation of the deployment wrote so far, summed over its tables.
    pub(super) fn written(&mut self) -> Result<u64, String> {
        Ok(self.tables_written()?.values().sum())
    }

    /// The bytes every committed mutation of the deployment wrote so far, by table.
    pub(super) fn tables_written(&mut self) -> Result<BTreeMap<String, u64>, String> {
        let answer = self.line(r#"{"written":true}"#)?;
        Ok(answer["written"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(table, bytes)| bytes.as_u64().map(|bytes| (table.clone(), bytes)))
            .collect())
    }

    /// How many documents the deployment's `table` holds.
    pub(super) fn documents(&mut self, table: &str) -> Result<u64, String> {
        let answer = self.line(&serde_json::json!({ "documents": table }).to_string())?;
        answer["documents"]
            .as_u64()
            .ok_or_else(|| format!("the socket counted no documents of {table}"))
    }

    /// The documents the deployment's `table` holds, as Convex's JSON spells them.
    pub(super) fn rows(&mut self, table: &str) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(&serde_json::json!({ "rows": table }).to_string())?;
        Ok(answer["rows"].as_array().cloned().unwrap_or_default())
    }

    fn exchange(&mut self, line: &str) -> Result<Vec<String>, String> {
        let answer = self.line(line)?;
        self.closed = answer["closed"]["code"]
            .as_u64()
            .and_then(|code| u32::try_from(code).ok())
            .map(|code| {
                let reason = answer["closed"]["reason"].as_str().unwrap_or("");
                (code, reason.to_owned())
            });
        let frames = answer["frames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|frame| frame.as_str().map(str::to_owned));
        if !self.breaks {
            return Ok(frames.collect());
        }
        Ok(frames
            .map(|text| {
                let Ok(mut frame) = serde_json::from_str::<serde_json::Value>(&text) else {
                    return text;
                };
                if !doubled(&mut frame) {
                    return text;
                }
                self.tampered += 1;
                frame.to_string()
            })
            .collect())
    }

    /// Runs mutation `name` with `args` as another client of the deployment would, over a session
    /// of its own: the core's session finds the commit in the next transition it is handed.
    /// Answers what the mutation returned, as Convex's JSON carries it.
    pub(super) fn write(
        &mut self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let response = self.respond(name, args)?;
        if response["success"] == true {
            Ok(response["result"].clone())
        } else {
            Err(format!("{name} answered {response}"))
        }
    }

    /// The response the deployment answers mutation `name` with, run as [`Self::write`] runs it,
    /// failed or not; a refusal only where it closed that client's socket instead, as a lost
    /// transaction does.
    pub(super) fn respond(
        &mut self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let frame = serde_json::json!({
            "type": "Mutation",
            "requestId": 0,
            "udfPath": name,
            "args": [args],
        });
        let line = serde_json::json!({ "other": frame.to_string() }).to_string();
        let answered = self.exchange(&line)?;
        if let Some((code, reason)) = self.closed.take() {
            self.closes.push(reason.clone());
            return Err(format!("{name} closed its socket {code}: {reason}"));
        }
        let response: serde_json::Value = answered
            .first()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();
        self.spent = response["spent"]["read"]
            .as_u64()
            .zip(response["spent"]["written"].as_u64());
        Ok(response)
    }

    /// The frames the deployment answers `frame` with over a connection of its own, a new
    /// session's seated apart: the core's session keeps its queries, as a real deployment never
    /// drops a live session's.
    pub(super) fn read(&mut self, frame: &str) -> Result<Vec<String>, String> {
        self.read_as(None, frame)
    }

    /// [`Self::read`] on a connection signed in with `token` first, as another client of that
    /// user asks.
    pub(super) fn read_as(
        &mut self,
        token: Option<&str>,
        frame: &str,
    ) -> Result<Vec<String>, String> {
        let back = self.session;
        self.seat(READER);
        let mut read = self.exchange(r#"{"connect":true}"#);
        if let Some(token) = token {
            let authenticate = serde_json::json!({
                "type": "Authenticate",
                "tokenType": "User",
                "value": token,
                "baseVersion": 0,
            });
            read = read.and_then(|_| {
                self.exchange(&serde_json::json!({ "frame": authenticate.to_string() }).to_string())
            });
        }
        let read =
            read.and_then(|_| self.exchange(&serde_json::json!({ "frame": frame }).to_string()));
        self.seat(back);
        read
    }

    /// Holds the deployment's scheduler: each job a later mutation schedules waits for
    /// [`Self::release`], as Convex's scheduler runs a job only after the commit that scheduled it.
    pub(super) fn hold(&mut self) -> Result<(), String> {
        self.exchange(r#"{"hold":true}"#).map(drop)
    }

    /// Runs every job the held scheduler kept, the core's session handed a transition after each,
    /// then answers the core until it asks for nothing.
    pub(super) fn release(&mut self, driven: &mut Driven) -> Result<(), String> {
        let socket = self.current;
        let frames = self.exchange(r#"{"release":true}"#)?;
        driven.drive(
            frames
                .into_iter()
                .map(|text| CoreInput::Frame {
                    socket,
                    text: text.into(),
                })
                .collect(),
        )?;
        self.answer(driven).map(drop)
    }

    /// Runs every job the held scheduler kept, the core's session handed a transition after each,
    /// nothing else answered: whether a job ran.
    pub(super) fn freed(&mut self, driven: &mut Driven) -> Result<bool, String> {
        let socket = self.current;
        let frames = self.exchange(r#"{"release":true}"#)?;
        if frames.is_empty() {
            return Ok(false);
        }
        driven.drive(
            frames
                .into_iter()
                .map(|text| CoreInput::Frame {
                    socket,
                    text: text.into(),
                })
                .collect(),
        )?;
        Ok(true)
    }

    /// Hands the core's session a transition to the newest commit unasked, as Convex's sync worker
    /// hands each session another client's commit that moved one of its queries: nothing else
    /// answered.
    pub(super) fn moved(&mut self, driven: &mut Driven) -> Result<(), String> {
        let socket = self.current;
        let mut frames = self.exchange(r#"{"moved":true}"#)?;
        self.unstalled(&mut frames);
        self.deliver(
            driven,
            frames
                .into_iter()
                .map(|text| CoreInput::Frame {
                    socket,
                    text: text.into(),
                })
                .collect(),
        )
    }

    /// `texts` as the seated session's socket carries them: no `Transition` while it is stalled.
    fn unstalled(&self, texts: &mut Vec<String>) {
        if self.stalled.contains(&self.session) {
            texts.retain(|text| !text.starts_with(r#"{"type":"Transition""#));
        }
    }

    /// Hands the core `inputs` behind every frame [`Self::framed`] holds back, as one socket
    /// delivers its messages in the order the deployment sent them.
    fn deliver(
        &mut self,
        driven: &mut Driven,
        inputs: Vec<CoreInput<'static>>,
    ) -> Result<(), String> {
        if self.queued.is_empty() {
            driven.drive(inputs)
        } else {
            self.queued.extend(inputs);
            Ok(())
        }
    }

    /// Replaces every table of the deployment with what `{"snapshot": true}` kept, as `convex
    /// import --replace-all` of an export does, handing the core's session the transition to it.
    pub(super) fn restore(&mut self, driven: &mut Driven) -> Result<(), String> {
        let socket = self.current;
        let frames = self.exchange(r#"{"restore":true}"#)?;
        driven.drive(
            frames
                .into_iter()
                .map(|text| CoreInput::Frame {
                    socket,
                    text: text.into(),
                })
                .collect(),
        )
    }

    /// Runs every job the held scheduler kept, answering the frames the core's session would be
    /// handed, none of them handed yet.
    pub(super) fn released(&mut self) -> Result<Vec<String>, String> {
        self.exchange(r#"{"release":true}"#)
    }

    /// The frames the deployment answers `message`, a frame the core sent on its socket, none of
    /// them handed to the core yet.
    pub(super) fn sent(&mut self, message: &str) -> Result<Vec<String>, String> {
        self.exchange(&serde_json::json!({ "frame": message }).to_string())
    }

    /// Hands the deployment `line`, one of the socket's own commands (`wedge`, `rotate`,
    /// `refuse`), answered no frames.
    pub(super) fn tell(&mut self, line: &serde_json::Value) -> Result<(), String> {
        self.exchange(&line.to_string()).map(drop)
    }

    /// Fails every later mutation of `path` untyped, as Convex answers a mutation whose error is
    /// deterministic (a transaction limit), or none once `path` is `None`.
    pub(super) fn fail(&mut self, path: Option<&str>) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "fail": path }).to_string())
            .map(drop)
    }

    /// Loses the transaction of every later mutation that calls `path`, as a nested call crossing
    /// a Convex limit as its module loads does: Convex closes the socket with 1011 and the limit's
    /// code rather than answer. None once `path` is `None`.
    pub(super) fn lose(&mut self, path: Option<&str>) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "lose": path }).to_string())
            .map(drop)
    }

    /// Closes the core's socket with 1011 and `reason` at its next mutation, which never runs, as
    /// Convex closes it when another call on it lost its transaction while that mutation waited.
    pub(super) fn closing(&mut self, reason: &str) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "close": reason }).to_string())
            .map(drop)
    }

    /// Replaces the component's `contracts` table with one row, as an operator's `convex import
    /// --replace` of it does, the epoch with the rest: the transition the core's session is handed
    /// for it.
    pub(super) fn stamp(
        &mut self,
        wire: &str,
        reset: bool,
    ) -> Result<Vec<CoreInput<'static>>, String> {
        let socket = self.current;
        let line = serde_json::json!({ "stamp": { "wire": wire, "reset": reset } });
        Ok(self
            .exchange(&line.to_string())?
            .into_iter()
            .map(|text| CoreInput::Frame {
                socket,
                text: text.into(),
            })
            .collect())
    }

    /// Answers every socket and frame the core asks for until it asks for none; the rounds it took.
    pub(super) fn answer(&mut self, driven: &mut Driven) -> Result<usize, String> {
        self.answering(driven, &|_| false)
    }

    /// Answers as [`Self::answer`] does, but never a frame whose type `withheld` names: the
    /// deployment has not answered it yet, as a slow one has not.
    pub(super) fn answering(
        &mut self,
        driven: &mut Driven,
        withheld: &dyn Fn(&str) -> bool,
    ) -> Result<usize, String> {
        self.rounds(driven, withheld, None)
    }

    /// Answers as [`Self::answer`] does, but keeps back the response to each mutation whose
    /// request's kind `late` names, its transitions handed: Convex sends a failed mutation's answer
    /// apart from the transitions (`crates/sync/src/worker.rs`, its `select_biased!`), so one that
    /// ran before a commit may arrive after that commit's transition. The responses kept, in order.
    pub(super) fn answering_late(
        &mut self,
        driven: &mut Driven,
        late: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<CoreInput<'static>>, String> {
        let mut kept = Vec::new();
        self.rounds(driven, &|_| false, Some((late, &mut kept)))?;
        Ok(kept)
    }

    fn rounds(
        &mut self,
        driven: &mut Driven,
        withheld: &dyn Fn(&str) -> bool,
        mut late: Option<Late<'_>>,
    ) -> Result<usize, String> {
        if !self.queued.is_empty() {
            driven.drive(self.queued.drain(..).collect())?;
        }
        for round in 0..ROUNDS {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                let late = late.as_mut().map(|(late, kept)| (*late, &mut **kept));
                self.reply(effect, withheld, late, &mut replies)?;
            }
            if replies.is_empty() {
                return Ok(round);
            }
            driven.drive(replies)?;
        }
        Err(format!(
            "the core and the deployment never quieted in {ROUNDS} rounds ({:?})",
            self.sent
        ))
    }

    /// Answers the first socket or frame the core asked for, and hands the core what the
    /// deployment answered it with, as a device whose next call runs before its other frames are
    /// answered: whether the core had asked for anything.
    pub(super) fn step(&mut self, driven: &mut Driven) -> Result<bool, String> {
        if driven.wire.is_empty() {
            return Ok(false);
        }
        let effect = driven.wire.remove(0);
        let mut replies = Vec::new();
        self.reply(effect, &|_| false, None, &mut replies)?;
        if !replies.is_empty() {
            self.deliver(driven, replies)?;
        }
        Ok(true)
    }

    /// Hands the core one frame the deployment answered, each in a run of its own as a socket's
    /// messages arrive apart, answering the first socket or frame the core asked for once none is
    /// left: whether there was anything to hand.
    pub(super) fn framed(&mut self, driven: &mut Driven) -> Result<bool, String> {
        let Some(next) = self.next(driven)? else {
            return Ok(false);
        };
        if !next.is_empty() {
            driven.drive(next)?;
        }
        Ok(true)
    }

    /// The next frame [`Self::framed`] would hand the core, unhanded, the deployment's exchange
    /// for it already run: `None` once nothing is left, and no input where the core's effect
    /// asked for no answer.
    pub(super) fn next(
        &mut self,
        driven: &mut Driven,
    ) -> Result<Option<Vec<CoreInput<'static>>>, String> {
        if self.queued.is_empty() {
            if driven.wire.is_empty() {
                return Ok(None);
            }
            let effect = driven.wire.remove(0);
            let mut replies = Vec::new();
            self.reply(effect, &|_| false, None, &mut replies)?;
            self.queued.extend(replies);
        }
        let input = self.queued.pop_front();
        if let Some(CoreInput::Frame { text, .. }) = &input {
            self.responded = text.starts_with(r#"{"type":"MutationResponse""#);
        }
        Ok(Some(input.into_iter().collect()))
    }

    /// Hands the core one frame at a time ([`Self::framed`]) until a mutation's response was the
    /// last, the frames after it still unhanded: whether one was.
    pub(super) fn framed_answer(&mut self, driven: &mut Driven) -> Result<bool, String> {
        self.responded = false;
        while !self.responded {
            if !self.framed(driven)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Answers as [`Self::answer`] does until the core sends an `embedded:push`, which the
    /// deployment runs and whose answer is lost with the socket, closed under it before any frame
    /// the deployment answered reaches the core: whether one was sent.
    pub(super) fn lost(&mut self, driven: &mut Driven) -> Result<bool, String> {
        for _ in 0..ROUNDS {
            let effects = std::mem::take(&mut driven.wire);
            if effects.is_empty() {
                return Ok(false);
            }
            let mut replies = Vec::new();
            for effect in effects {
                if let CoreEffect::Send { socket, message } = &effect
                    && *socket == self.current
                    && serde_json::from_str::<serde_json::Value>(message)
                        .is_ok_and(|frame| pushed_kind(&frame).is_some())
                {
                    *self.sent.entry("lost push".to_owned()).or_default() += 1;
                    self.exchange(&serde_json::json!({ "frame": message }).to_string())?;
                    self.current = u32::MAX;
                    replies.push(CoreInput::Closed {
                        socket: *socket,
                        reason: "the network went with the push's answer".to_owned(),
                        code: None,
                    });
                    driven.drive(replies)?;
                    return Ok(true);
                }
                self.reply(effect, &|_| false, None, &mut replies)?;
            }
            if !replies.is_empty() {
                driven.drive(replies)?;
            }
        }
        Err("the core never sent a push".to_owned())
    }

    /// Drops what the deployment answered that the core was not handed, as a closed socket does.
    pub(super) fn drop_queued(&mut self) {
        self.queued.clear();
    }

    /// Answers every frame the core sent at once, as Convex's sync worker takes up every message
    /// waiting before it computes its next transition: each mutation's response, then one
    /// transition to the newest commit holding every query any of them moved. Whether the core
    /// had asked for anything.
    pub(super) fn batched(&mut self, driven: &mut Driven) -> Result<bool, String> {
        let effects = std::mem::take(&mut driven.wire);
        if effects.is_empty() {
            return Ok(false);
        }
        let mut replies = Vec::new();
        let mut messages = Vec::new();
        for effect in effects {
            match effect {
                CoreEffect::Send { socket, message } if socket == self.current => {
                    messages.push(message);
                }
                effect => self.reply(effect, &|_| false, None, &mut replies)?,
            }
        }
        if !messages.is_empty() {
            let socket = self.current;
            let line = serde_json::json!({ "batch": messages }).to_string();
            for text in self.exchange(&line)? {
                replies.push(CoreInput::Frame {
                    socket,
                    text: text.into(),
                });
            }
        }
        if !replies.is_empty() {
            driven.drive(replies)?;
        }
        Ok(true)
    }

    /// The inputs the deployment answers `effect` with, a socket the core asked for or a frame it
    /// sent, added to `replies`; none for a frame whose type `withheld` names. The response to a
    /// mutation whose request's kind `late` names goes to its kept responses instead.
    fn reply(
        &mut self,
        effect: CoreEffect,
        withheld: &dyn Fn(&str) -> bool,
        mut late: Option<Late<'_>>,
        replies: &mut Vec<CoreInput<'static>>,
    ) -> Result<(), String> {
        match effect {
            CoreEffect::Connect { socket, .. } => {
                self.current = socket;
                self.stalled.remove(&self.session);
                self.exchange(r#"{"connect":true}"#)?;
                replies.push(CoreInput::Connected {
                    socket,
                    failure: None,
                });
            }
            CoreEffect::Send { socket, message } if socket == self.current => {
                let frame: serde_json::Value =
                    serde_json::from_str(&message).map_err(|error| error.to_string())?;
                let kind = frame["type"].as_str().unwrap_or("").to_owned();
                if withheld(&kind) {
                    return Ok(());
                }
                let kinds = frame["modifications"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|add| {
                        add["args"][0]["request"]["kind"]
                            .as_str()
                            .map_or_else(|| kind.clone(), |asked| format!("pull {asked}"))
                    })
                    .collect::<Vec<_>>();
                for asked in kinds {
                    *self.sent.entry(asked).or_default() += 1;
                }
                let asked = pushed_kind(&frame);
                let pushed = asked.is_some();
                let asked = asked.unwrap_or("");
                if pushed {
                    *self.sent.entry(format!("push {asked}")).or_default() += 1;
                    let records = frame["args"][0]["request"]["records"]
                        .as_array()
                        .map_or(0, Vec::len);
                    *self.sent.entry("pushed records".to_owned()).or_default() +=
                        u64::try_from(records).unwrap_or(u64::MAX);
                }
                let keeps = pushed && late.as_ref().is_some_and(|(late, _)| late(asked));
                *self.sent.entry(kind).or_default() += 1;
                let line = serde_json::json!({ "frame": message }).to_string();
                if let Some(heard) = self.heard.as_mut() {
                    heard.push(message);
                }
                let mut texts = self.exchange(&line)?;
                if pushed {
                    self.failed.extend(texts.iter().filter_map(|text| {
                        let response: serde_json::Value = serde_json::from_str(text).ok()?;
                        (response["type"] == "MutationResponse" && response["success"] == false)
                            .then(|| {
                                let data = &response["errorData"];
                                let message = data["message"].as_str()?;
                                Some(data["code"].as_str().map_or_else(
                                    || message.to_owned(),
                                    |code| format!("{code}: {message}"),
                                ))
                            })
                            .flatten()
                    }));
                }
                if self.early
                    && texts.len() > 1
                    && texts[0].starts_with(r#"{"type":"MutationResponse""#)
                {
                    texts.swap(0, 1);
                }
                self.unstalled(&mut texts);
                for text in texts {
                    if let Some(heard) = self.heard.as_mut() {
                        heard.push(text.clone());
                    }
                    let response = keeps
                        && serde_json::from_str::<serde_json::Value>(&text)
                            .is_ok_and(|frame| frame["type"] == "MutationResponse");
                    let input = CoreInput::Frame {
                        socket,
                        text: text.into(),
                    };
                    match late.as_mut() {
                        Some((_, kept)) if response => kept.push(input),
                        _ => replies.push(input),
                    }
                }
                if let Some((code, reason)) = self.closed.take() {
                    self.current = u32::MAX;
                    self.closes.push(reason.clone());
                    replies.push(CoreInput::Closed {
                        socket,
                        reason,
                        code: Some(code),
                    });
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn close(mut self) {
        drop(self.input);
        self.child.wait().ok();
    }
}

/// Carries the first changed row of each page answer `value` holds twice; whether it held one.
fn doubled(value: &mut serde_json::Value) -> bool {
    match value {
        serde_json::Value::Array(items) => {
            let mut found = false;
            for item in items {
                found |= doubled(item);
            }
            found
        }
        serde_json::Value::Object(fields) => {
            if fields.get("files").is_some_and(serde_json::Value::is_array)
                && let Some(serde_json::Value::Array(listed)) = fields.get_mut("changes")
                && let Some(first) = listed.first().cloned()
            {
                listed.push(first);
                return true;
            }
            let mut found = false;
            for field in fields.values_mut() {
                found |= doubled(field);
            }
            found
        }
        _ => false,
    }
}

/// What the device answered its own run of the query, and each answer its hosted watch was
/// handed in order, `None` loading.
struct Heavy {
    asked: Option<Value>,
    handed: Vec<Option<Value>>,
    sent: BTreeMap<String, u64>,
}

fn heavy(pack: &str, program: &str, dir: &Path, rows: u32, ask: bool) -> Result<Heavy, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("heavy-{rows}-{ask}")),
        true,
        &|_| Ok(()),
    )?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<(Option<Value>, Vec<Option<Value>>), String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        for from in (0..rows).step_by(BATCH as usize) {
            let mut bulk = Object::new();
            bulk.insert("run", Value::String("r:bulk".to_owned()));
            bulk.insert("from", Value::Float64(f64::from(from)));
            bulk.insert("count", Value::Float64(f64::from(BATCH)));
            driven.call(CallKind::Mutation, "reads:bulk", &Value::Object(bulk))?;
        }
        let mut taken = Object::new();
        taken.insert("run", Value::String("r:bulk".to_owned()));
        taken.insert("count", Value::Float64(f64::from(rows)));
        let args = Value::Object(taken);
        let asked = if ask {
            driven.call(CallKind::Query, "reads:heavy", &args)?
        } else {
            Some(Value::Float64(f64::from(rows)))
        };
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "reads:heavy", &args),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let mut handed = Vec::new();
        for publication in driven.published.take().into_iter().flatten() {
            if !publication.subscribers.contains(&1) {
                continue;
            }
            handed.push(match publication.answer {
                Some(binding::CoreAnswer::Returned { value }) => {
                    Some(Value::decode(&value).map_err(|_| "an undecodable answer".to_owned())?)
                }
                Some(
                    binding::CoreAnswer::Threw { failure }
                    | binding::CoreAnswer::Failed { failure },
                ) => Some(Value::String(failure.message)),
                _ => None,
            });
        }
        Ok((asked, handed))
    })();
    let sent = std::mem::take(&mut socket.sent);
    socket.close();
    let (asked, handed) = ran?;
    Ok(Heavy {
        asked,
        handed,
        sent,
    })
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale heavy <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/heavy"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for (rows, ask) in [(210, true), (2_100, true), (210, false), (2_100, false)] {
        let count = Some(Value::Float64(f64::from(rows)));
        match heavy(pack, program, &dir, rows, ask) {
            Ok(heavy) => {
                let answered = heavy.handed.last() == Some(&count) && heavy.asked == count;
                pass &= answered;
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!("a hosted watch taking the {rows} rows the device wrote{} is handed the deployment's count", if ask { " and ran the query over" } else { "" }),
                        "asked": format!("{:?}", heavy.asked),
                        "handed": format!("{:?}", heavy.handed),
                        "sent": heavy.sent,
                        "pass": answered,
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("heavy {rows}: {error}");
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The request kind of an `embedded:push` frame, none for any other frame.
fn pushed_kind(frame: &serde_json::Value) -> Option<&str> {
    if frame["type"] != "Mutation" {
        return None;
    }
    frame["args"][0]["request"]["kind"]
        .as_str()
        .filter(|asked| !asked.is_empty())
}
