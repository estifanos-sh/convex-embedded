//! `entered <pack> [dir]`: what a session files into the partition it is bound to before the
//! deployment answers whom its token names (docs/spec/sync/auth/switch.yaml, `InPlace`, Paused,
//! Refreshed, Ends). The core is driven from `start` through its own supervisor, and the
//! deployment played answers every page read as the user the socket's last `Authenticate` named,
//! holding the identity read back until then. A store holds one page of user `a`'s rows; each
//! trial then names `b`, no one, or `a` again, at a start or at a refused token. Then the
//! mutations of the deployment's own a session sends (docs/spec/mutations/online.yaml, Barrier):
//! one called after a release-apart identity answer (E4), and two called while every token
//! fetch fails, in call order once one answers (E5). Last, a relaunch of a store holding one write
//! of `a` it never pushed, under a token naming `b`: the push goes before the identity answers,
//! is answered `unbound` and files nothing, and lands once `a` signs in again (E6); and against a
//! deployment of another contract answering that push after the identity read, it lands once a
//! deploy accepts, on the same socket (E7). Last, a signed-out store meeting such a deployment at
//! its start, a mutation of the deployment's own answered and a write committed while it stands, its
//! network lost and found, then a deploy: the write lands and a mutation called after it answers
//! (E8). And a first session with each of its store's transactions failed once: the store stands
//! and the identity it negotiated is admitted (E11), and the session holds its page once the
//! reconnect clock ran (E12; docs/spec/storage/end.md, Failed).

use bench_driver::scale::driver::TRACE;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Paused, Stand, TickEvent, Upgrade};
use storage::EmbeddedStore;
use value::{Object, Value};

use super::device::{Driven, Host, now, request, watch_args};
use super::driver::Served;

mod children;

const ISSUER: &str = "https://issuer.test";
const RUN: &str = "entered";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum User {
    A,
    B,
    Nobody,
}

impl User {
    const fn name(self) -> &'static str {
        match self {
            Self::A => "a",
            Self::B => "b",
            Self::Nobody => "",
        }
    }

    fn key(self) -> String {
        match self {
            Self::Nobody => String::new(),
            user => format!("{ISSUER}|{}", user.name()),
        }
    }

    fn partition(self) -> String {
        match self {
            Self::Nobody => "unauthenticated".to_owned(),
            user => user.key(),
        }
    }

    fn token(self, n: u32) -> String {
        let claims = format!(r#"{{"iss":"{ISSUER}","sub":"{}","n":{n}}}"#, self.name());
        let payload = super::driver::base64(claims.as_bytes())
            .replace('+', "-")
            .replace('/', "_");
        format!("e30.{}.{}{n}", payload.trim_end_matches('='), self.name())
    }

    fn named(token: &serde_json::Value) -> Self {
        match token.as_str().and_then(|token| token.rsplit('.').next()) {
            Some(signature) if signature.starts_with('a') => Self::A,
            Some(signature) if signature.starts_with('b') => Self::B,
            _ => Self::Nobody,
        }
    }

    fn identity(self) -> String {
        let identity = match self {
            Self::Nobody => "null".to_owned(),
            user => format!(
                r#"{{"tokenIdentifier":"{}","issuer":"{ISSUER}","subject":"{}"}}"#,
                user.key(),
                user.name()
            ),
        };
        format!(
            r#"{{"contractId":"{}","identityKey":"{}","identity":{identity},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID,
            self.key()
        )
    }
}

const FLIGHT: u32 = 201;

fn id(at: u32) -> String {
    super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    /// docs/spec/sync/replication.yaml, Mismatch: the identity read refused as a release apart.
    Apart,
    /// Every token the core asks for fails, as a provider's fetch does.
    Tokens,
    /// docs/spec/sync/replication.yaml, Unaccepted: a deployment of another wire contract, whose
    /// identity answer names it and which refuses each push typed.
    Foreign,
    /// docs/spec/sync/replication.yaml, Mismatch: the identity read refused typed, naming the
    /// contract the deployment expects, as a deployment of another wire contract refuses it.
    Refused,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    Not,
    InOrder,
    /// Each push answer reaches the device in a frame after the transition of its round.
    Late,
}

enum Pages {
    Whole(u32),
    Halves,
}

struct Deployment {
    socket: u32,
    version: (u64, u64, u64),
    next: (u64, u64),
    clock: u64,
    user: User,
    pages: Pages,
    served: Served,
    queries: BTreeMap<u64, serde_json::Value>,
    updates: Vec<String>,
    dirty: bool,
    holding: bool,
    unidentified: Option<u64>,
    tokens: Vec<String>,
    token: Option<String>,
    asked: u64,
    delivered: u64,
    round: u64,
    identity_round: Option<u64>,
    page_round: Option<u64>,
    fault: Fault,
    /// A mutation resent under its request id is the one first sent.
    requests: Vec<u64>,
    mutations: Vec<String>,
    /// docs/spec/mutations/admission.yaml, Partitioned
    pushing: Delivery,
    responses: Vec<String>,
    early: u64,
    unbound: u64,
    admitted: u64,
    refused: u64,
    /// Records a push carries as failed.
    failed: u64,
    connects: u64,
    /// Whether a mutation of the deployment's own is answered, committed at the next transition.
    answering: bool,
    /// The provider whose page froze: the token reads asked of it are never answered.
    frozen: Option<u32>,
    /// The provider of every token read the core asked, in order.
    asks: Vec<u32>,
    /// The token each provider's reads answer, where it is not the deployment's own.
    own: BTreeMap<u32, String>,
    /// The user each `Authenticate` named, in order.
    named: Vec<User>,
    carried: Vec<String>,
}

impl Deployment {
    fn new(user: User) -> Self {
        Self {
            socket: 0,
            version: (0, 0, 0),
            next: (0, 0),
            clock: 0,
            user: User::Nobody,
            pages: Pages::Whole(2),
            served: Served::default(),
            queries: BTreeMap::new(),
            updates: Vec::new(),
            dirty: false,
            holding: false,
            unidentified: None,
            tokens: Vec::new(),
            token: Some(user.token(0)),
            asked: 0,
            delivered: 0,
            round: 0,
            identity_round: None,
            page_round: None,
            fault: Fault::None,
            requests: Vec::new(),
            mutations: Vec::new(),
            pushing: Delivery::Not,
            responses: Vec::new(),
            early: 0,
            unbound: 0,
            admitted: 0,
            refused: 0,
            failed: 0,
            connects: 0,
            answering: false,
            frozen: None,
            asks: Vec::new(),
            own: BTreeMap::new(),
            named: Vec::new(),
            carried: Vec::new(),
        }
    }

