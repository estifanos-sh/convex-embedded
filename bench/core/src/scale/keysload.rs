//! `keysload <pack> [dir]`: a browser's first session (docs/spec/sync/keys.yaml, Held, Recovery,
//! Unlocked), the core over the bench application's pack, whose schema seals fields, against a
//! played deployment, with one client whose provider the host sets. The provider is a custom JWT
//! one, as the notes demo's and Clerk's are: the identity read names no Convex Auth user, so the
//! account's principal is a `tokenIdentifier` longer than any Convex id (docs/spec/sync/keys.yaml,
//! Rooted), and `_embedded/keyrings:find` is refused while signed out, as the deployment's is.
//!
//! - `signed out`: the provider's token names no one, so the session's identity read answers no
//!   user: no keys can load, and `keys.state` refuses `EMBEDDED_UNHELD` (reported `pending`)
//!   once that read answered, rather than loading until a sign-in.
//! - `signed in`: the same device then signs in. The session authenticates in place, its identity
//!   read answers the user's partition, which moves the store and ends that session, and the next
//!   attaches with the token. The user holds no account yet, so `_embedded/keyrings:find` answers
//!   `[]`, and the keys, loaded once the user partition's device slot answered, root the account:
//!   they ask the recovery slot for the code that roots it (`Wanted::Mint`).
//! - `signed in at once`: the provider's first token names the user, as a page that remembers its
//!   sign-in sets it.
//!
//! - `signed in, unread`: signed in at once, its recovery slot filled, and `_embedded/keys` never
//!   read: nothing watches the keys or waits on them, yet the slot's code is what lets them root
//!   the account, so the core owes the turn that signs the root, and the next sends its append
//!   (docs/spec/sync/keys.yaml, Recovery). A device whose root waited on a read would leave
//!   another device of its user finding no account, which refuses the link it shows.
//!
//! - `owed`: the store a session signed in at once left once its keys rooted the account,
//!   relaunched with each transaction of the exchange whose slot answer seeds the keys failed once,
//!   that exchange also reading `_embedded/keys:state`: the read answers as the clean relaunch's,
//!   never the store's failure, the store stands, and the host's next relaunch over it loads the
//!   keys so too (docs/spec/storage/end.md, Failed; docs/spec/sync/sealer.yaml, Stood).
//!
//! Three sessions signed in at once whose keys can never root the account, each answered typed
//! rather than loading online (docs/spec/sync/keys.yaml, Unlocked):
//!
//! - `principal past its bound`: the token names a subject so long its account's root entry is
//!   past a signed entry's 512 bytes, `EMBEDDED_INADMISSIBLE` `limitExceeded` (Rooted).
//! - `find refused`: the deployment refuses `_embedded/keyrings:find` signed in, the refusal's code.
//! - `root refused`: the deployment refuses the account root's append, the refusal's code.
//!
//! Held: signed out, the keys end `pending`; once signed in, either way, they reach the recovery
//! slot and never report `pending` on the way; each refused session's `_embedded/keys:state`
//! answers its typed failure, never loading, and the `keys` report ends `refused` with that code,
//! never `pending` (docs/spec/sync/keys.yaml, Observed); unread, the keys still send the account
//! root's append.
//!
//! Counted: the sessions, the `find` reads the deployment answered, the slots the core asked and
//! whether one was asked after the first `find` answer (the recovery slot), and each state the
//! keys reported.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, KeysState};
use serde_json::Value as Json;
use value::{Object, Value};

use super::device::{Driven, remote_options, request};
use super::driver::{base64, timestamp};

