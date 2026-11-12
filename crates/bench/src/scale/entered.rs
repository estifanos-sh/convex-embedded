//! `entered <pack> [dir]`: what a session files into the partition it is bound to before the
//! deployment answers whom its token names (docs/spec/sync/auth/switch.yaml, `InPlace`, Paused,
//! Refreshed, Ends). The core is driven from `start` through its own supervisor, and the
//! deployment played answers every page read as the user the socket's last `Authenticate` named,
//! holding the identity read back until then. A store holds one page of user `a`'s rows; each
//! trial then names `b`, no one, or `a` again, at a start or at a refused token.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Stand, TickEvent};
use storage::EmbeddedStore;

use super::device::{now, request, watch_args, Driven};
use super::driver::Served;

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

fn id(at: u32) -> String {
    super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX))
}

struct Deployment {
    socket: u32,
    version: (u64, u64, u64),
    next: (u64, u64),
    clock: u64,
    user: User,
    a_rows: u32,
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
}

impl Deployment {
    fn new(user: User) -> Self {
        Self {
            socket: 0,
            version: (0, 0, 0),
            next: (0, 0),
            clock: 0,
            user: User::Nobody,
            a_rows: 2,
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
        }
    }

    fn rows(&self, user: User) -> std::ops::Range<u32> {
        match user {
            User::A => 1..self.a_rows + 1,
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
            r#"{{"pages":[{{"members":[{}],"changes":[{}],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"{}:{}"}}],"spans":[{{"at":0}}]}}"#,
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
                self.user.identity()
            }
            Some("open") => {
                self.page_round.get_or_insert(self.round);
                self.asked += 1;
                self.page(self.user)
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
                self.next.1 = frame["baseVersion"].as_u64().unwrap_or(0) + 1;
                self.dirty = true;
                for (query, request) in self.queries.clone() {
                    self.answer(query, &request)?;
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
                if let CoreEffect::Auth { op, .. } = effect {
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
            replies.extend(self.transition());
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

/// What the partition of `a` holds.
struct Held {
    key: String,
    mine: u64,
    foreign: u64,
    pages: Vec<String>,
}

fn held(db: &str, schema: &storage::StoreSchema) -> Result<Held, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let store =
        EmbeddedStore::open(db, "", super::driver::SIGNED_OUT, [9; 32], now(1)).map_err(failed)?;
    store.migration().prepare(schema).map_err(failed)?;
    let key = store.identity().key();
    store
        .identity()
        .write(&User::A.partition(), None)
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
    drop(driven);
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
        db,
        root,
        schema,
        held,
        rounds,
    })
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
        db,
        root,
        schema,
        held: before,
        ..
    } = established(pack, dir)?;
    let mut driven = Driven::after(&db, true, 8, 1000)?;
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
        deployment.a_rows = if trial == Trial::Kept { 3 } else { 2 };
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
    let rounds = established(pack, &dir.join("rounds"))?.rounds;
    pass &= super::one(
        "E3",
        "signed-in start: the round trips until its page is asked",
        "transitions from the identity read asked to the page read asked, inclusive",
        1,
        rounds,
        rounds,
    );
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale entered <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("entered-harness"),
        std::path::PathBuf::from,
    );
    let gated = gates(pack, &dir);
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