    fn push(&mut self, frame: &serde_json::Value) {
        let request = &frame["args"][0]["request"];
        if self.pushing == Delivery::Not || request["kind"] != "batch" {
            return;
        }
        self.early += u64::from(self.holding);
        let records = request["records"].as_array().into_iter().flatten();
        self.failed += records.filter(|record| !record["x"].is_null()).count() as u64;
        let refusal = match self.fault {
            Fault::Foreign | Fault::Refused => Some(
                r#""result":"mismatch","errorData":{"code":"EMBEDDED_PROTOCOL_MISMATCH","message":"mismatch"}"#,
            ),
            Fault::Apart => {
                Some(r#""result":"ArgumentValidationError: Object contains extra field `request`""#)
            }
            Fault::None | Fault::Tokens => None,
        };
        if let Some(refusal) = refusal {
            self.refused += 1;
            self.responses.push(format!(
                r#"{{"type":"MutationResponse","requestId":{},"success":false,{refusal}}}"#,
                frame["requestId"].as_u64().unwrap_or(0)
            ));
            self.dirty = true;
            return;
        }
        let named = request["partition"]
            .as_str()
            .map_or_else(|| User::A.partition(), str::to_owned);
        let mut answers = Vec::new();
        for record in request["records"].as_array().into_iter().flatten() {
            let counter = record["c"].as_i64().unwrap_or(-1);
            if named != self.user.partition() {
                self.unbound += 1;
                answers.push(format!(
                    r#"{{"outcome":"unbound","readyThrough":{},"rows":[]}}"#,
                    counter - 1
                ));
                continue;
            }
            self.admitted += 1;
            self.carried
                .push(record["s"].as_str().unwrap_or_default().to_owned());
            let ids: Vec<&str> = record["i"]
                .as_str()
                .unwrap_or_default()
                .split(',')
                .collect();
            let from = record["a"]["from"]
                .as_u64()
                .unwrap_or_else(|| u64::from(FLIGHT));
            let rows: Vec<String> = ids.iter().enumerate().map(|(at, row)| {
                let n = from + at as u64;
                format!(r#"{{"table":"watch","rowId":"{row}","fields":{{"_id":"{row}","_creationTime":1,"run":"{RUN}","n":{n},"body":"{n}:"}}}}"#)
            }).collect();
            answers.push(format!(
                r#"{{"outcome":"none","readyThrough":{counter},"rows":[[{}]],"effects":{{"inserts":[{}],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                rows.join(","), serde_json::to_string(&ids).unwrap_or_default()
            ));
        }
        self.responses.push(format!(
            r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
            frame["requestId"].as_u64().unwrap_or(0),
            answers.join(","),
            super::driver::timestamp(self.clock + 1),
        ));
        self.dirty = true;
    }

    fn rows(&self, user: User) -> std::ops::Range<u32> {
        match user {
            User::A => match self.pages {
                Pages::Whole(rows) => 1..rows + 1,
                Pages::Halves => 1..3,
            },
            User::B => 101..104,
            User::Nobody => 0..0,
        }
    }

    fn page(&self, user: User) -> String {
        let (mut members, mut changes, mut spliced) = (Vec::new(), Vec::new(), Vec::new());
        for (index, at) in self.rows(user).enumerate() {
            let id = id(at);
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}","n":{at},"body":"{}"}}}}"#,
                user.name()
            ));
            spliced.push(format!(
                r#"{{"path":"/{index}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        format!(
            r#"{{"pages":[{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"{}:{}"}}],"spans":[{{"at":0}}]}}"#,
            members.join(","),
            changes.join(","),
            vec!["null"; spliced.len()].join(","),
            spliced.join(","),
            user.name(),
            spliced.len()
        )
    }

    fn update(query: u64, value: &str) -> String {
        format!(r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#)
    }

    fn answer(&mut self, query: u64, request: &serde_json::Value) -> Result<(), String> {
        let value = match request["kind"].as_str() {
            Some("identity") => {
                self.identity_round.get_or_insert(self.round);
                if self.holding {
                    self.unidentified = Some(query);
                    return Ok(());
                }
                if self.fault == Fault::Apart {
                    self.updates.push(format!(
                        r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"ArgumentValidationError: Object contains extra field `request`","logLines":[],"errorData":null}}"#
                    ));
                    return Ok(());
                }
                if self.fault == Fault::Refused {
                    self.updates.push(format!(
                        r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"Embedded identity request has no supported wire contract.","logLines":[],"errorData":{{"code":"EMBEDDED_PROTOCOL_MISMATCH","expected":["{}"],"message":"Embedded identity request has no supported wire contract.","received":["{}"]}}}}"#,
                        "0".repeat(64),
                        storage::CURRENT_WIRE_CONTRACT_ID
                    ));
                    return Ok(());
                }
                if self.fault == Fault::Foreign {
                    self.user
                        .identity()
                        .replace(storage::CURRENT_WIRE_CONTRACT_ID, &"0".repeat(64))
                } else {
                    self.user.identity()
                }
            }
            Some("open") => {
                self.page_round.get_or_insert(self.round);
                self.asked += 1;
                self.page(self.user)
            }
            Some("rerun") if matches!(self.pages, Pages::Halves) => children::halves(),
            Some("rows") if matches!(self.pages, Pages::Halves) => {
                if request["at"] == 0 {
                    r#"{"split":true}"#.to_owned()
                } else {
                    r#"{"holds":true}"#.to_owned()
                }
            }
            Some("rows") => {
                self.page_round.get_or_insert(self.round);
                self.asked += 1;
                let page: serde_json::Value = serde_json::from_str(&self.page(self.user))
                    .map_err(|error| error.to_string())?;
                self.served.repage(request, page["pages"][0].clone());
                match self.served.answer(query, request) {
                    Some(answer) => answer?,
                    None => return Ok(()),
                }
            }
            _ => return Ok(()),
        };
        if request["kind"] != "identity" {
            self.delivered += 1;
        }
        self.updates.push(Self::update(query, &value));
        Ok(())
    }

    fn reply(&mut self, message: &str) -> Result<(), String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("Authenticate") => {
                self.user = User::named(&frame["value"]);
                self.named.push(self.user);
                self.next.1 = frame["baseVersion"].as_u64().unwrap_or(0) + 1;
                self.dirty = true;
                for (query, request) in self.queries.clone() {
                    self.answer(query, &request)?;
                }
            }
            Some("Mutation") => {
                let request = frame["requestId"].as_u64().unwrap_or_default();
                // A push call (a sealing one among them, docs/spec/sync/reclaim.yaml, Sealed) is
                // the device's own, never a mutation of the deployment's.
                if !self.requests.contains(&request) && frame["udfPath"] != "embedded:push" {
                    self.requests.push(request);
                    self.mutations
                        .push(frame["udfPath"].as_str().unwrap_or_default().to_owned());
                }
                self.push(&frame);
                if self.answering && frame["udfPath"] != "embedded:push" {
                    self.responses.push(format!(
                        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":null,"ts":"{}"}}"#,
                        super::driver::timestamp(self.clock + 1),
                    ));
                    self.dirty = true;
                }
            }
            Some("ModifyQuerySet") => {
                self.next.0 = frame["newVersion"].as_u64().unwrap_or(0);
                self.dirty = true;
                for modification in frame["modifications"].as_array().into_iter().flatten() {
                    let query = modification["queryId"].as_u64().unwrap_or(0);
                    if modification["type"] == "Remove" {
                        self.queries.remove(&query);
                        if self.unidentified == Some(query) {
                            self.unidentified = None;
                        }
                    }
                    if modification["type"] != "Add" {
                        continue;
                    }
                    let request = modification["args"][0]["request"].clone();
                    self.answer(query, &request)?;
                    self.queries.insert(query, request);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn transition(&mut self) -> Option<CoreInput<'static>> {
        if !std::mem::take(&mut self.dirty) && self.updates.is_empty() {
            return None;
        }
        let (set, identity, ts) = self.version;
        self.clock += 1;
        let end = (self.next.0, self.next.1, self.clock);
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":{identity},"ts":"{}"}},"endVersion":{{"querySet":{},"identity":{},"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(ts),
            end.0,
            end.1,
            super::driver::timestamp(end.2),
            std::mem::take(&mut self.updates).join(",")
        );
        self.version = end;
        self.round += 1;
        Some(CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        })
    }

    fn settle(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            let heard = driven.heard.get_or_insert_with(Vec::new);
            for effect in heard.iter() {
                let CoreEffect::Auth { op, provider, .. } = effect else {
                    continue;
                };
                self.asks.push(*provider);
                if self.frozen == Some(*provider) {
                    continue;
                }
                if self.fault == Fault::Tokens {
                    replies.push(CoreInput::Token {
                        op: *op,
                        token: None,
                        failure: Some(binding::HostFailure {
                            kind: binding::HostFailureKind::Provider,
                            message: "the provider failed".to_owned(),
                        }),
                    });
                } else if let Some(token) = self.own.get(provider) {
                    replies.push(CoreInput::Token {
                        op: *op,
                        token: Some(token.clone()),
                        failure: None,
                    });
                } else {
                    let token = if self.tokens.is_empty() {
                        self.token.clone()
                    } else {
                        Some(self.tokens.remove(0))
                    };
                    replies.push(CoreInput::Token {
                        op: *op,
                        token,
                        failure: None,
                    });
                }
            }
            heard.retain(|effect| !matches!(effect, CoreEffect::Auth { .. }));
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.connects += 1;
                        self.socket = socket;
                        self.version = (0, 0, 0);
                        self.next = (0, 0);
                        self.user = User::Nobody;
                        self.queries.clear();
                        self.updates.clear();
                        self.unidentified = None;
                        self.round = 0;
                        self.identity_round = None;
                        self.page_round = None;
                        self.served.clear();
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { socket, message } if socket == self.socket => {
                        self.reply(&message)?;
                    }
                    _ => {}
                }
            }
            let socket = self.socket;
            let responses = self
                .responses
                .drain(..)
                .map(|text| CoreInput::Frame {
                    socket,
                    text: text.into(),
                })
                .collect::<Vec<_>>();
            if self.pushing == Delivery::Late {
                replies.extend(self.transition());
                if !replies.is_empty() && !responses.is_empty() {
                    driven.drive(std::mem::take(&mut replies))?;
                }
                self.dirty |= !responses.is_empty();
                replies.extend(responses);
            } else {
                replies.extend(responses);
                replies.extend(self.transition());
            }
            if replies.is_empty() {
                return Ok(());
            }
            driven.drive(replies)?;
        }
    }

    fn identify(&mut self, driven: &mut Driven) -> Result<(), String> {
        self.holding = false;
        let query = self
            .unidentified
            .take()
            .ok_or("the session reads no identity")?;
        self.updates
            .push(Self::update(query, &self.user.identity()));
        self.settle(driven)
    }

    /// A deploy bringing the deployment to the device's contract: the identity read answers anew
    /// on the open socket.
    fn deploy(&mut self, driven: &mut Driven) -> Result<(), String> {
        self.fault = Fault::None;
        for (query, request) in self.queries.clone() {
            if request["kind"] == "identity" {
                self.answer(query, &request)?;
            }
        }
        self.dirty = true;
        self.settle(driven)
    }

    fn refuse(&mut self, driven: &mut Driven) -> Result<(), String> {
        let text = format!(
            r#"{{"type":"AuthError","error":"expired","baseVersion":{},"authUpdateAttempted":true}}"#,
            self.version.1
        );
        let refused = self.socket;
        driven.drive(vec![CoreInput::Frame {
            socket: refused,
            text: text.into(),
        }])?;
        for _ in 0..64 {
            self.settle(driven)?;
            if self.socket != refused && self.round > 0 {
                return Ok(());
            }
            driven.step += 60_000;
            driven.drive(Vec::new())?;
        }
        Err("the refused session never connected again".to_owned())
    }
}