/// A provider's user, as Clerk names one: the identity read names no Convex Auth user, so the
/// principal is the `tokenIdentifier` (docs/spec/sync/auth/partitions.yaml, Principal), longer
/// than any Convex id.
const SUBJECT: &str = "user_2NNEqL2nrIRdJ194ndJqAHwEfxC";
/// A JWT whose payload claims `iss` `https://i` and `sub` `{subject}|s1`, as the device reads a
/// token's subject; only the played deployment would verify it.
fn token(subject: &str) -> String {
    let payload = base64(format!(r#"{{"iss":"https://i","sub":"{subject}|s1"}}"#).as_bytes())
        .replace('+', "-")
        .replace('/', "_");
    format!("e30.{}.c2ln", payload.trim_end_matches('='))
}

/// What the played deployment refuses a signed-in session, as `_embedded/keyrings` throws.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Refuse {
    #[default]
    Nothing,
    Find,
    Root,
}

const REFUSAL: &str =
    r#"{"code":"EMBEDDED_INVALID_ARGUMENT","message":"the played deployment refuses it"}"#;

#[derive(Default)]
struct Played {
    subject: String,
    refuse: Refuse,
    /// The current socket sent a token, which its identity reads answer the user for.
    authenticated: bool,
    socket: u32,
    version: (u64, u64),
    identity: u64,
    finds: u64,
    sessions: u64,
    /// The `find` queries the current socket holds, which an authentication reruns.
    held: Vec<u64>,
    /// The account root appends refused.
    roots: u64,
    /// The `_embedded/keyrings:append` mutations the device sent.
    appends: u64,
}

impl Played {
    fn identity(&self) -> String {
        if !self.authenticated {
            return super::driver::signed_out();
        }
        format!(
            r#"{{"contractId":"{}","identityKey":"ik_{SUBJECT}","identity":{{"tokenIdentifier":"https://i|{subject}|s1","issuer":"https://i","subject":"{subject}|s1"}},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID,
            subject = self.subject
        )
    }

    /// `find` as the deployment answers it: refused signed out, as `Keyrings.#principal` throws.
    fn found(&self, query: u64) -> String {
        if self.authenticated && self.refuse == Refuse::Find {
            format!(
                r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"refused","logLines":[],"errorData":{REFUSAL}}}"#
            )
        } else if self.authenticated {
            format!(r#"{{"type":"QueryUpdated","queryId":{query},"value":[],"logLines":[]}}"#)
        } else {
            format!(
                r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"a keyring is read and written signed in","logLines":[],"errorData":null}}"#
            )
        }
    }

    fn transition(&mut self, query_set: u64, updates: &[String]) -> String {
        self.moved(query_set, self.identity, updates)
    }

    fn moved(&mut self, query_set: u64, identity: u64, updates: &[String]) -> String {
        let (set, ts) = self.version;
        let from = self.identity;
        self.identity = identity;
        let modifications = updates.join(",");
        self.version = (query_set, ts + 1);
        format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":{from},"ts":"{}"}},"endVersion":{{"querySet":{query_set},"identity":{identity},"ts":"{}"}},"modifications":[{modifications}]}}"#,
            timestamp(ts),
            timestamp(ts + 1)
        )
    }

    fn reply(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: Json = serde_json::from_str(message).map_err(|error| error.to_string())?;
        if frame["type"] == "Mutation" && frame["udfPath"] == "_embedded/keyrings:append" {
            self.appends += 1;
        }
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for change in frame["modifications"].as_array().into_iter().flatten() {
                    let query = change["queryId"].as_u64().unwrap_or(0);
                    if change["type"] == "Remove" {
                        self.held.retain(|held| *held != query);
                        continue;
                    }
                    if change["type"] != "Add" {
                        continue;
                    }
                    if change["udfPath"] == "_embedded/keyrings:find" {
                        self.finds += 1;
                        self.held.push(query);
                        updates.push(self.found(query));
                    } else if change["args"][0]["request"]["kind"] == "identity" {
                        let identity = self.identity();
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{identity},"logLines":[]}}"#
                        ));
                    }
                }
                Ok(vec![self.transition(new, &updates)])
            }
            Some("Authenticate") => {
                self.authenticated = frame["value"]
                    .as_str()
                    .is_some_and(|token| !token.is_empty());
                let set = self.version.0;
                let identity = frame["baseVersion"].as_u64().unwrap_or(self.identity) + 1;
                let rerun: Vec<String> = self.held.iter().map(|query| self.found(*query)).collect();
                Ok(vec![self.moved(set, identity, &rerun)])
            }
            Some("Mutation")
                if self.refuse == Refuse::Root
                    && frame["udfPath"] == "_embedded/keyrings:append" =>
            {
                self.roots += 1;
                Ok(vec![format!(
                    r#"{{"type":"MutationResponse","requestId":{},"success":false,"result":"refused","errorData":{REFUSAL},"logLines":[]}}"#,
                    frame["requestId"].as_u64().unwrap_or(0)
                )])
            }
            _ => Ok(Vec::new()),
        }
    }
}

