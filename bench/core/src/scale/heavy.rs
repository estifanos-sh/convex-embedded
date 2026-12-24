//! The bench application's deployment in process: the core speaks to it through one sync socket
//! (`packages/embedded/bench/oracle/socket.ts`, run as `node <socket>`), whose `embedded:push`
//! replays the device's records and whose `embedded:pull` answers its reads.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use binding::{CoreEffect, CoreInput};

use super::device::Driven;

/// Which mutations' responses [`Socket::answering_late`] keeps back, by their request's kind, and
/// the responses it kept.
type Late<'a> = (&'a dyn Fn(&str) -> bool, &'a mut Vec<CoreInput<'static>>);

/// The exchanges the core and the socket may trade before the gate calls the run unquiet.
const ROUNDS: usize = 1_000_000;
/// The session [`Socket::read`] speaks for, no device core's.
const READER: u32 = u32::MAX;

/// The deployment's socket: the process running it, and the frames the core sent it by type.
pub(super) struct Socket {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    current: u32,
    /// The sockets cores dialed that the deployment opened.
    pub(super) connects: u32,
    pub(super) sent: BTreeMap<String, u64>,
    /// The frames the core sent and the deployment answered, in order, kept only for a gate that
    /// reads them.
    pub(super) heard: Option<Vec<String>>,
    /// The session whose frames `heard` keeps; every session's when none.
    pub(super) hearing: Option<u32>,
    /// Whether a `follow` read naming more than one row goes with its second row's capabilities
    /// forged, as another caller's would be (docs/spec/fields/feeds.yaml, `CapabilityRefused`).
    pub(super) forging: bool,
    /// The documents the last [`Self::write`]'s transaction read and wrote, as the deployment
    /// counted them.
    pub(super) spent: Option<(u64, u64)>,
    /// The close the last exchange answered instead of frames: its code and reason.
    closed: Option<(u32, String)>,
    /// The sockets the deployment closed, each with the reason its close named.
    pub(super) closes: Vec<String>,
    /// The bytes of each file the upload endpoint stored, by its id, which a download of the URL
    /// `getUrl` answers reads (docs/spec/runtime/calls.yaml, Download).
    pub(super) files: BTreeMap<String, Vec<u8>>,
    /// The code and message of each `embedded:push` the deployment failed, in order.
    pub(super) failed: Vec<String>,
    /// Whether the transition to a mutation's commit is handed before the mutation's response, as
    /// Convex's sync worker sends one when a query the commit invalidated reran before the
    /// mutation's own answer reached it.
    pub(super) early: bool,
    /// What the deployment answered that [`Self::framed`] has not handed the core yet.
    queued: std::collections::VecDeque<CoreInput<'static>>,
    /// Whether the last frame [`Self::framed`] handed was a mutation's response.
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
    /// The frames [`Self::answering`] withheld, by socket, in the order sent, until
    /// [`Self::unwithhold`] answers them.
    withheld: Vec<(u32, String)>,
    /// The function whose mutation frames every round withholds, as a deployment slow to run it,
    /// until [`Self::unwithhold`].
    holding: Option<String>,
    /// Where the socket dies once the deployment runs a push that carries a call.
    pub(super) cut: Cut,
}

/// A socket that dies once the deployment runs a push carrying a call, as one that died once the
/// call it carried committed (docs/spec/storage/outbox.md, Twice).
#[derive(Clone, PartialEq)]
pub(super) enum Cut {
    /// It carries every frame.
    Whole,
    /// It dies at the first push `severs` names, as `dies` says.
    Armed { severs: Severs, dies: Dies },
    /// It died: the core hears nothing from it on.
    Died,
}