fn client(driven: &mut Driven, root: &str) -> Result<u32, String> {
    if let Some(failure) = driven.install(root.to_owned(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    driven.heard = Some(Vec::new());
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Arrive { call, hosted: true }])?;
    match driven.settled(call) {
        Some(CoreAnswer::Provider { provider }) => Ok(provider),
        _ => Err("arrive numbered no provider".to_owned()),
    }
}

fn window(watch: u32, provider: u32) -> CoreInput<'static> {
    let mut request = request(
        CallKind::Query,
        "watch:window",
        &watch_args(RUN, &[("lo", 0.0), ("hi", 1000.0)]),
    );
    request.stand = Stand::Provider { provider };
    CoreInput::Watch {
        watch,
        provider,
        request,
        hosted: true,
    }
}

fn source(driven: &mut Driven, provider: u32) -> CoreInput<'static> {
    CoreInput::Auth {
        call: driven.next_call(),
        provider,
        source: true,
        fresh: true,
    }
}

fn start(driven: &mut Driven, root: &str) -> Result<Vec<CoreInput<'static>>, String> {
    Ok(vec![
        CoreInput::Jobs { local: true },
        CoreInput::Start {
            call: driven.next_call(),
            options: super::device::remote_options(root)?,
        },
    ])
}

/// What the page holding the session, which never answers a token read, does in E9.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// None: the live page alone, the control.
    Alone,
    /// It leaves, as a frozen page's suspend tells its leader (docs/spec/sync/auth/claims.yaml,
    /// Frozen).
    Frozen,
    /// Its page turns hidden and stays attached (docs/spec/sync/auth/claims.yaml, Shown).
    Hidden,
    /// The live page turns hidden first, then it: every page hidden, the latest holder keeps it,
    /// and, hidden again, keeps it across a reopen of the store instance.
    Every,
}

/// A page that holds the session and never answers a token read, and what follows its turn.
struct Handed {
    /// Token reads asked of the stuck page before its turn.
    stuck: u64,
    /// Sockets connected before its turn.
    early: u64,
    /// Token reads asked of the live page in the turns its turn ran.
    reasked: u64,
    /// Token reads asked of the hidden page once it is shown again.
    retaken: u64,
    /// Every page hidden, the latest holder hidden again and the instance reopened under it
    /// (docs/spec/storage/end.md, Reopen): the sockets the session then connected, which only the
    /// page hidden first could authenticate, and the token reads asked of the latest holder.
    reopened: (u64, u64),
    connects: u64,
    /// The deployment was authenticated as the live page's user.
    named: bool,
    /// What each tick said the session waited on to sign in, a repeat dropped.
    paused: Vec<Option<Paused>>,
}

fn attached(driven: &mut Driven, worker: &str) -> Result<u32, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Attach {
        call,
        worker: worker.to_owned(),
        client: worker.to_owned(),
        generation: 1,
        hosted: true,
        carries: true,
        held: false,
        reset: false,
        carried: Vec::new(),
    }])?;
    match driven.settled(call) {
        Some(CoreAnswer::Attached { provider, .. }) => Ok(provider),
        _ => Err(format!("{worker} attached to no provider")),
    }
}

fn visibility(provider: u32, visible: bool) -> CoreInput<'static> {
    CoreInput::Visibility { provider, visible }
}

/// E9: two pages replicate, the latest to set its source holding the session; it stops answering
/// token reads before the first. Then it leaves, or turns hidden (`turn`).
fn handed(pack: &str, path: &Path, turn: Turn) -> Result<Handed, String> {
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    driven.heard = Some(Vec::new());
    let live = attached(&mut driven, "live")?;
    let mut deployment = Deployment::new(User::A);
    let mut inputs = vec![source(&mut driven, live)];
    let mut frozen = None;
    if turn != Turn::Alone {
        let stuck = attached(&mut driven, "frozen")?;
        frozen = Some(stuck);
        deployment.frozen = frozen;
        inputs.push(source(&mut driven, stuck));
    }
    inputs.extend(start(&mut driven, &root)?);
    inputs.push(window(1, live));
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    let stuck = deployment
        .asks
        .iter()
        .filter(|asked| Some(**asked) == deployment.frozen)
        .count() as u64;
    let early = deployment.connects;
    match (turn, frozen) {
        (Turn::Frozen, _) => driven.drive(vec![CoreInput::Gone {
            worker: "frozen".to_owned(),
        }])?,
        (Turn::Hidden, Some(hidden)) => driven.drive(vec![visibility(hidden, false)])?,
        (Turn::Every, Some(hidden)) => {
            driven.drive(vec![visibility(live, false)])?;
            driven.drive(vec![visibility(hidden, false)])?;
            driven.drive(vec![visibility(hidden, false)])?;
        }
        _ => {}
    }
    let reasked = driven
        .heard
        .iter()
        .flatten()
        .filter(|effect| matches!(effect, CoreEffect::Auth { provider, .. } if *provider == live))
        .count() as u64;
    deployment.settle(&mut driven)?;
    let mut paused = Vec::new();
    for effect in driven.heard.iter().flatten() {
        if let CoreEffect::Tick { tick } = effect
            && let Some(pending) = &tick.pending
            && paused.last() != Some(&pending.paused)
        {
            paused.push(pending.paused);
        }
    }
    let mut retaken = 0;
    if let (Turn::Hidden, Some(hidden)) = (turn, frozen) {
        driven.heard = Some(Vec::new());
        driven.drive(vec![visibility(hidden, true)])?;
        retaken = driven
            .heard
            .iter()
            .flatten()
            .filter(
                |effect| matches!(effect, CoreEffect::Auth { provider, .. } if *provider == hidden),
            )
            .count() as u64;
    }
    let connects = deployment.connects;
    let reopened = match (turn, frozen) {
        (Turn::Every, Some(hidden)) => reopen(&mut driven, &mut deployment, hidden)?,
        _ => (0, 0),
    };
    Ok(Handed {
        paused,
        stuck,
        reopened,
        early: if turn == Turn::Alone { 0 } else { early },
        reasked,
        retaken,
        connects,
        named: deployment.user == User::A,
    })
}

/// The store instance ended under the core and reopened (docs/spec/storage/end.md, Reopen), each
/// socket it closes answered closed: the sockets connected since, and the token reads asked of
/// `holder`.
fn reopen(
    driven: &mut Driven,
    deployment: &mut Deployment,
    holder: u32,
) -> Result<(u64, u64), String> {
    let (connects, before) = (deployment.connects, deployment.asks.len());
    driven.core.crash();
    driven.drive(Vec::new())?;
    for _ in 0..16 {
        deployment.settle(driven)?;
        let closes = driven
            .heard
            .iter_mut()
            .flat_map(std::mem::take)
            .filter_map(|effect| match effect {
                CoreEffect::Close { socket } => Some(CoreInput::Closed {
                    socket,
                    reason: "the core closed it".to_owned(),
                    code: None,
                }),
                _ => None,
            })
            .collect::<Vec<_>>();
        if closes.is_empty() {
            break;
        }
        driven.drive(closes)?;
    }
    let after = deployment.asks.get(before..).unwrap_or_default();
    let asked = after.iter().filter(|asked| **asked == holder).count() as u64;
    Ok((deployment.connects - connects, asked))
}