struct Counted {
    finds: u64,
    sessions: u64,
    slots: usize,
    minted: bool,
    /// Each state the keys reported, in order, a repeat folded: signed out, then once the
    /// provider signed in.
    before: Vec<String>,
    states: Vec<String>,
    /// The root appends the deployment refused.
    roots: u64,
    /// The keyring appends the device sent.
    appends: u64,
    /// What `_embedded/keys:state` answered once the core idled: `loading` while it holds the
    /// call, `returned`, or the failure's code and refusal.
    answered: String,
}

/// The core, the played deployment, and what the host saw: the slots asked, and those asked
/// before the first `find` answer.
struct Device {
    driven: Driven,
    played: Played,
    token: Option<String>,
    asked: Vec<String>,
    before: Option<BTreeSet<String>>,
    minted: bool,
    states: Vec<String>,
    /// Driven past the recovery slot until the core idles, so the root it appends is answered.
    through: bool,
    fault: Fault,
}

/// A failure armed for the exchange whose slot answer hands the keys their seed.
enum Fault {
    Unarmed,
    /// The transaction to fail once, none for the clean relaunch that counts them.
    Armed(Option<u64>),
    /// `call` the `_embedded/keys:state` read the exchange carried beside the seed.
    Taken {
        began: u64,
        failed: bool,
        stood: bool,
        call: u32,
    },
}

fn arm(armed: Option<(u64, u64)>) -> Option<(u64, u64)> {
    std::mem::replace(
        &mut *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        armed,
    )
}