/// How a [`Cut`] socket dies at the push it names.
#[derive(Clone, PartialEq)]
pub(super) enum Dies {
    /// After the deployment runs it, once another client's mutation `first` names, if any,
    /// committed.
    Ran {
        first: Option<(&'static str, serde_json::Value)>,
    },
    /// Before it reaches the deployment.
    Unsent,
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
            connects: 0,
            sent: BTreeMap::new(),
            heard: None,
            hearing: None,
            forging: false,
            spent: None,
            closed: None,
            closes: Vec::new(),
            files: BTreeMap::new(),
            failed: Vec::new(),
            early: false,
            queued: std::collections::VecDeque::new(),
            session: 0,
            seated: BTreeMap::new(),
            breaks: false,
            tampered: 0,
            stalled: std::collections::BTreeSet::new(),
            withheld: Vec::new(),
            holding: None,
            cut: Cut::Whole,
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

    /// What the deployment's store counted so far (`Versions.counted`) under `name`.
    pub(super) fn counted(&mut self, name: &str) -> Result<u64, String> {
        let answer = self.line(r#"{"counted":true}"#)?;
        answer["counted"][name]
            .as_u64()
            .ok_or_else(|| format!("the socket counted no {name}"))
    }

    /// The runs of the core's subscriptions of `kind` so far as the socket counts them, each
    /// count by its name.
    pub(super) fn pulls(&mut self, kind: &str) -> Result<serde_json::Value, String> {
        let answer = self.line(r#"{"pulls":true}"#)?;
        Ok(answer["pulls"][kind].clone())
    }

    /// The versions of held fields the deployment drew at random so far.
    pub(super) fn drawn(&mut self) -> Result<u64, String> {
        let answer = self.line(r#"{"drawn":true}"#)?;
        answer["drawn"]
            .as_u64()
            .ok_or_else(|| "the socket counted no versions drawn".to_owned())
    }

    /// The runs of the core's subscriptions so far as the socket counts them, by kind.
    pub(super) fn kinds(&mut self) -> Result<serde_json::Value, String> {
        let answer = self.line(r#"{"pulls":true}"#)?;
        Ok(answer["pulls"].clone())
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

    /// The `escrow` answers naming an invite's root and invite the deployment handed session
    /// `seat` so far for the invite `token`.
    pub(super) fn escrowed(&mut self, seat: u32, token: &str) -> Result<u64, String> {
        let answer = self.line(r#"{"pulls":true}"#)?;
        Ok(answer["escrowed"][seat.to_string()][token]
            .as_u64()
            .unwrap_or(0))
    }

    /// Each `embedded:push` a device core ran so far, in commit order, as the socket counted it.
    pub(super) fn pushes(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"pushes":true}"#)?;
        Ok(answer["pushes"].as_array().cloned().unwrap_or_default())
    }

    /// Each writer a retire step ran for while another of its writer waited, so far.
    pub(super) fn chains(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"chains":true}"#)?;
        Ok(answer["chains"].as_array().cloned().unwrap_or_default())
    }

    /// Every later write of `table`'s row `id` refused as the application's validator refuses a value.
    pub(super) fn refuse(&mut self, table: &str, id: &str) -> Result<(), String> {
        self.line(&serde_json::json!({ "refuse": { "table": table, "ids": [id] } }).to_string())
            .map(drop)
    }

    /// The point read of each of `ids` refused in every later lookup run.
    pub(super) fn unlook(&mut self, ids: &[&str]) -> Result<(), String> {
        self.line(&serde_json::json!({ "unlook": ids }).to_string())
            .map(drop)
    }

    /// Each forward a device core sent that the deployment refused so far, in order: its seat,
    /// mutation id, function, arguments, code and the errors its run logged.
    pub(super) fn refused(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"refused":true}"#)?;
        Ok(answer["refused"].as_array().cloned().unwrap_or_default())
    }

    /// Each record a device core pushed that the deployment refused so far, in order: its seat,
    /// mutation id, function, the ids it minted for the rows it inserted, the refusal's code and
    /// reason, and the id a `NOT_FOUND` refusal names.
    pub(super) fn rejected(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"rejected":true}"#)?;
        Ok(answer["rejected"].as_array().cloned().unwrap_or_default())
    }

    /// Each application mutation a device core's push ran so far, in order: its seat, function and
    /// the subject it ran as, `null` signed out.
    pub(super) fn applied(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let mut ran = self.ran()?;
        ran.retain(|run| run["undone"].as_bool() == Some(false));
        Ok(ran)
    }

    /// Each application mutation a device core's push ran, in order, those that rolled back too
    /// (`undone`), with its record's answer and the documents its whole push wrote.
    pub(super) fn ran(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"applied":true}"#)?;
        Ok(answer["applied"].as_array().cloned().unwrap_or_default())
    }

    /// Each record a device core pushed that the deployment decided, in order: its seat, mutation
    /// id, function, arguments and outcome.
    pub(super) fn decided(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"decided":true}"#)?;
        Ok(answer["decided"].as_array().cloned().unwrap_or_default())
    }

    /// Each scheduled job the deployment ran so far, in commit order, with its calls and documents.
    pub(super) fn settles(&mut self) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(r#"{"settles":true}"#)?;
        Ok(answer["settles"].as_array().cloned().unwrap_or_default())
    }

    /// The documents the deployment's `table` holds, as Convex's JSON spells them.
    pub(super) fn rows(&mut self, table: &str) -> Result<Vec<serde_json::Value>, String> {
        let answer = self.line(&serde_json::json!({ "rows": table }).to_string())?;
        Ok(answer["rows"].as_array().cloned().unwrap_or_default())
    }

    /// Convex's upload endpoint posted `bytes`: the stored file's id.
    pub(super) fn upload(
        &mut self,
        content_type: Option<&str>,
        bytes: &[u8],
    ) -> Result<String, String> {
        let posted = serde_json::json!({ "upload": {
            "contentType": content_type,
            "bytes": super::driver::base64(bytes),
        }});
        let answer = self.line(&posted.to_string())?;
        let id = answer["storageId"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "the upload endpoint answered no file".to_owned())?;
        self.files.insert(id.clone(), bytes.to_vec());
        Ok(id)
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

    /// The frames the deployment answers `frame` on this session's connection, sent as a client's
    /// own socket sends it, on a connection opened first when `connect`.
    pub(super) fn sent(
        &mut self,
        connect: bool,
        frame: &serde_json::Value,
    ) -> Result<Vec<serde_json::Value>, String> {
        if connect {
            self.exchange(r#"{"connect":true}"#)?;
        }
        let line = serde_json::json!({ "frame": frame.to_string() }).to_string();
        Ok(self
            .exchange(&line)?
            .iter()
            .filter_map(|text| serde_json::from_str(text).ok())
            .collect())
    }

    /// Hands the core's session a transition to the newest commit unasked, as Convex's sync worker
    /// hands each session another client's commit that moved one of its queries: nothing else
    /// answered.
    pub(super) fn moved(&mut self, driven: &mut Driven) -> Result<(), String> {
        if self.cut == Cut::Died {
            return Ok(());
        }
        let socket = self.current;
        let mut frames = self.exchange(r#"{"moved":true}"#)?;
        self.unstalled(&mut frames);
        let hears = self.hearing.is_none_or(|session| session == self.session);
        if let Some(heard) = self.heard.as_mut().filter(|_| hears) {
            heard.extend(frames.iter().cloned());
        }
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

    /// Holds the deployment's scheduler, so each job a mutation schedules waits, as Convex's
    /// scheduler lags its commit, until [`Self::release`].
    pub(super) fn hold(&mut self) -> Result<(), String> {
        self.exchange(r#"{"hold":true}"#).map(drop)
    }

    /// Runs every job the held scheduler kept waiting, each as another client's commit, which a
    /// core's session is handed by [`Self::moved`].
    pub(super) fn release(&mut self) -> Result<(), String> {
        self.exchange(r#"{"release":true}"#).map(drop)
    }

    /// Whether `wire` sends an `Authenticate` on the seated session's open socket.
    pub(super) fn authenticates(&self, wire: &[CoreEffect]) -> bool {
        wire.iter().any(|effect| {
            matches!(effect, CoreEffect::Send { socket, message }
                if *socket == self.current
                    && serde_json::from_str::<serde_json::Value>(message)
                        .is_ok_and(|frame| frame["type"] == "Authenticate"))
        })
    }

    /// Hands the core's session an `AuthError` no token update attempted, at its identity version.
    pub(super) fn lapse(&mut self, driven: &mut Driven) -> Result<(), String> {
        let socket = self.current;
        let frames = self.exchange(r#"{"lapse":true}"#)?;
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

    /// docs/spec/sync/peers.yaml, Members
    pub(super) fn relay(&mut self, relays: &str) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "relays": relays }).to_string())
            .map(drop)
    }

    /// Fails every later record of mutation `path`, or push of request kind `path` that carries no
    /// record, untyped, or none once `path` is absent.
    pub(super) fn fail(&mut self, path: Option<&str>) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "fail": path }).to_string())
            .map(drop)
    }

    /// Runs session `seat`'s next push of a record as `subject`, another account's.
    pub(super) fn impersonate(&mut self, seat: u32, subject: &str) -> Result<(), String> {
        let line = serde_json::json!({ "impersonate": { "seat": seat, "subject": subject } });
        self.exchange(&line.to_string()).map(drop)
    }

    /// The signature of the entry holding the first `Key` of `row`'s keyring altered, so a log read
    /// from its root splits there (docs/spec/sync/keys.yaml, Split).
    pub(super) fn fork(&mut self, row: &str) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "fork": row }).to_string())
            .map(drop)
    }

    /// Moves the stamp's contract to one no device holds, so the next round trip begins a reset.
    pub(super) fn rotate(&mut self) -> Result<(), String> {
        self.exchange(r#"{"rotate":true}"#).map(drop)
    }

    /// Names the deployment `name` from here on, as an address moved to another deployment does.
    pub(super) fn rename(&mut self, name: &str) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "rename": name }).to_string())
            .map(drop)
    }

    /// Leaves every journal the deployment sealed so far unreadable to it, as a backend whose
    /// journal version moved does.
    pub(super) fn reseal(&mut self) -> Result<(), String> {
        self.exchange(r#"{"reseal":true}"#).map(drop)
    }

    /// Keeps every table as `convex export` writes it, which [`Self::restore`] imports.
    pub(super) fn snapshot(&mut self) -> Result<(), String> {
        self.exchange(r#"{"snapshot":true}"#).map(drop)
    }

    /// Writes every table to the file `path`, which [`Self::import`] fills another deployment by.
    pub(super) fn export(&mut self, path: &Path) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "export": path }).to_string())
            .map(drop)
    }

    /// Fills this fresh deployment with the tables [`Self::export`] wrote to `path`.
    pub(super) fn import(&mut self, path: &Path) -> Result<(), String> {
        self.exchange(&serde_json::json!({ "import": path }).to_string())
            .map(drop)
    }

    /// Replaces every table by the kept ones, as `convex import --replace-all` of the export does
    /// (docs/spec/sync/drift.yaml, Diverged).
    /// Inserts `docs`, Convex JSON documents, into `table` as one commit past the write limits, as
    /// a deployment seeded over many commits holds them: another client's commit, which a core's
    /// session is handed by [`Self::moved`].
    pub(super) fn insert(&mut self, table: &str, docs: &[serde_json::Value]) -> Result<(), String> {
        self.exchange(
            &serde_json::json!({ "insert": { "table": table, "docs": docs } }).to_string(),
        )
        .map(drop)
    }

    pub(super) fn restore(&mut self) -> Result<(), String> {
        self.exchange(r#"{"restore":true}"#).map(drop)
    }

    /// Moves the deployment's clock to its next scheduled job's time, running each job then due
    /// as another client's commit, which a core's session is handed by [`Self::moved`].
    pub(super) fn elapse(&mut self) -> Result<(), String> {
        self.exchange(r#"{"elapse":true}"#).map(drop)
    }

    /// Moves the deployment's clock `ms` milliseconds, as wall time passes while its clients are
    /// away, running each job then due as [`Self::elapse`] does: a token past its `exp` is refused
    /// from then on.
    pub(super) fn elapse_by(&mut self, ms: u64) -> Result<(), String> {
        self.exchange(&format!(r#"{{"elapse":{ms}}}"#)).map(drop)
    }

    /// Answers as [`Self::answer`] does until the core sends a frame `severs` names, which the
    /// deployment runs; the core hears nothing from it on. Whether such a frame was sent.
    pub(super) fn severed(&mut self, driven: &mut Driven, severs: Severs) -> Result<bool, String> {
        self.cut = Cut::Armed {
            severs,
            dies: Dies::Ran { first: None },
        };
        self.answer(driven)?;
        let cut = self.cut == Cut::Died;
        self.cut = Cut::Whole;
        Ok(cut)
    }

    /// Whether `effect` sends the push `severs` names on the current socket.
    fn severs(&self, effect: &CoreEffect, severs: Severs) -> bool {
        matches!(effect, CoreEffect::Send { socket, message }
        if *socket == self.current
            && serde_json::from_str::<serde_json::Value>(message).is_ok_and(|frame| {
                let forward = pushed_kind(&frame) == Some("forward");
                match severs {
                    Severs::Forward => forward,
                    Severs::Carried => {
                        forward
                            || (pushed_kind(&frame).is_some()
                                && frame["args"][0]["request"].get("records").is_some())
                    }
                    Severs::Action => frame["type"] == "Action",
                    Severs::Prepared { counter } => {
                        let records = &frame["args"][0]["request"]["records"];
                        pushed_kind(&frame).is_some()
                            && records.as_array().is_some_and(|records| {
                                records.iter().any(|record| {
                                    record["v"] == true && count_of(&record["c"]) == Some(counter)
                                })
                            })
                    }
                }
            }))
    }

    /// Answers every socket and frame the core asks for until it asks for none; the rounds it took.
    pub(super) fn answer(&mut self, driven: &mut Driven) -> Result<usize, String> {
        self.answering(driven, &|_| false)
    }

    /// The frame the core sent, parsed, and the text the deployment is handed in its place: forged
    /// when `forging` and the frame adds a `follow` read naming more than one row.
    fn framed(&self, message: &str) -> Result<(serde_json::Value, Option<String>), String> {
        let mut frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        let forged = (self.forging && Self::forged(&mut frame)).then(|| frame.to_string());
        Ok((frame, forged))
    }

    /// Forges the capabilities of the second row of each `follow` read `frame` adds that names
    /// more than one row: whether it forged any.
    fn forged(frame: &mut serde_json::Value) -> bool {
        let mut forged = false;
        let adds = frame["modifications"].as_array_mut().into_iter().flatten();
        for add in adds {
            let Some(request) = add
                .get_mut("args")
                .and_then(|args| args.get_mut(0))
                .and_then(|arg| arg.get_mut("request"))
                .filter(|request| request["kind"] == "follow")
            else {
                continue;
            };
            let Some(second) = request
                .get_mut("rows")
                .and_then(serde_json::Value::as_array_mut)
                .and_then(|rows| rows.get_mut(1))
            else {
                continue;
            };
            let fields = second
                .get_mut("fields")
                .and_then(serde_json::Value::as_array_mut);
            for field in fields.into_iter().flatten() {
                if field.get("cap").is_some() {
                    field["cap"] = serde_json::Value::String("f".repeat(64));
                    forged = true;
                }
            }
        }
        forged
    }

    /// Answers as [`Self::answer`] does, but never a frame `withheld` picks: the
    /// deployment has not answered it yet, as a slow one has not.
    pub(super) fn answering(
        &mut self,
        driven: &mut Driven,
        withheld: &dyn Fn(&serde_json::Value) -> bool,
    ) -> Result<usize, String> {
        self.rounds(driven, withheld, None)
    }

    /// Answers as [`Self::answer`] does, but keeps back the response to each mutation whose
    /// request's kind `late` names, its transitions handed: Convex sends a failed mutation's answer
    /// apart from the transitions (`crates/sync/src/worker.rs`, its `select_biased!`), so one that
    /// ran before a commit may arrive after that commit's transition. The responses kept, in order.
    /// Where `late` names `query`, it keeps back the answer to the first query set change and
    /// every frame after it, in order, as a socket that has not carried them yet.
    pub(super) fn answering_late(
        &mut self,
        driven: &mut Driven,
        late: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<CoreInput<'static>>, String> {
        let mut kept = Vec::new();
        self.rounds(driven, &|_| false, Some((late, &mut kept)))?;
        Ok(kept)
    }

    /// Withholds every later mutation frame of function `path`, unanswered, as a deployment slow
    /// to run it, until [`Self::unwithhold`].
    pub(super) fn withhold(&mut self, path: &str) {
        self.holding = Some(path.to_owned());
    }

    /// Whether [`Self::withhold`] holds `frame`.
    fn holds(&self, frame: &serde_json::Value) -> bool {
        self.holding
            .as_deref()
            .is_some_and(|path| frame["udfPath"] == path)
    }

    /// The frames withheld so far, still unanswered.
    pub(super) fn withholds(&self) -> usize {
        self.withheld.len()
    }

    /// Stops [`Self::withhold`] and loses the frames withheld, as a socket that closed before the
    /// deployment read them does: how many.
    pub(super) fn unread(&mut self) -> usize {
        self.holding = None;
        std::mem::take(&mut self.withheld).len()
    }

    /// Runs the first frame withheld, its answer lost with the others, as a socket that closed once
    /// the deployment had read that one alone does.
    pub(super) fn ran_first(&mut self) -> Result<(), String> {
        self.holding = None;
        let mut withheld = std::mem::take(&mut self.withheld).into_iter();
        let (socket, message) = withheld.next().ok_or("no frame was withheld")?;
        let mut lost = Vec::new();
        self.reply(
            CoreEffect::Send { socket, message },
            &|_| false,
            None,
            &mut lost,
        )
    }

    /// Stops [`Self::withhold`] and answers the frames withheld, in the order sent, then every
    /// round they start.
    pub(super) fn unwithhold(&mut self, driven: &mut Driven) -> Result<(), String> {
        self.holding = None;
        let mut replies = Vec::new();
        for (socket, message) in std::mem::take(&mut self.withheld) {
            self.reply(
                CoreEffect::Send { socket, message },
                &|_| false,
                None,
                &mut replies,
            )?;
        }
        if !replies.is_empty() {
            driven.drive(replies)?;
        }
        self.answer(driven).map(drop)
    }

    /// Stops [`Self::withhold`] and runs the frames withheld, in the order sent, no answer or
    /// transition of theirs reaching the device, as a deployment slow to run them whose socket dies
    /// then.
    pub(super) fn unheard(&mut self) -> Result<(), String> {
        self.holding = None;
        for (socket, message) in std::mem::take(&mut self.withheld) {
            self.reply(
                CoreEffect::Send { socket, message },
                &|_| false,
                None,
                &mut Vec::new(),
            )?;
        }
        Ok(())
    }

    fn rounds(
        &mut self,
        driven: &mut Driven,
        withheld: &dyn Fn(&serde_json::Value) -> bool,
        mut late: Option<Late<'_>>,
    ) -> Result<usize, String> {
        if self.cut == Cut::Died {
            driven.wire.clear();
            return Ok(0);
        }
        if !self.queued.is_empty() {
            driven.drive(self.queued.drain(..).collect())?;
        }
        for round in 0..ROUNDS {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                if let Cut::Armed { severs, .. } = &self.cut
                    && self.severs(&effect, *severs)
                {
                    if let Cut::Armed { dies, .. } = std::mem::replace(&mut self.cut, Cut::Died) {
                        match dies {
                            Dies::Ran { first } => {
                                if let Some((path, args)) = first {
                                    self.write(path, &args)?;
                                }
                                self.reply(effect, &|_| false, None, &mut Vec::new())?;
                            }
                            Dies::Unsent => {}
                        }
                    }
                    return Ok(round);
                }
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

    /// Opens the socket `socket` the seated session's core dialed: the input its host hands it.
    pub(super) fn connect(&mut self, socket: u32) -> Result<CoreInput<'static>, String> {
        self.current = socket;
        self.connects += 1;
        self.stalled.remove(&self.session);
        self.exchange(r#"{"connect":true}"#)?;
        Ok(CoreInput::Connected {
            socket,
            failure: None,
        })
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

    /// The inputs the deployment answers `effect` with, a socket the core asked for or a frame it
    /// sent, added to `replies`; none for a frame `withheld` picks. The response to a
    /// mutation whose request's kind `late` names goes to its kept responses instead.
    fn reply(
        &mut self,
        effect: CoreEffect,
        withheld: &dyn Fn(&serde_json::Value) -> bool,
        mut late: Option<Late<'_>>,
        replies: &mut Vec<CoreInput<'static>>,
    ) -> Result<(), String> {
        match effect {
            CoreEffect::Connect { socket, .. } => replies.push(self.connect(socket)?),
            CoreEffect::Send { socket, message } if socket == self.current => {
                let (frame, forged) = self.framed(&message)?;
                let kind = frame["type"].as_str().unwrap_or("").to_owned();
                if withheld(&frame) || self.holds(&frame) {
                    self.withheld.push((socket, message));
                    return Ok(());
                }
                let kinds = frame["modifications"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|add| {
                        super::driver::request(add)["kind"]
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
                    let carried = frame["args"][0]["request"]["records"].as_array();
                    *self.sent.entry("pushed records".to_owned()).or_default() +=
                        carried.map_or(0, |records| records.len() as u64);
                }
                let keeps = pushed && late.as_ref().is_some_and(|(late, _)| late(asked));
                let holds = late.as_ref().is_some_and(|(late, kept)| {
                    late("query") && (kind == "ModifyQuerySet" || !kept.is_empty())
                });
                *self.sent.entry(kind).or_default() += 1;
                let handed = forged.as_ref().unwrap_or(&message);
                let line = serde_json::json!({ "frame": handed }).to_string();
                let hears = self.hearing.is_none_or(|session| session == self.session);
                if let Some(heard) = self.heard.as_mut().filter(|_| hears) {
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
                    if let Some(heard) = self.heard.as_mut().filter(|_| hears) {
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
                        Some((late, kept))
                            if response || holds || (!kept.is_empty() && late("query")) =>
                        {
                            kept.push(input);
                        }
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

/// The frames [`Socket::severed`] cuts the socket after.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Severs {
    /// The first push carrying a record or a forward.
    Carried,
    /// The first push carrying a forward.
    Forward,
    /// The first action.
    Action,
    /// The first push of record `counter` sent prepared (docs/spec/fields/log.yaml, Hold).
    Prepared { counter: u64 },
}

/// The count a frame's number names.
fn count_of(number: &serde_json::Value) -> Option<u64> {
    number
        .as_u64()
        .or_else(|| number.as_f64()?.to_string().parse().ok())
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