fn frozen(pack: &str, dir: &Path) -> Result<bool, String> {
    let frozen = handed(pack, &dir.join("frozen"), Turn::Frozen)?;
    let control = handed(pack, &dir.join("control"), Turn::Alone)?;
    let held = frozen.stuck > 0
        && frozen.early == 0
        && frozen.reasked > 0
        && frozen.connects == control.connects
        && frozen.named
        && frozen.paused.contains(&Some(Paused::Token))
        && frozen.paused.last() == Some(&None);
    println!(
        "{}",
        super::gate(
            "E9",
            "a frozen holder's token read, its page left: asked again of the live page",
            "token reads asked of the live page in the turns the leave ran",
            (1, 1),
            (frozen.reasked, frozen.reasked),
            &format!(
                "> 0, {} reads stuck on the frozen page and {} sockets before it left (> 0, = 0), {} sockets after (= {}, the live page alone), the deployment named the live page's user: {}, paused per tick {:?} (token, then none)",
                frozen.stuck,
                frozen.early,
                frozen.connects,
                control.connects,
                frozen.named,
                frozen.paused
            ),
            held
        )
    );
    let hidden = handed(pack, &dir.join("hidden"), Turn::Hidden)?;
    let every = handed(pack, &dir.join("every"), Turn::Every)?;
    let shown = hidden.stuck > 0
        && hidden.early == 0
        && hidden.reasked > 0
        && hidden.connects == control.connects
        && hidden.named
        && hidden.paused.contains(&Some(Paused::Token))
        && hidden.paused.last() == Some(&None)
        && hidden.retaken > 0
        && every.stuck > 0
        && every.reasked == 0
        && every.connects == 0
        && every.reopened.0 == 0
        && every.reopened.1 > 0;
    println!(
        "{}",
        super::gate(
            "E9",
            "a hidden holder's token read, its page attached: asked of the visible page",
            "token reads asked of the visible page in the turn the hide ran",
            (1, 1),
            (hidden.reasked, hidden.reasked),
            &format!(
                "> 0, {} reads stuck on the hidden page and {} sockets before it hid (> 0, = 0), {} sockets after (= {}, the live page alone), the deployment named the visible page's user: {}, paused per tick {:?} (token, then none), {} reads asked of the hidden page shown again (> 0); every page hidden: {} reads stuck on the latest holder, {} asked of the page hidden first, {} sockets (> 0, = 0, = 0); the latest holder hidden again and the instance reopened: {} sockets (= 0), {} reads asked of the latest holder (> 0)",
                hidden.stuck,
                hidden.early,
                hidden.connects,
                control.connects,
                hidden.named,
                hidden.paused,
                hidden.retaken,
                every.stuck,
                every.reasked,
                every.connects,
                every.reopened.0,
                every.reopened.1
            ),
            shown
        )
    );
    let outranked = outranked(pack, &dir.join("outranked"))?;
    let authenticated = outranked.0.iter().filter(|user| **user == User::B).count() as u64;
    let kept = outranked.1 > 0 && authenticated == 0;
    println!(
        "{}",
        super::gate(
            "E9",
            "a hidden served holder and a visible carried source the store has left: the holder keeps the session",
            "sockets authenticated as the carried source's user",
            (1, 1),
            (authenticated, authenticated),
            &format!(
                "= 0, the deployment named {:?} in turn, {} token reads asked of the carried page (> 0, its subject read)",
                outranked.0, outranked.1
            ),
            kept
        )
    );
    Ok(held && shown && kept)
}

/// E9: a page holds the session as `a`, the store serving it, and turns hidden; a second page then
/// carries a source naming `b`, whom the store has left, and stays visible
/// (docs/spec/sync/auth/claims.yaml, Fresh, Shown). Answers the users each `Authenticate` named,
/// and the token reads asked of the carried page.
fn outranked(pack: &str, path: &Path) -> Result<(Vec<User>, u64), String> {
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    driven.heard = Some(Vec::new());
    let holder = attached(&mut driven, "holder")?;
    let mut deployment = Deployment::new(User::A);
    let mut inputs = vec![source(&mut driven, holder)];
    inputs.extend(start(&mut driven, &root)?);
    inputs.push(window(1, holder));
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    driven.drive(vec![visibility(holder, false)])?;
    deployment.settle(&mut driven)?;
    let carrier = attached(&mut driven, "carrier")?;
    deployment.own.insert(carrier, User::B.token(1));
    let before = deployment.asks.len();
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Auth {
        call,
        provider: carrier,
        source: true,
        fresh: false,
    }])?;
    deployment.settle(&mut driven)?;
    let asked = deployment
        .asks
        .get(before..)
        .unwrap_or_default()
        .iter()
        .filter(|asked| **asked == carrier)
        .count() as u64;
    Ok((deployment.named, asked))
}

/// What the partition of `a` holds.
struct Held {
    key: String,
    mine: u64,
    foreign: u64,
    pages: Vec<String>,
}

fn held(db: &str, schema: &storage::StoreSchema) -> Result<Held, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let store = EmbeddedStore::open(
        db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(failed)?;
    store.migration().prepare(schema).map_err(failed)?;
    let key = store.standing().key();
    store
        .identity()
        .write(&User::A.partition(), None, None)
        .map_err(failed)?;
    let count = |rows: std::ops::RangeInclusive<u32>| {
        let mut count = 0;
        for at in rows {
            count += u64::from(
                store
                    .doc()
                    .image("watch", &id(at))
                    .map_err(failed)?
                    .is_some(),
            );
        }
        Ok::<_, String>(count)
    };
    let pages = store
        .remote()
        .held()
        .list()
        .map_err(failed)?
        .into_iter()
        .map(|page| page.subscription)
        .collect();
    Ok(Held {
        key,
        mine: count(1..=3)?,
        foreign: count(101..=103)?,
        pages,
    })
}

struct Established {
    host: Host,
    db: String,
    root: String,
    schema: storage::StoreSchema,
    held: Held,
    rounds: u64,
}

fn established(pack: &str, path: &Path) -> Result<Established, String> {
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|_| Ok(()))?;
    let schema = super::device::schema(&super::device::place(pack, &path.join("laid"))?)?;
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::A);
    let mut inputs = vec![source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    inputs.push(window(1, provider));
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    let rounds = match (deployment.identity_round, deployment.page_round) {
        (Some(identity), Some(page)) => page - identity + 1,
        _ => return Err("the first session asked no page".to_owned()),
    };
    let host = driven.ended();
    let db = path.join("device.db").to_string_lossy().into_owned();
    let held = held(&db, &schema)?;
    if held.key != User::A.partition() || held.mine != 2 || held.pages.len() != 1 {
        return Err(format!(
            "the first session left {} rows and {} pages in {:?}",
            held.mine,
            held.pages.len(),
            held.key
        ));
    }
    Ok(Established {
        host,
        db,
        root,
        schema,
        held,
        rounds,
    })
}

/// What a signed-in first session left, one of its store's transactions failed once.
struct Unread {
    /// The transactions the session began, from its source set to its page held.
    began: u64,
    /// Whether the failure armed was taken.
    taken: bool,
    /// Whether the store stood: no turn answered that it had failed.
    stood: bool,
    /// What the provider was told of its admission, in order.
    told: Vec<bool>,
    /// The reconnect clock's minutes stepped until the session's watch held a value.
    steps: u64,
    /// Whether replication ended: the core told its host so.
    ended: bool,
    held: Held,
}

/// E11: a first session of user `a` over a store that stands in `a`'s partition and holds no
/// page, the transaction `armed` skips to failed once (docs/spec/storage/end.md, Failed).
fn unread(pack: &str, path: &Path, armed: Option<(u64, u64)>) -> Result<Unread, String> {
    let arm = |armed| {
        std::mem::replace(
            &mut *storage::UNREAD
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            armed,
        )
    };
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|store| {
        store.identity().write(&User::A.partition(), None, None)
    })?;
    let schema = super::device::schema(&super::device::place(pack, &path.join("laid"))?)?;
    let provider = client(&mut driven, &root)?;
    driven.others = Some(Vec::new());
    let mut deployment = Deployment::new(User::A);
    let mut inputs = vec![source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    inputs.push(window(1, provider));
    let before = storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed);
    arm(armed);
    let mut stood = driven
        .drive(inputs)
        .and_then(|()| deployment.settle(&mut driven))
        .is_ok();
    let taken = arm(None).is_none();
    // docs/spec/runtime/kernel.yaml, Supervised: a session a failure ended starts again once the
    // reconnect clock lets it.
    let mut steps = 0;
    while stood && answered(&driven, 1) != "value" && steps < 8 {
        steps += 1;
        driven.step += 60_000;
        stood = driven
            .drive(Vec::new())
            .and_then(|()| deployment.settle(&mut driven))
            .is_ok();
    }
    let began = storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) - before;
    let told = reports(&mut driven, provider);
    let ended = driven
        .heard
        .iter()
        .flatten()
        .any(|effect| matches!(effect, CoreEffect::Ended { .. }));
    drop(driven);
    let db = path.join("device.db").to_string_lossy().into_owned();
    Ok(Unread {
        began,
        taken,
        stood,
        told,
        steps,
        ended,
        held: held(&db, &schema)?,
    })
}

/// E11 and E12: [`unread`] with each of the session's transactions failed once, a fresh device a
/// transaction. E11: the store stands at every one, and a session that holds its page told its
/// provider once that it is authenticated, as the session no failure touched does
/// (docs/spec/runtime/kernel.yaml, Admitted, Broken). E12: every session holds its page, at once
/// or, where the failure ended its session, after the restart the reconnect clock allows
/// (docs/spec/runtime/kernel.yaml, Supervised; docs/spec/storage/end.md, Failed).
fn unreads(pack: &str, dir: &Path) -> Result<bool, String> {
    let whole =
        |held: &Held| held.key == User::A.partition() && held.mine == 2 && held.pages.len() == 1;
    let clean = unread(pack, &dir.join("unread"), None)?;
    if !clean.stood || !whole(&clean.held) || clean.told != [true] || clean.steps != 0 {
        return Err("the session no failure touched did not hold its page".to_owned());
    }
    let (mut broken, mut pageless, mut untold) = (Vec::new(), Vec::new(), Vec::new());
    let (mut ended, mut untaken) = (0_u64, 0_u64);
    for skip in 0..clean.began {
        let one = unread(pack, &dir.join("unread"), Some((skip, 1)))?;
        if !one.stood {
            broken.push(skip);
        } else if !whole(&one.held) {
            pageless.push(skip);
        } else if one.told != [true] {
            untold.push(skip);
        }
        ended += u64::from(one.ended);
        untaken += u64::from(!one.taken);
    }
    let lost = (broken.len() + untold.len()) as u64 + untaken;
    println!(
        "{}",
        super::gate(
            "E11",
            "a signed-in start, each transaction failed once: the store stands and its provider is told",
            "devices whose store ended or whose provider was not told once",
            (clean.began, clean.began),
            (lost, lost),
            &format!(
                "= 0, of {} transactions the store ended at {broken:?}, a session holding its page told its provider other than once at {untold:?}, the failure was not taken at {untaken}",
                clean.began
            ),
            lost == 0
        )
    );
    let unheld = pageless.len() as u64;
    println!(
        "{}",
        super::gate(
            "E12",
            "a signed-in start, each transaction failed once: the session holds its page once the reconnect clock ran",
            "devices whose session held no page after 8 minutes of the reconnect clock",
            (clean.began, clean.began),
            (unheld, unheld),
            &format!(
                "= 0, of {} transactions the session held no page at {pageless:?}; the core told its host replication ended at {ended}",
                clean.began
            ),
            unheld == 0
        )
    );
    Ok(lost == 0 && unheld == 0)
}