impl Device {
    /// `inputs`, then every frame, slot read, token read and close the core's effects ask for,
    /// until it asks for none or asked the recovery slot.
    fn drive(&mut self, mut inputs: Vec<CoreInput<'static>>) -> Result<(), String> {
        for _ in 0..1_000 {
            if !self.exchange(std::mem::take(&mut inputs))? {
                return Ok(());
            }
            for effect in std::mem::take(&mut self.driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.played.socket = socket;
                        self.played.authenticated = false;
                        self.played.version = (0, 0);
                        self.played.identity = 0;
                        self.played.held.clear();
                        self.played.sessions += 1;
                        inputs.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { socket, message } if socket == self.played.socket => {
                        for text in self.played.reply(&message)? {
                            inputs.push(CoreInput::Frame {
                                socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if self.played.finds > 0 && self.before.is_none() {
                self.before = Some(self.asked.iter().cloned().collect());
            }
            let peered = self
                .driven
                .peered
                .as_mut()
                .map_or_else(Vec::new, std::mem::take);
            for effect in peered {
                match effect {
                    CoreEffect::Slot { op, name, .. } => {
                        let recovery = self
                            .before
                            .as_ref()
                            .is_some_and(|held| !held.contains(&name));
                        self.minted |= recovery;
                        self.asked.push(name);
                        inputs.push(CoreInput::Slotted {
                            op,
                            secret: (!recovery).then(|| vec![5; 32]),
                            failure: None,
                            marker: true,
                        });
                    }
                    CoreEffect::Fill { op, .. } if self.through => {
                        inputs.push(CoreInput::Filled { op, failure: None });
                    }
                    CoreEffect::Mark { op, .. } => {
                        inputs.push(CoreInput::Marked { op, failure: None });
                    }
                    _ => {}
                }
            }
            let heard = self
                .driven
                .heard
                .as_mut()
                .map_or_else(Vec::new, std::mem::take);
            for effect in heard {
                match effect {
                    CoreEffect::Close { socket } => {
                        inputs.push(CoreInput::Closed {
                            socket,
                            reason: "the core closed it".to_owned(),
                            code: None,
                        });
                    }
                    CoreEffect::Auth { op, .. } => inputs.push(CoreInput::Token {
                        op,
                        token: self.token.clone(),
                        failure: None,
                    }),
                    CoreEffect::Keys { report } => {
                        let state = stated(report.state);
                        if self.states.last() != Some(&state) {
                            self.states.push(state);
                        }
                    }
                    _ => {}
                }
            }
            if (self.minted && !self.through) || inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    }

    /// One exchange of `inputs`; one that hands the keys their seed with a failure armed carries
    /// a `_embedded/keys:state` read beside it and fails the armed transaction once. Whether the
    /// store stood.
    fn exchange(&mut self, mut inputs: Vec<CoreInput<'static>>) -> Result<bool, String> {
        let seeding = inputs.iter().any(|input| {
            matches!(
                input,
                CoreInput::Slotted {
                    secret: Some(_),
                    ..
                }
            )
        });
        let skip = match std::mem::replace(&mut self.fault, Fault::Unarmed) {
            Fault::Armed(skip) if seeding => skip,
            fault => {
                self.fault = fault;
                self.driven.drive(inputs)?;
                return Ok(true);
            }
        };
        let call = self.driven.next_call();
        inputs.push(CoreInput::Call {
            call,
            request: request(
                CallKind::Query,
                "_embedded/keys:state",
                &Value::Object(Object::new()),
            ),
        });
        let before = storage::TRANSACTIONS.load(Ordering::Relaxed);
        arm(skip.map(|skip| (skip, 1)));
        let stood = self.driven.drive(inputs).is_ok();
        let failed = skip.is_some() && arm(None).is_none();
        let began = storage::TRANSACTIONS.load(Ordering::Relaxed) - before;
        self.fault = Fault::Taken {
            began,
            failed,
            stood,
            call,
        };
        Ok(stood)
    }

    /// `_embedded/keys:state` as an application holds it, watched once the core idled: `loading`
    /// while the core publishes nothing for it.
    fn state(&mut self, provider: u32) -> Result<String, String> {
        self.driven.published = Some(Vec::new());
        self.drive(vec![CoreInput::Watch {
            watch: 1,
            provider,
            request: request(
                CallKind::Query,
                "_embedded/keys:state",
                &Value::Object(Object::new()),
            ),
            hosted: false,
        }])?;
        let published = self.driven.published.take().unwrap_or_default();
        Ok(
            match published.into_iter().last().and_then(|last| last.answer) {
                None => "loading".to_owned(),
                Some(CoreAnswer::Returned { .. }) => "returned".to_owned(),
                Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                    let code = failure.code.unwrap_or_else(|| "uncoded".to_owned());
                    failure
                        .refusal
                        .map_or_else(|| code.clone(), |refusal| format!("{code} {refusal}"))
                }
                Some(_) => "unanswered".to_owned(),
            },
        )
    }

    /// The client's provider sets its source, its token read answered with `token`.
    fn set(&mut self, provider: u32, token: Option<&str>) -> Result<(), String> {
        self.token = token.map(str::to_owned);
        let call = self.driven.next_call();
        self.drive(vec![CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        }])
    }
}

/// When the provider's token names the user: never, after a first read named no one, or from
/// its first read, as a page that remembers its sign-in sets it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sign {
    Out,
    Later,
    Ready,
}

fn first_session(
    pack: &str,
    dir: &Path,
    sign: Sign,
    subject: &str,
    refuse: Refuse,
    through: bool,
) -> Result<Counted, String> {
    let (driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    let played = Played {
        subject: subject.to_owned(),
        refuse,
        ..Played::default()
    };
    let (mut device, provider) = opened(driven, &root, played, None, (through, Fault::Unarmed))?;
    let token = token(subject);
    device.set(provider, (sign == Sign::Ready).then_some(token.as_str()))?;
    let before = std::mem::take(&mut device.states);
    if sign == Sign::Later {
        device.set(provider, Some(&token))?;
    }
    let answered = if refuse == Refuse::Nothing && subject == SUBJECT {
        String::new()
    } else {
        device.state(provider)?
    };
    Ok(Counted {
        finds: device.played.finds,
        sessions: device.played.sessions,
        slots: device.asked.len(),
        minted: device.minted,
        before,
        states: device.states,
        roots: device.played.roots,
        appends: device.played.appends,
        answered,
    })
}

/// `driven` installed over the pack at `root` and started against `played`, observing its keys,
/// `fault` armed, and the provider its client arrived with; `before` the slots a session asked
/// before its first `find` answer, if one did.
fn opened(
    mut driven: Driven,
    root: &str,
    played: Played,
    before: Option<BTreeSet<String>>,
    (through, fault): (bool, Fault),
) -> Result<(Device, u32), String> {
    driven.peered = Some(Vec::new());
    driven.heard = Some(Vec::new());
    let options = remote_options(root)?;
    if let Some(failure) = driven.install(root.to_owned(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let mut device = Device {
        driven,
        played,
        token: None,
        asked: Vec::new(),
        before,
        minted: false,
        states: Vec::new(),
        through,
        fault,
    };
    let start = device.driven.next_call();
    let arrive = device.driven.next_call();
    device.drive(vec![
        CoreInput::Jobs { local: true },
        CoreInput::Network { online: true },
        CoreInput::Observe {
            peers: false,
            keys: true,
            spans: false,
        },
        CoreInput::Start {
            call: start,
            options,
        },
        CoreInput::Arrive {
            call: arrive,
            hosted: true,
        },
    ])?;
    let Some(CoreAnswer::Provider { provider }) = device.driven.settled(arrive) else {
        return Err("arrive numbered no provider".to_owned());
    };
    Ok((device, provider))
}

/// The store a session signed in at once left once its keys rooted the account and its core
/// crashed: where it is, the pack's root, the slots asked before the first `find` answer, and
/// the step it stopped at.
struct Rooted {
    dir: PathBuf,
    root: String,
    before: Option<BTreeSet<String>>,
    step: u32,
}

fn rooted(pack: &str, dir: &Path) -> Result<Rooted, String> {
    let (driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    let played = Played {
        subject: SUBJECT.to_owned(),
        ..Played::default()
    };
    let (mut device, provider) = opened(driven, &root, played, None, (true, Fault::Unarmed))?;
    device.set(provider, Some(&token(SUBJECT)))?;
    if !device.minted || device.played.appends == 0 {
        return Err("the session's keys rooted no account".to_owned());
    }
    let step = device.driven.step;
    device.driven.core.crash();
    Ok(Rooted {
        dir: dir.to_owned(),
        root,
        before: device.before,
        step,
    })
}

/// What a relaunch's keys came to: the failure armed for the exchange that seeds them, the
/// states they reported in order, and the step the core stopped at.
struct Relaunched {
    fault: Fault,
    states: Vec<String>,
    /// What the `_embedded/keys:state` read beside the seed answered, once the core idled.
    answered: String,
    step: u32,
}

/// The store at `dir`, which `rooted`'s session left, opened as a host's relaunch opens it at
/// `step`: started, signed in at once, its slots answered, `fault` armed, until it idles; then
/// its core crashed.
fn relaunched(rooted: &Rooted, dir: &Path, step: u32, fault: Fault) -> Result<Relaunched, String> {
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let driven = Driven::after(super::device::Host::default(), &db, true, 8, step + 2)?;
    let played = Played {
        subject: SUBJECT.to_owned(),
        ..Played::default()
    };
    let (mut device, provider) = opened(
        driven,
        &rooted.root,
        played,
        rooted.before.clone(),
        (true, fault),
    )?;
    device.set(provider, Some(&token(SUBJECT)))?;
    let answered = match &device.fault {
        Fault::Taken { call, .. } => match device.driven.settled(*call) {
            None => "unsettled".to_owned(),
            Some(CoreAnswer::Returned { .. }) => "returned".to_owned(),
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                failure.code.unwrap_or_else(|| "uncoded".to_owned())
            }
            Some(_) => "unanswered".to_owned(),
        },
        Fault::Unarmed | Fault::Armed(_) => String::new(),
    };
    let step = device.driven.step;
    device.driven.core.crash();
    Ok(Relaunched {
        fault: device.fault,
        states: device.states,
        answered,
        step,
    })
}

/// docs/spec/storage/end.md, Failed; docs/spec/sync/sealer.yaml, Stood: a relaunch over a store
/// whose keys rooted an account, each transaction of the exchange whose slot answer hands the
/// keys their seed failed once, a copy of the store a transaction. That exchange also reads
/// `_embedded/keys:state`, which the turn serves between its two stands of the keys. The read
/// answers as the clean relaunch's does, where keys whose load the platform failed once refuse it
/// the store's failure; the keys never report `refused`, the store stands, and they end as the
/// clean relaunch's do; the host's next relaunch over that store loads them so too.
fn reread(pack: &str, dir: &Path) -> Result<bool, String> {
    let rooted = rooted(pack, &dir.join("keysload-owed"))?;
    let copy = |name: &str| -> Result<PathBuf, String> {
        let to = dir.join(name);
        std::fs::remove_dir_all(&to).ok();
        super::denied::copied_dir(&rooted.dir, &to)?;
        Ok(to)
    };
    let both = |at: &Path, fault: Fault| -> Result<(Relaunched, Relaunched), String> {
        let first = relaunched(&rooted, at, rooted.step, fault)?;
        let again = relaunched(&rooted, at, first.step, Fault::Unarmed)?;
        Ok((first, again))
    };
    let (clean, clean_again) = both(&copy("keysload-owed-clean")?, Fault::Armed(None))?;
    let Fault::Taken { began, .. } = clean.fault else {
        return Err("the relaunch never handed its keys a seed".to_owned());
    };
    let ended = |states: &[String]| states.last().cloned().unwrap_or_default();
    let (settled, settled_again) = (ended(&clean.states), ended(&clean_again.states));
    println!(
        "keysload owed: the clean relaunch began {began} transactions where its slot answer seeded the keys; keys.state beside the seed answered {}; keys reported {}, after the next relaunch {}",
        clean.answered,
        clean.states.join(" > "),
        clean_again.states.join(" > ")
    );
    let mut lost = 0;
    for skip in 0..began {
        let at = copy(&format!("keysload-owed-{skip}"))?;
        let (one, again) = both(&at, Fault::Armed(Some(skip)))?;
        let (failed, stood) = match one.fault {
            Fault::Taken { failed, stood, .. } => (failed, stood),
            Fault::Unarmed | Fault::Armed(_) => (false, false),
        };
        let refused = one.states.iter().any(|state| state.starts_with("refused"));
        let held = failed
            && stood
            && !refused
            && one.answered == clean.answered
            && ended(&one.states) == settled
            && ended(&again.states) == settled_again;
        lost += u64::from(!held);
        println!(
            "keysload owed: transaction {skip} of {began} failed once: taken {failed}, the store stood {stood}, keys.state beside the seed answered {}, keys reported {}, after the next relaunch {}, held {held}",
            one.answered,
            one.states.join(" > "),
            again.states.join(" > ")
        );
    }
    let pass = lost == 0;
    println!(
        "{}",
        bench_trace::gate(
            "keys load: a relaunch's keys, each transaction of the exchange that seeds them failed once",
            "lost",
            "devices",
            (began, began),
            (lost, lost),
            "= 0",
            pass
        )
    );
    Ok(pass)
}

/// A reported state as one text: a refusal as `refused` and its code and refusal, as
/// `keys.state`'s answer is counted.
pub(super) fn stated(state: KeysState) -> String {
    match state {
        KeysState::Keyless => "keyless".to_owned(),
        KeysState::Loading => "loading".to_owned(),
        KeysState::Pending => "pending".to_owned(),
        KeysState::Refused { code, refusal } => match refusal {
            Some(refusal) => format!("refused {code} {refusal}"),
            None => format!("refused {code}"),
        },
        KeysState::Locked => "locked".to_owned(),
        KeysState::Unlocked => "unlocked".to_owned(),
    }
}

/// Whether the last state the keys reported is `refused` with the code `keys.state` answered.
fn reported(counted: &Counted) -> bool {
    counted
        .before
        .iter()
        .chain(&counted.states)
        .next_back()
        .is_some_and(|state| *state == format!("refused {}", counted.answered))
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale keysload <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    let long = SUBJECT.repeat(20);
    let session = |name: &str, sign: Sign, subject: &str, refuse: Refuse| {
        first_session(
            pack,
            &dir.join(name),
            sign,
            subject,
            refuse,
            refuse == Refuse::Root,
        )
    };
    let counted = session("keysload-in", Sign::Later, SUBJECT, Refuse::Nothing).and_then(|in_| {
        Ok([
            in_,
            session("keysload-out", Sign::Out, SUBJECT, Refuse::Nothing)?,
            session("keysload-ready", Sign::Ready, SUBJECT, Refuse::Nothing)?,
            session("keysload-long", Sign::Ready, &long, Refuse::Nothing)?,
            session("keysload-find", Sign::Ready, SUBJECT, Refuse::Find)?,
            session("keysload-root", Sign::Ready, SUBJECT, Refuse::Root)?,
            first_session(
                pack,
                &dir.join("keysload-unread"),
                Sign::Ready,
                SUBJECT,
                Refuse::Nothing,
                true,
            )?,
        ])
    });
    match counted {
        Ok([signed_in, signed_out, ready, long, find, root, unread]) => {
            for (case, counted) in [
                ("signed in", &signed_in),
                ("signed out", &signed_out),
                ("signed in at once", &ready),
                ("principal past its bound", &long),
                ("find refused", &find),
                ("root refused", &root),
                ("signed in, unread", &unread),
            ] {
                println!(
                    "keysload {case}: sessions {}, find answered {}, slots asked {}, recovery slot asked {}, appends sent {}, roots refused {}, keys reported {} signed out, then {}, keys.state {}",
                    counted.sessions,
                    counted.finds,
                    counted.slots,
                    counted.minted,
                    counted.appends,
                    counted.roots,
                    counted.before.join(" > "),
                    counted.states.join(" > "),
                    if counted.answered.is_empty() {
                        "not read"
                    } else {
                        counted.answered.as_str()
                    }
                );
            }
            let pending = |counted: &Counted| counted.states.iter().any(|state| state == "pending");
            let typed = |counted: &Counted, answer: &str| counted.answered == answer;
            let pass = signed_in.minted
                && !pending(&signed_in)
                && ready.minted
                && !pending(&ready)
                && signed_out
                    .before
                    .last()
                    .is_some_and(|state| state == "pending")
                && typed(&long, "EMBEDDED_INADMISSIBLE limitExceeded")
                && typed(&find, "EMBEDDED_INVALID_ARGUMENT")
                && root.roots > 0
                && typed(&root, "EMBEDDED_INVALID_ARGUMENT")
                && [&long, &find, &root].into_iter().all(reported)
                && unread.minted
                && unread.appends > 0;
            println!(
                "gate {}",
                serde_json::json!({
                    "gate": "keys load: a session mints its slots once signed in, reports pending signed out, and refuses a principal past its bound, a find and a root typed, reported refused with the code",
                    "pass": pass,
                })
            );
            let owed = reread(pack, &dir).unwrap_or_else(|error| {
                eprintln!("keysload owed: {error}");
                false
            });
            ExitCode::from(u8::from(!(pass && owed)))
        }
        Err(error) => {
            eprintln!("keysload: {error}");
            ExitCode::FAILURE
        }
    }
}