struct Carried {
    began: u64,
    taken: bool,
    stood: bool,
    exact: bool,
    key: String,
    sent: usize,
    missing: usize,
    duplicate: usize,
    pages: usize,
    replays: usize,
    renames: usize,
    receipts: usize,
}

#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
fn matched<T: Copy + PartialEq + std::fmt::Debug>(
    fault: Option<(u64, u64)>,
    field: std::fmt::Arguments<'_>,
    got: T,
    expected: T,
) -> bool {
    if got == expected {
        return true;
    }
    eprintln!("E13 {fault:?} {field}: got {got:?}, expected {expected:?}");
    false
}

/// E13: three frozen calls, with one, two and three inserts, returned to their partition after
/// an emptied open. Only the move from its held identity answer onward is faulted.
/// docs/spec/storage/outbox.md, Reconcile
#[expect(
    clippy::too_many_lines,
    reason = "one fresh device's setup, move and observations"
)]
fn carrying(pack: &str, path: &Path, armed: Option<(u64, u64)>) -> Result<Carried, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|store| {
        store.identity().write(&User::A.partition(), None, None)
    })?;
    if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
        return Err(failure.message);
    }
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Attach {
        call,
        worker: "carry/1".to_owned(),
        client: "carry".to_owned(),
        generation: 1,
        hosted: true,
        carries: true,
        held: false,
        reset: false,
        carried: Vec::new(),
    }])?;
    if !matches!(driven.settled(call), Some(CoreAnswer::Attached { .. })) {
        return Err("the carrying client did not attach".to_owned());
    }
    driven.drive(vec![CoreInput::Jobs { local: true }])?;
    for (at, (count, from)) in [(1, 201), (2, 211), (3, 221)].into_iter().enumerate() {
        let call = driven.next_call();
        let mut request = request(
            CallKind::Mutation,
            "watch:seed",
            &watch_args(
                RUN,
                &[
                    ("count", f64::from(count)),
                    ("bytes", 4.0),
                    ("from", f64::from(from)),
                ],
            ),
        );
        request.replay = Some(binding::Replay {
            mutation_id: format!("carry-{at}"),
            owner: "carry".to_owned(),
            carried: false,
        });
        driven.drive(vec![CoreInput::Call { call, request }])?;
        if !matches!(driven.settled(call), Some(CoreAnswer::Returned { .. })) {
            return Err(format!("carried call {at} did not commit"));
        }
    }
    let host = driven.ended();
    let db = path.join("device.db").to_string_lossy().into_owned();
    let schema = super::device::schema(&super::device::place(pack, &path.join("laid"))?)?;
    let expected = {
        let store = EmbeddedStore::open_emptied(
            &db,
            "",
            super::driver::SIGNED_OUT,
            [19; 32],
            crate::KEY,
            now(1000),
        )
        .map_err(failed)?;
        store.migration().prepare(&schema).map_err(failed)?;
        store
            .identity()
            .write(&User::A.partition(), None, None)
            .map_err(failed)?;
        let carried = store.outbox().carry().map_err(failed)?;
        if carried.len() != 3
            || carried.iter().map(|call| call.inserts.len()).sum::<usize>() != 6
            || carried.iter().any(|call| call.receipt.is_none())
            || store.remote().pending().read().map_err(failed)?.mutations != 0
        {
            return Err(
                "the fixture did not freeze three unqueued calls, six ids and three receipts"
                    .to_owned(),
            );
        }
        store
            .identity()
            .write(&User::B.partition(), None, None)
            .map_err(failed)?;
        carried
    };
    let mut driven = Driven::after(host, &db, true, 20, 2000)?;
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::A);
    deployment.pushing = Delivery::InOrder;
    deployment.holding = true;
    let mut inputs = vec![source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    *storage::REPLAYED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Vec::new());
    let before = storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed);
    *storage::UNREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = armed;
    let stood = deployment
        .identify(&mut driven)
        .and_then(|()| {
            for _ in 0..8 {
                if deployment.carried.len() >= 3 {
                    break;
                }
                driven.step += 60_000;
                driven.drive(Vec::new())?;
                deployment.settle(&mut driven)?;
            }
            Ok(())
        })
        .is_ok();
    let taken = storage::UNREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .is_none();
    let began = storage::TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) - before;
    let recorded = storage::REPLAYED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .unwrap_or_default();
    let delivered = deployment.carried.clone();
    let mut missing = 0;
    let mut duplicate = 0;
    for call in &expected {
        let received = delivered.iter().filter(|id| **id == call.id).count();
        missing += usize::from(received == 0);
        duplicate += received.saturating_sub(1);
    }
    // Observe a page on the same session without changing the faulted transaction positions.
    let page = stood
        && driven
            .drive(vec![window(1, provider)])
            .and_then(|()| deployment.settle(&mut driven))
            .is_ok();
    drop(driven);
    let replays = recorded.len();
    let renames = recorded.iter().map(|commit| commit.renames.len()).sum();
    let receipts = recorded
        .iter()
        .filter(|commit| commit.receipt.is_some())
        .count();
    let fresh: std::collections::BTreeSet<_> = recorded
        .iter()
        .flat_map(|commit| commit.renames.iter().map(|(_, after)| after))
        .collect();
    let store = EmbeddedStore::open(
        &db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(3000),
    )
    .map_err(failed)?;
    store.migration().prepare(&schema).map_err(failed)?;
    let pages = if page {
        store.remote().held().list().map_err(failed)?.len()
    } else {
        0
    };
    let key = store.standing().key();
    let mut exact = matched(
        armed,
        format_args!("(deliveries, replays, renames, distinct targets, receipts, partition)"),
        (
            delivered.len(),
            replays,
            renames,
            fresh.len(),
            receipts,
            &key,
        ),
        (3, 3, 6, 6, 3, &User::A.partition()),
    );
    for call in expected {
        let commits: Vec<_> = recorded
            .iter()
            .filter(|commit| commit.id == call.id)
            .collect();
        exact &= matched(
            armed,
            format_args!("{} (deliveries, commits)", call.id),
            (
                delivered.iter().filter(|id| **id == call.id).count(),
                commits.len(),
            ),
            (1, 1),
        );
        if let Some(commit) = commits.first() {
            exact &= matched(
                armed,
                format_args!("{} renames", call.id),
                commit.renames.len(),
                call.inserts.len(),
            );
            for (table, old) in &call.inserts {
                let pairs: Vec<_> = commit
                    .renames
                    .iter()
                    .filter(|(before, after)| before == old && after != old)
                    .collect();
                exact &= matched(
                    armed,
                    format_args!("{table}/{old} distinct renames in {:?}", commit.renames),
                    pairs.len(),
                    1,
                );
                if let Some((_, after)) = pairs.first() {
                    let old = value::RowId::decode(old).ok_or("a recorded id did not decode")?;
                    exact &= matched(
                        armed,
                        format_args!("{table}/{old:?} durable target"),
                        store.id().resolve(table, old).map_err(failed)?.id(),
                        after.as_str(),
                    );
                }
            }
            if let Some((owner, id, _)) = call.receipt {
                exact &= matched(
                    armed,
                    format_args!("{} replay receipt", call.id),
                    commit.receipt.as_ref(),
                    Some(&(owner.clone(), id.clone())),
                );
                let status = store
                    .mutation()
                    .receipt()
                    .read(&owner, &id)
                    .map_err(failed)?
                    .map(|receipt| receipt.status);
                exact &= matched(
                    armed,
                    format_args!("{owner}/{id} durable receipt"),
                    status,
                    Some(storage::MutationStatus::Committed),
                );
            }
        }
    }
    Ok(Carried {
        began,
        taken,
        stood,
        exact,
        key,
        sent: delivered.len(),
        missing,
        duplicate,
        pages,
        replays,
        renames,
        receipts,
    })
}

fn carries(pack: &str, dir: &Path) -> Result<bool, String> {
    let path = dir.join("carrying");
    let clean = carrying(pack, &path, None)?;
    if !clean.stood || !clean.exact {
        return Err(format!(
            "the unfaulted carry failed: stood={}, replays={}, renames={}, receipts={}, exact={}",
            clean.stood, clean.replays, clean.renames, clean.receipts, clean.exact
        ));
    }
    let (mut ended, mut inexact, mut untaken) = (Vec::new(), Vec::new(), Vec::new());
    let (mut missing, mut duplicate, mut pageless, mut overlap) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut lost_calls, mut repeated_calls) = (0, 0);
    let mut outcomes = BTreeMap::new();
    let mut lost = 0_u64;
    for skip in 0..clean.began {
        let one = carrying(pack, &path, Some((skip, 1)))?;
        lost += u64::from(!one.stood || !one.exact || !one.taken);
        if !one.stood {
            ended.push(skip);
        }
        if !one.exact {
            inexact.push(skip);
            *outcomes
                .entry((
                    one.key == User::A.partition(),
                    one.sent,
                    one.replays,
                    one.renames,
                    one.receipts,
                ))
                .or_insert(0_u64) += 1;
        }
        if !one.taken {
            untaken.push(skip);
        }
        if one.missing > 0 {
            missing.push(skip);
        }
        if one.duplicate > 0 {
            duplicate.push(skip);
        }
        if one.pages == 0 {
            pageless.push(skip);
        }
        if one.missing > 0 && one.pages == 0 {
            overlap.push(skip);
        }
        lost_calls += one.missing;
        repeated_calls += one.duplicate;
    }
    println!(
        "E13 delivery split: {}",
        serde_json::json!({
            "missing_positions": missing, "missing_devices": missing.len(), "missing_calls": lost_calls,
            "duplicate_positions": duplicate, "duplicate_devices": duplicate.len(), "extra_calls": repeated_calls,
            "post_sweep_pageless_positions": pageless, "post_sweep_pageless_devices": pageless.len(),
            "missing_pageless_positions": overlap, "missing_pageless_devices": overlap.len(),
        })
    );
    let pass = ended.is_empty() && inexact.is_empty() && untaken.is_empty();
    println!(
        "{}",
        super::gate(
            "E13",
            "a nonempty carry, each transaction failed once",
            "devices whose store ended or whose calls, renames or receipts were not exactly once",
            (clean.began, clean.began),
            (lost, lost),
            &format!(
                "= 0, of {} transactions ended at {ended:?}, inexact at {inexact:?}, untaken at {untaken:?}; each device carries 3 calls, 6 renames and 3 receipts; incomplete devices by (partition moved, calls received, replays, renames, receipts): {outcomes:?}",
                clean.began
            ),
            pass
        )
    );
    Ok(pass)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Trial {
    Unserved,
    Served,
    Refreshed,
    Refused,
    Kept,
}

impl Trial {
    const fn name(self) -> &'static str {
        match self {
            Self::Unserved => "start, the provider's token naming a user the store does not serve",
            Self::Served => {
                "start, the provider served and the session's token naming another user"
            }
            Self::Refreshed => "a refused token read again, naming another user",
            Self::Refused => "a refused token read again, naming no one",
            Self::Kept => "a refused token read again, naming the same user",
        }
    }
}

struct Filed {
    foreign: u64,
    lost: u64,
    gained: u64,
    pages: u64,
    results: u64,
    asked: u64,
    delivered: u64,
    sessions: u64,
    key: String,
}

fn filed(pack: &str, dir: &Path, trial: Trial) -> Result<Filed, String> {
    let Established {
        host,
        db,
        root,
        schema,
        held: before,
        ..
    } = established(pack, dir)?;
    let mut driven = Driven::after(host, &db, true, 8, 1000)?;
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::A);
    match trial {
        Trial::Unserved => deployment.token = Some(User::B.token(1)),
        Trial::Served => {
            deployment.tokens = vec![User::A.token(1)];
            deployment.token = Some(User::B.token(1));
        }
        Trial::Refreshed | Trial::Refused | Trial::Kept => {}
    }
    let mut inputs = vec![window(1, provider), source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    let sessions = driven.core.sessions();
    if matches!(trial, Trial::Unserved | Trial::Served) {
        deployment.holding = true;
    }
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    if matches!(trial, Trial::Refreshed | Trial::Refused | Trial::Kept) {
        deployment.pages = Pages::Whole(if trial == Trial::Kept { 3 } else { 2 });
        deployment.token = match trial {
            Trial::Kept => Some(User::A.token(2)),
            Trial::Refused => None,
            _ => Some(User::B.token(2)),
        };
        deployment.holding = true;
        driven.heard = Some(Vec::new());
        deployment.asked = 0;
        deployment.delivered = 0;
        deployment.refuse(&mut driven)?;
    }
    let (asked, delivered) = (deployment.asked, deployment.delivered);
    deployment.identify(&mut driven)?;
    let heard = driven.heard.take().unwrap_or_default();
    let moved = heard
        .iter()
        .position(|effect| matches!(effect, CoreEffect::Moved { .. }))
        .unwrap_or(heard.len());
    let results = heard[..moved]
        .iter()
        .map(|effect| match effect {
            CoreEffect::Tick { tick } => tick
                .events
                .iter()
                .filter(|event| matches!(event, TickEvent::Result { .. }))
                .count() as u64,
            _ => 0,
        })
        .sum();
    let sessions = driven.core.sessions() - sessions;
    drop(driven);
    let after = held(&db, &schema)?;
    Ok(Filed {
        foreign: after.foreign,
        lost: 2 - after.mine.min(2),
        gained: after.mine.saturating_sub(2),
        pages: after
            .pages
            .iter()
            .filter(|page| !before.pages.contains(page))
            .count() as u64,
        results,
        asked,
        delivered,
        sessions,
        key: after.key,
    })
}

/// docs/spec/mutations/online.yaml, Barrier
fn apart(pack: &str, path: &Path) -> Result<u64, String> {
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|_| Ok(()))?;
    client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::Nobody);
    deployment.token = None;
    deployment.fault = Fault::Apart;
    let inputs = start(&mut driven, &root)?;
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "sequencer:mark",
            &Value::Object(Object::new()),
        ),
    }])?;
    deployment.settle(&mut driven)?;
    Ok(deployment.mutations.len() as u64)
}

const ORDERED: [&str; 2] = ["sequencer:mark", "scheduler:begun"];

/// docs/spec/mutations/online.yaml, Barrier: the mutations of the deployment's own the session
/// sends once a token answers, called in [`ORDERED`] while its start's token fetch failed.
fn ordered(pack: &str, path: &Path) -> Result<Vec<String>, String> {
    let (mut driven, root) = Driven::prepared(pack, None, path, true, &|_| Ok(()))?;
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::A);
    deployment.fault = Fault::Tokens;
    let mut inputs = vec![source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    for name in ORDERED {
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, name, &Value::Object(Object::new())),
        }])?;
        deployment.settle(&mut driven)?;
    }
    deployment.fault = Fault::None;
    for _ in 0..64 {
        if deployment.mutations.len() >= ORDERED.len() {
            break;
        }
        driven.step += 60_000;
        driven.drive(Vec::new())?;
        deployment.settle(&mut driven)?;
    }
    Ok(deployment.mutations)
}

struct Flight {
    early: u64,
    unbound: u64,
    settled: u64,
    moved: String,
    sessions: u64,
    returned: u64,
    landed: u64,
    queued: u64,
    foreign: u64,
    steps: u64,
}

fn settlements(driven: &mut Driven) -> u64 {
    driven
        .heard
        .take()
        .unwrap_or_default()
        .iter()
        .map(|effect| match effect {
            CoreEffect::Tick { tick } => tick
                .events
                .iter()
                .filter(|event| matches!(event, TickEvent::Settlement { .. }))
                .count() as u64,
            _ => 0,
        })
        .sum()
}

/// A store of `a`'s holding one write it never pushed.
fn unpushed(pack: &str, dir: &Path) -> Result<Established, String> {
    let mut established = established(pack, dir)?;
    {
        let host = std::mem::take(&mut established.host);
        let mut driven = Driven::after(host, &established.db, true, 8, 1000)?;
        let provider = client(&mut driven, &established.root)?;
        let seed = Value::Object(
            [
                ("run", Value::String(RUN.to_owned())),
                ("count", Value::Float64(1.0)),
                ("bytes", Value::Float64(4.0)),
                ("from", Value::Float64(f64::from(FLIGHT))),
            ]
            .into_iter()
            .fold(Object::new(), |mut object, (name, value)| {
                object.insert(name, value);
                object
            }),
        );
        let source = source(&mut driven, provider);
        let call = driven.next_call();
        driven.drive(vec![
            source,
            CoreInput::Call {
                call,
                request: request(CallKind::Mutation, "watch:seed", &seed),
            },
        ])?;
        established.host = driven.ended();
    }
    Ok(established)
}

/// docs/spec/sync/auth/switch.yaml, Paused, Ends; docs/spec/mutations/admission.yaml, Unbound:
/// a store of `a`'s holding one write it never pushed is relaunched under a token naming `b`, the
/// identity read held back, then relaunched under `a` again.
fn flight(pack: &str, dir: &Path) -> Result<Flight, String> {
    let Established {
        host,
        db,
        root,
        schema,
        ..
    } = unpushed(pack, dir)?;
    let mut driven = Driven::after(host, &db, true, 9, 2000)?;
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::B);
    deployment.pushing = Delivery::InOrder;
    deployment.holding = true;
    let mut inputs = vec![window(1, provider), source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    let sessions = driven.core.sessions();
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    let early = deployment.early;
    deployment.identify(&mut driven)?;
    let settled = settlements(&mut driven);
    let unbound = deployment.unbound;
    let sessions = driven.core.sessions() - sessions;
    let host = driven.ended();
    let moved = EmbeddedStore::open(
        &db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(|error| error.to_string())?
    .standing()
    .key();
    let mut driven = Driven::after(host, &db, true, 10, 3000)?;
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::A);
    deployment.pushing = Delivery::InOrder;
    let mut inputs = vec![window(1, provider), source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    let steps = admitted(&mut deployment, &mut driven)?;
    let landed = settlements(&mut driven);
    drop(driven);
    let after = held(&db, &schema)?;
    let queued = queued(&db, &schema)?;

    Ok(Flight {
        early,
        unbound,
        settled,
        moved,
        sessions,
        returned: deployment.admitted,
        landed,
        queued,
        foreign: after.foreign,
        steps,
    })
}

/// The reconnect clock's minutes stepped until the deployment admits a record, each one a wait
/// the session made on elapsed time.
fn admitted(deployment: &mut Deployment, driven: &mut Driven) -> Result<u64, String> {
    let mut steps = 0;
    while deployment.admitted == 0 && steps < 8 {
        steps += 1;
        driven.step += 60_000;
        driven.drive(Vec::new())?;
        deployment.settle(driven)?;
    }
    Ok(steps)
}

fn queued(db: &str, schema: &storage::StoreSchema) -> Result<u64, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let store = EmbeddedStore::open(
        db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(failed)?;
    store.migration().prepare(schema).map_err(failed)?;
    Ok(store.remote().pending().read().map_err(failed)?.mutations as u64)
}

struct Crossed {
    refused: u64,
    failed: u64,
    settled: u64,
    connects: u64,
    steps: u64,
    admitted: u64,
    landed: u64,
    queued: u64,
}

/// docs/spec/sync/replication.yaml, Unaccepted: a store of `a`'s holding one write it never pushed
/// relaunches against a deployment of another contract, whose refusal of the push reaches the
/// device after the identity read's, then the deployment comes to the device's contract on that
/// socket.
fn crossed(pack: &str, dir: &Path, fault: Fault) -> Result<Crossed, String> {
    let Established {
        host,
        db,
        root,
        schema,
        ..
    } = unpushed(pack, dir)?;
    let mut driven = Driven::after(host, &db, true, 9, 2000)?;
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::A);
    deployment.pushing = Delivery::Late;
    deployment.fault = fault;
    let mut inputs = vec![window(1, provider), source(&mut driven, provider)];
    inputs.extend(start(&mut driven, &root)?);
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    let settled = settlements(&mut driven);
    deployment.deploy(&mut driven)?;
    let steps = admitted(&mut deployment, &mut driven)?;
    let landed = settlements(&mut driven);
    drop(driven);
    Ok(Crossed {
        refused: deployment.refused,
        failed: deployment.failed,
        settled,
        connects: deployment.connects,
        steps,
        admitted: deployment.admitted,
        landed,
        queued: queued(&db, &schema)?,
    })
}

fn refuted(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for (fault, name) in [
        (Fault::Foreign, "another contract's typed refusal"),
        (Fault::Apart, "a release apart's untyped refusal"),
    ] {
        pass &= refuted_by(pack, &dir.join(name.replace(' ', "-")), fault, name)?;
    }
    Ok(pass)
}

fn refuted_by(pack: &str, dir: &Path, fault: Fault, name: &str) -> Result<bool, String> {
    let crossed = crossed(pack, dir, fault)?;
    let held = crossed.refused == 1
        && crossed.failed == 0
        && crossed.settled == 0
        && crossed.connects == 1
        && crossed.steps == 0
        && crossed.admitted == 1
        && crossed.landed == 1
        && crossed.queued == 0;
    println!(
        "{}",
        super::gate(
            "E7",
            &format!(
                "relaunch, the store's one unpushed write, its push answered by {name} after the identity read's, then a deploy"
            ),
            "sockets connected",
            (1, 1),
            (crossed.connects, crossed.connects),
            &format!(
                "= 1, {} pushes refused (= 1), {} records sent again as failed (= 0), {} settled before the deploy (= 0), {} reconnect clock steps (= 0), then {} records admitted (= 1), {} settled (= 1), {} still queued (= 0)",
                crossed.refused,
                crossed.failed,
                crossed.settled,
                crossed.steps,
                crossed.admitted,
                crossed.landed,
                crossed.queued
            ),
            held
        )
    );
    Ok(held)
}

struct Waited {
    early: u64,
    marked: bool,
    connects: u64,
    steps: u64,
    admitted: u64,
    landed: u64,
    queued: u64,
    answered: bool,
}

fn mark(driven: &mut Driven) -> Result<u32, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "sequencer:mark",
            &Value::Object(Object::new()),
        ),
    }])?;
    Ok(call)
}

/// docs/spec/sync/replication.yaml, Mismatch, Unaccepted: a signed-out store meets a deployment of
/// another contract at its start, as the `mismatch` check's device does, holding a watch of a
/// replicated query (a scope no page of which opens while it stands), calls a mutation of the
/// deployment's own (docs/spec/queries/watches.yaml, Mismatch) and then commits a write while it
/// stands, loses its network and finds it again, and the deployment then comes to the device's
/// contract on that socket, where a mutation of the deployment's own is called again.
fn waited(pack: &str, dir: &Path, fault: Fault) -> Result<Waited, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    let schema = super::device::schema(&super::device::place(pack, &dir.join("laid"))?)?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let provider = client(&mut driven, &root)?;
    let mut deployment = Deployment::new(User::Nobody);
    deployment.token = None;
    deployment.pushing = Delivery::InOrder;
    deployment.fault = fault;
    deployment.answering = true;
    let mut inputs = vec![CoreInput::Watch {
        watch: 1,
        provider,
        request: request(
            CallKind::Query,
            "watch:window",
            &watch_args(RUN, &[("lo", 0.0), ("hi", 1000.0)]),
        ),
        hosted: true,
    }];
    inputs.extend(start(&mut driven, &root)?);
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    let call = mark(&mut driven)?;
    deployment.settle(&mut driven)?;
    let marked = driven.settled(call).is_some();
    let seed = Value::Object(
        [
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(4.0)),
            ("from", Value::Float64(f64::from(FLIGHT))),
        ]
        .into_iter()
        .fold(Object::new(), |mut object, (name, value)| {
            object.insert(name, value);
            object
        }),
    );
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "watch:seed", &seed),
    }])?;
    deployment.settle(&mut driven)?;
    let early = deployment.refused + deployment.admitted;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.settle(&mut driven)?;
    driven.drive(vec![CoreInput::Network { online: true }])?;
    deployment.settle(&mut driven)?;
    deployment.deploy(&mut driven)?;
    let call = mark(&mut driven)?;
    deployment.settle(&mut driven)?;
    let steps = admitted(&mut deployment, &mut driven)?;
    let answered = driven.settled(call).is_some();
    let landed = settlements(&mut driven);
    drop(driven);
    Ok(Waited {
        early,
        marked,
        connects: deployment.connects,
        steps,
        admitted: deployment.admitted,
        landed,
        queued: queued(&db, &schema)?,
        answered,
    })
}

/// What a fresh store's client signed in as `a` was handed while a deployment of another contract
/// stood, and once a deploy of the device's contract answered its identity read.
struct Stranded {
    /// Whether the status named a hold before the deploy.
    held: bool,
    /// The `onChange` reports before the deploy, then after it.
    reported: (Vec<bool>, Vec<bool>),
    /// What the watch made as the provider, then the one made as no provider, answered before the
    /// deploy: a value, a typed refusal, or nothing.
    answered: (&'static str, &'static str),
    /// What the provider's watch answered after the deploy.
    deployed: &'static str,
}

fn answered(driven: &Driven, watch: u32) -> &'static str {
    match (driven.shown(watch), driven.refused(watch)) {
        (_, Some(refusal)) if refusal.starts_with("EMBEDDED_OFFLINE") => "offline",
        (_, Some(_)) => "refused",
        (Some(_), None) => "value",
        (None, None) => "nothing",
    }
}

fn reports(driven: &mut Driven, provider: u32) -> Vec<bool> {
    driven
        .others
        .as_mut()
        .map(std::mem::take)
        .into_iter()
        .flatten()
        .filter_map(|effect| match effect {
            CoreEffect::Identity {
                provider: named,
                authenticated,
            } if named == provider => Some(authenticated),
            _ => None,
        })
        .collect()
}

/// docs/spec/sync/replication.yaml, Mismatch; docs/spec/queries/watches.yaml, Mismatch: a fresh
/// store whose client sets a source naming `a` and holds two watches, one made as its provider and
/// one as no provider, meets a deployment of another contract that refuses its identity read typed;
/// then a deploy of the device's contract answers that read anew on the same socket.
fn stranded(pack: &str, dir: &Path) -> Result<Stranded, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    let provider = client(&mut driven, &root)?;
    driven.others = Some(Vec::new());
    let mut deployment = Deployment::new(User::A);
    deployment.fault = Fault::Refused;
    let mut inputs = vec![source(&mut driven, provider), window(1, provider)];
    inputs.push(CoreInput::Watch {
        watch: 2,
        provider,
        request: request(
            CallKind::Query,
            "watch:window",
            &watch_args(RUN, &[("lo", 0.0), ("hi", 1000.0)]),
        ),
        hosted: true,
    });
    inputs.extend(start(&mut driven, &root)?);
    driven.drive(inputs)?;
    deployment.settle(&mut driven)?;
    let held = driven.heard.iter().flatten().any(
        |effect| matches!(effect, CoreEffect::Status { status } if status.upgrade != Upgrade::Current),
    );
    let before = reports(&mut driven, provider);
    let answers = (answered(&driven, 1), answered(&driven, 2));
    deployment.deploy(&mut driven)?;
    let after = reports(&mut driven, provider);
    Ok(Stranded {
        held,
        reported: (before, after),
        answered: answers,
        deployed: answered(&driven, 1),
    })
}

/// E10: [`stranded`], no wait ended by the hold, each by the deploy after it
/// (docs/spec/sync/replication.yaml, Unaccepted).
fn unstranded(pack: &str, dir: &Path) -> Result<bool, String> {
    let stranded = stranded(pack, dir)?;
    let (before, after) = &stranded.reported;
    let ended = u64::from(!before.is_empty()) + u64::from(stranded.answered.0 != "nothing");
    let held = stranded.held
        && before.is_empty()
        && stranded.answered == ("nothing", "value")
        && after.as_slice() == [true]
        && stranded.deployed == "value";
    println!(
        "{}",
        super::gate(
            "E10",
            "a fresh store signed in as `a` meets a deployment of another contract, then a deploy",
            "waits the hold ended: the token's report, then the provider's watch (= 0)",
            (1, 1),
            (ended, ended),
            &format!(
                "= 0, held {} (= true), reported {before:?} before the deploy (= []) and {after:?} after (= [true]), the provider's watch answered {} and the other {} (= nothing, value), the provider's watch after the deploy {} (= value)",
                stranded.held, stranded.answered.0, stranded.answered.1, stranded.deployed
            ),
            held
        )
    );
    Ok(held)
}

fn rotated(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for (fault, name) in [
        (Fault::Foreign, "an identity answer naming another contract"),
        (Fault::Refused, "an identity read refused typed"),
    ] {
        pass &= rotated_by(pack, &dir.join(name.replace(' ', "-")), fault, name)?;
    }
    pass &= unstranded(pack, &dir.join("stranded"))?;
    Ok(pass)
}

fn rotated_by(pack: &str, dir: &Path, fault: Fault, name: &str) -> Result<bool, String> {
    let waited = waited(pack, dir, fault)?;
    let held = waited.early == 0
        && waited.marked
        && waited.steps == 0
        && waited.admitted == 1
        && waited.landed == 1
        && waited.queued == 0
        && waited.answered;
    println!(
        "{}",
        super::gate(
            "E8",
            &format!(
                "{name}: a mutation of the deployment's own and a write, the network lost and found, then a deploy"
            ),
            "records admitted",
            (1, 1),
            (waited.admitted, waited.admitted),
            &format!(
                "= 1, {} pushes before the deploy (= 0), the first mutation answered {} (= true), {} sockets, {} reconnect clock steps (= 0), {} settled (= 1), {} still queued (= 0), the mutation after the deploy answered {} (= true)",
                waited.early,
                waited.marked,
                waited.connects,
                waited.steps,
                waited.landed,
                waited.queued,
                waited.answered
            ),
            held
        )
    );
    Ok(held)
}

fn flown(pack: &str, dir: &Path) -> Result<bool, String> {
    let flown = flight(pack, dir)?;
    let held = flown.early == 1
        && flown.unbound == 1
        && flown.settled == 0
        && flown.moved == User::B.partition()
        && flown.sessions == 2
        && flown.returned == 1
        && flown.landed == 1
        && flown.queued == 0
        && flown.foreign == 0
        && flown.steps == 0;
    println!(
        "{}",
        super::gate(
            "E6",
            "relaunch, the store's one unpushed write of `a` and a token naming `b`, then `a` again",
            "pushes sent before the identity answered",
            (1, 1),
            (flown.early, flown.early),
            &format!(
                "= 1, {} records answered unbound (= 1), {} settled before the move (= 0), the store moved to {:?} in {} sessions (= 2), then under `a` {} records admitted (= 1), {} settled (= 1), {} still queued (= 0), {} of `b`'s rows in `a` (= 0), {} reconnect clock steps (= 0)",
                flown.unbound,
                flown.settled,
                flown.moved,
                flown.sessions,
                flown.returned,
                flown.landed,
                flown.queued,
                flown.foreign,
                flown.steps
            ),
            held
        )
    );
    Ok(held)
}

fn gates(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for (at, (trial, moved)) in [
        (Trial::Unserved, User::B),
        (Trial::Served, User::B),
        (Trial::Refreshed, User::B),
        (Trial::Refused, User::Nobody),
    ]
    .into_iter()
    .enumerate()
    {
        let filed = filed(pack, &dir.join(format!("moved-{at}")), trial)?;
        let held = filed.foreign == 0
            && filed.lost == 0
            && filed.gained == 0
            && filed.pages == 0
            && filed.results == 0
            && filed.delivered > 0
            && filed.sessions == 2
            && filed.key == moved.partition();
        println!(
            "{}",
            super::gate(
                "E1",
                trial.name(),
                "rows of the other user filed into the partition the session was bound to, 3 or none answered",
                (1, 1),
                (filed.foreign, filed.foreign),
                &format!(
                    "= 0, {} page reads asked and {} answered as the other user before the identity (> 0), {} of its own 2 rows lost or gained, {} page records and {} results filed, {} sessions started (= 2)",
                    filed.asked,
                    filed.delivered,
                    filed.lost + filed.gained,
                    filed.pages,
                    filed.results,
                    filed.sessions
                ),
                held
            )
        );
        pass &= held;
    }
    let kept = filed(pack, &dir.join("kept"), Trial::Kept)?;
    let held = kept.gained == 1
        && kept.foreign == 0
        && kept.lost == 0
        && kept.delivered > 0
        && kept.sessions == 1
        && kept.key == User::A.partition();
    println!(
        "{}",
        super::gate(
            "E2",
            Trial::Kept.name(),
            "rows the held answers filed once the identity answered",
            (1, 1),
            (kept.gained, kept.gained),
            &format!(
                "= 1 of 1, {} page reads asked and {} answered before the identity (> 0), {} results filed, {} sessions started (= 1)",
                kept.asked, kept.delivered, kept.results, kept.sessions
            ),
            held
        )
    );
    pass &= held;
    let sent = apart(pack, &dir.join("apart"))?;
    pass &= super::one(
        "E4",
        "a release apart: a mutation of the deployment's own, nothing pushed before it",
        "mutations sent on the session",
        1,
        sent,
        sent,
    );
    let sent = ordered(pack, &dir.join("ordered"))?;
    let held = sent == ORDERED;
    println!(
        "{}",
        super::gate(
            "E5",
            "a failed token: two mutations of the deployment's own, sent once one answers",
            "mutations sent in call order",
            (1, 1),
            (u64::from(held), u64::from(held)),
            &format!("= 1, sent {sent:?} for {ORDERED:?}"),
            held
        )
    );
    pass &= held;
    pass &= flown(pack, &dir.join("flight"))? & frozen(pack, dir)? & unreads(pack, dir)?;
    pass &= refuted(pack, &dir.join("crossed"))? & rotated(pack, &dir.join("rotated"))?;
    let rounds = established(pack, &dir.join("rounds"))?.rounds;
    pass &= super::one(
        "E3",
        "signed-in start: the round trips until its page is asked",
        "transitions from the identity read asked to the page read asked, inclusive",
        1,
        rounds,
        rounds,
    );
    Ok(pass & carries(pack, dir)? & children::sweep(pack, dir)?)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale entered <pack> [dir] [E11|E13|E14]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("entered-harness"),
        std::path::PathBuf::from,
    );
    let frozen = dir.join("fixture");
    let gated = super::device::place(pack, &frozen).and_then(|_| {
        let pack = frozen.to_string_lossy();
        match args.get(2).map(String::as_str) {
            Some("E11") => unreads(&pack, &dir),
            Some("E13") => carries(&pack, &dir),
            Some("E14") => children::sweep(&pack, &dir),
            _ => gates(&pack, &dir),
        }
    });
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("entered: {error}");
            ExitCode::FAILURE
        }
    }
}
