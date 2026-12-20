//! Answers that arrive after the phase they were asked in ended, each driven through the driver's
//! own inputs:
//!
//! - `token`: an in-place authentication's token is still with the provider when the deployment
//!   refuses the session (an `AuthError`, then a provider that answers the forced token with none).
//!   The late token then authenticates nothing: no `Authenticate` names it, and the session reads
//!   signed out (docs/spec/sync/auth/switch.yaml, Refused).
//! - `reset`: the identity read answers `reset`, the deployment refuses the `reset` the session
//!   sent, and the read's next answer says no reset runs: the refused `reset` goes again, once
//!   (docs/spec/sync/reset.md, Begin).

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Effect, Input, Operations};

use super::driver::{
    connected, identity_read, linked, open, prepare, queue, signed_out, store, timestamp,
};
use crate::fixture::device::schema;

/// The frames among `effects` the driver sent, as JSON.
fn frames(effects: &[Effect]) -> Vec<serde_json::Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { frame, .. } => serde_json::from_str(frame).ok(),
            _ => None,
        })
        .collect()
}

/// The `Auth` effect's operation among `effects`, if one asks for a token.
fn asked(effects: &[Effect]) -> Option<(u32, bool)> {
    effects.iter().find_map(|effect| match effect {
        Effect::Auth {
            op, force_refresh, ..
        } => Some((*op, *force_refresh)),
        _ => None,
    })
}

/// The `Authenticate` frames naming the late token after the refusal, and the `Refused` effects
/// the session reported in all.
fn token(dir: &Path) -> Result<(usize, usize), String> {
    let (store, entropy) = store(dir, "late-token")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket, _) = linked(store, entropy)?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: Some(1) },
        },
    );
    let mut effects = driver.effects();
    let (late, _) = asked(&effects).ok_or("the authentication asked for no token")?;
    driver.input(
        now,
        Input::Frame {
            socket,
            text: r#"{"type":"AuthError","error":"refused","baseVersion":0,"authUpdateAttempted":true}"#,
        },
    );
    let mut forced = driver.effects();
    if let Some(now) = driver
        .wake()
        .and_then(|wake| value::Time::decode(wake.at, wake.at))
    {
        driver.due(now);
    }
    forced.extend(driver.effects());
    let (link, force_refresh) = asked(&forced).ok_or("the refused session asked for no token")?;
    if !force_refresh {
        return Err("the token after the refusal was not forced".to_owned());
    }
    effects.extend(forced);
    driver.input(
        now,
        Input::Token {
            op: link,
            result: Ok(None),
        },
    );
    let dialed = driver.effects();
    let socket = connected(&dialed).ok_or("the driver did not connect again")?;
    effects.extend(dialed);
    driver.input(
        now,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    effects.extend(driver.effects());
    driver.input(
        now,
        Input::Token {
            op: late,
            result: Ok(Some("late".to_owned())),
        },
    );
    let answered = driver.effects();
    if identity_read(&answered).is_none() {
        return Err("the late token's call read no identity".to_owned());
    }
    let sent = frames(&answered)
        .iter()
        .filter(|frame| frame["type"] == "Authenticate" && frame.to_string().contains("late"))
        .count();
    effects.extend(answered);
    let refused = effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Refused))
        .count();
    Ok((sent, refused))
}

/// docs/spec/sync/driver.yaml, Link: the forced token after a refusal is still with the provider
/// when the network goes down; the sockets the late token connects while offline, and the token
/// asks and sockets once the network comes back.
fn offline(dir: &Path) -> Result<(usize, usize), String> {
    let (store, entropy) = store(dir, "late-offline")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket, _) = linked(store, entropy)?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: Some(1) },
        },
    );
    driver.effects();
    driver.input(
        now,
        Input::Frame {
            socket,
            text: r#"{"type":"AuthError","error":"refused","baseVersion":0,"authUpdateAttempted":true}"#,
        },
    );
    let mut forced = driver.effects();
    if let Some(now) = driver
        .wake()
        .and_then(|wake| value::Time::decode(wake.at, wake.at))
    {
        driver.due(now);
    }
    forced.extend(driver.effects());
    let (link, _) = asked(&forced).ok_or("the refused session asked for no token")?;
    driver.input(now, Input::Network(false));
    driver.input(
        now,
        Input::Token {
            op: link,
            result: Ok(Some("late".to_owned())),
        },
    );
    let dialed = driver.effects();
    let offline = dialed
        .iter()
        .filter(|effect| matches!(effect, Effect::Connect { .. }))
        .count();
    driver.input(now, Input::Network(true));
    let back = driver
        .effects()
        .iter()
        .filter(|effect| matches!(effect, Effect::Connect { .. } | Effect::Auth { .. }))
        .count();
    Ok((offline, back))
}

/// Green where a token answered while offline connects no socket, and the network coming back
/// dials again.
///
/// # Errors
/// A store or driver failure.
pub fn offline_gate(dir: &Path) -> Result<bool, String> {
    let (offline, back) = offline(dir)?;
    let holds = offline == 0 && back > 0;
    println!(
        "{}",
        super::gate(
            "L2",
            "offline: a link's token answered after the network went down",
            "sockets connected offline, dials once back",
            (1, 1),
            (offline, back),
            "none, then some",
            holds
        )
    );
    Ok(holds)
}

/// The `reset` requests among `effects`, by request id.
fn resets(effects: &[Effect]) -> Vec<u64> {
    frames(effects)
        .iter()
        .filter(|frame| {
            frame["type"] == "Mutation" && frame["args"][0]["request"]["kind"] == "reset"
        })
        .filter_map(|frame| frame["requestId"].as_u64())
        .collect()
}

/// A `Transition` from `ts` moving the query set from `from` to `set` and answering the identity
/// read `query` with `value`.
fn identified(query: u64, (from, set): (u64, u64), ts: u64, value: &str) -> String {
    format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":{from},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}]}}"#,
        timestamp(ts),
        timestamp(ts + 1),
    )
}

/// The `reset` requests sent as the deployment refused the first, and as the identity read then
/// answered that no reset runs.
fn reset(dir: &Path) -> Result<(usize, usize), String> {
    let (store, mut entropy) = store(dir, "late-reset")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let mut driver = open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        Operations::default(),
    )?;
    let now = value::Time::ZERO;
    let socket = connected(&driver.effects()).ok_or("the driver asked for no socket")?;
    driver.input(
        now,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    let (query, set) = identity_read(&driver.effects()).ok_or("the session read no identity")?;
    let quiet = signed_out();
    let running = quiet.replacen('{', r#"{"reset":"running","#, 1);
    let mut feed = |text: &str| {
        driver.input(now, Input::Frame { socket, text });
        driver.effects()
    };
    let first = resets(&feed(&identified(query, (0, set), 0, &running)));
    let [request] = first[..] else {
        return Err(format!("a reset answer sent {} resets", first.len()));
    };
    let refusal = format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"refused"}}"#
    );
    let refused = resets(&feed(&refusal)).len();
    let answered = resets(&feed(&identified(query, (set, set), 1, &quiet))).len();
    Ok((refused, answered))
}

/// Green where the late token sends no `Authenticate` and the session reports one refusal, and
/// where a refused `reset` goes again once on the identity read's next answer.
///
/// # Errors
/// A store or driver failure.
pub fn token_gate(dir: &Path) -> Result<bool, String> {
    let (sent, refused) = token(dir)?;
    let holds = sent == 0 && refused == 1;
    println!(
        "{}",
        super::gate(
            "L2",
            "token: a provider's token answered after the session was refused",
            "Authenticate frames naming it",
            (1, 1),
            (sent, refused),
            "none, one Refused",
            holds
        )
    );
    Ok(holds)
}

/// # Errors
/// A store or driver failure.
pub fn reset_gate(dir: &Path) -> Result<bool, String> {
    let (refused, answered) = reset(dir)?;
    let holds = refused == 0 && answered == 1;
    println!(
        "{}",
        super::gate(
            "L2",
            "reset: a refused reset, then an identity answer with no reset running",
            "resets sent again (on the refusal, on the answer)",
            (1, 1),
            (refused, answered),
            "0, then 1",
            holds
        )
    );
    Ok(holds)
}

/// The push frames among `effects`.
fn pushes(effects: &[Effect]) -> usize {
    frames(effects)
        .iter()
        .filter(|frame| {
            frame["type"] == "Mutation" && frame["args"][0]["request"]["kind"] == "batch"
        })
        .count()
}

/// docs/spec/sync/replication.yaml, Unaccepted: a queued push answered by no one, the session
/// authenticated in place, its read failing, then authenticated in place again over a dropped
/// socket: the pushes sent before a read accepts, and after.
fn unaccepted(dir: &Path) -> Result<(usize, usize), String> {
    let (store, entropy) = store(dir, "late-unaccepted")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)?;
        queue(&store, "pushed", None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket, flight) = linked(store, entropy)?;
    if pushes(&flight) == 0 {
        return Err("the driver sent no push once accepted".to_owned());
    }
    let now = value::Time::ZERO;
    let authenticate = |driver: &mut remote::RemoteDriver, call| {
        driver.input(
            now,
            Input::Call {
                call,
                command: Command::Authenticate { provider: None },
            },
        );
        driver.effects()
    };
    driver.input(
        now,
        Input::Closed {
            socket,
            reason: "dropped".to_owned(),
            code: None,
        },
    );
    driver.input(now, Input::Network(true));
    let mut before = authenticate(&mut driver, 3);
    let socket = connected(&before).ok_or("the driver did not connect again")?;
    driver.input(
        now,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    before.extend(driver.effects());
    let (query, set) = identity_read(&before).ok_or("the session read no identity")?;
    let failure = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":0,"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{{"type":"QueryFailed","queryId":{query},"errorMessage":"down","logLines":[]}}]}}"#,
        timestamp(0),
        timestamp(1),
    );
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &failure,
        },
    );
    let failed = driver.effects();
    if !failed.iter().any(|effect| {
        matches!(
            effect,
            Effect::Answer {
                call: 3,
                answer: Ok(remote::Answered::Failed(_))
            }
        )
    }) {
        return Err("the failing read answered no failure".to_owned());
    }
    before.extend(failed);
    let paused = authenticate(&mut driver, 4);
    let (query, next) = identity_read(&paused).ok_or("the second pause read no identity")?;
    before.extend(paused);
    let accepted = identified(query, (set, next), 1, &signed_out());
    driver.input(
        now,
        Input::Frame {
            socket,
            text: &accepted,
        },
    );
    let after = driver.effects();
    println!(
        "unaccepted: {} pushes before an accept, {} after",
        pushes(&before),
        pushes(&after)
    );
    Ok((pushes(&before), pushes(&after)))
}

/// Green where no push goes from a failing read through a second pause until a read accepts,
/// and the queued pushes go once one does.
///
/// # Errors
/// A store or driver failure.
pub fn unaccepted_gate(dir: &Path) -> Result<bool, String> {
    let (before, after) = unaccepted(dir)?;
    let holds = before == 0 && after > 0;
    println!(
        "{}",
        super::gate(
            "L2",
            "identity: a failing read, then a second pause, before an accept",
            "pushes sent (before, after the accept)",
            (1, 1),
            (before, after),
            "none, then some",
            holds
        )
    );
    Ok(holds)
}

/// docs/spec/sync/auth/switch.yaml, Confirmation: a provider's user token sent on the open
/// socket, then an `AuthError` the update did not cause: the socket closes and forced token asks
/// that followed it, and the refusals reported.
fn unconfirmed(dir: &Path) -> Result<(usize, usize), String> {
    let (store, entropy) = store(dir, "late-unconfirmed")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket, _) = linked(store, entropy)?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: Some(1) },
        },
    );
    let (op, _) = asked(&driver.effects()).ok_or("the authentication asked for no token")?;
    driver.input(
        now,
        Input::Token {
            op,
            result: Ok(Some("user".to_owned())),
        },
    );
    let sent = frames(&driver.effects())
        .iter()
        .filter(|frame| frame["type"] == "Authenticate" && frame["tokenType"] == "User")
        .count();
    if sent != 1 {
        return Err(format!("the user token went in {sent} Authenticate frames"));
    }
    driver.input(
        now,
        Input::Frame {
            socket,
            text: r#"{"type":"AuthError","error":"stale","baseVersion":0,"authUpdateAttempted":false}"#,
        },
    );
    let effects = driver.effects();
    let restarted = effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Close { .. }
                    | Effect::Auth {
                        force_refresh: true,
                        ..
                    }
            )
        })
        .count();
    let refused = effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Refused))
        .count();
    println!("unconfirmed: {restarted} restarts, {refused} refusals");
    Ok((restarted, refused))
}

/// Green where an `AuthError` the update did not cause, while the user token sent awaits
/// confirmation, neither restarts the socket nor forces a token.
///
/// # Errors
/// A store or driver failure.
pub fn unconfirmed_gate(dir: &Path) -> Result<bool, String> {
    let (restarted, refused) = unconfirmed(dir)?;
    let holds = restarted == 0 && refused == 0;
    println!(
        "{}",
        super::gate(
            "L2",
            "auth: an AuthError the update did not cause, a user token unconfirmed",
            "restarts and forced tokens, refusals",
            (1, 1),
            (restarted, refused),
            "none, none",
            holds
        )
    );
    Ok(holds)
}

/// A JWT the provider answers: issued at 0, expiring a minute later, the `n`th it gives.
fn jwt(n: u32) -> String {
    let payload = super::driver::base64(format!(r#"{{"iat":0,"exp":60,"n":{n}}}"#).as_bytes())
        .replace('+', "-")
        .replace('/', "_")
        .replace('=', "");
    format!("eyJhbGciOiJub25lIn0.{payload}.s")
}

/// A `Transition` from `from` to `to` (each a query set and identity version, at `ts` and
/// `ts + 1`), answering the identity read `query`, if any, signed out.
fn confirmed(query: Option<u64>, from: (u64, u64), to: (u64, u64), ts: u64) -> String {
    let modifications = query.map_or_default(|query| {
        format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
            signed_out()
        )
    });
    format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":{},"ts":"{}"}},"endVersion":{{"querySet":{},"identity":{},"ts":"{}"}},"modifications":[{modifications}]}}"#,
        from.0,
        from.1,
        timestamp(ts),
        to.0,
        to.1,
        timestamp(ts + 1),
    )
}

/// The `Authenticate` frames among `effects` that name a user token.
fn authenticates(effects: &[Effect]) -> usize {
    frames(effects)
        .iter()
        .filter(|frame| frame["type"] == "Authenticate" && frame["tokenType"] == "User")
        .count()
}

/// A live session holding a user token a minute long that the deployment confirmed as fetched
/// forced, so its refetch is due 50 s in; and the versions its next `Transition` starts from.
struct Armed {
    driver: remote::RemoteDriver,
    socket: u32,
    version: (u64, u64),
    ts: u64,
}

impl Armed {
    fn open(dir: &Path, name: &str) -> Result<Self, String> {
        let (store, entropy) = store(dir, name)?;
        (|| {
            prepare(&store, &schema())?;
            store.identity().write("unauthenticated", None, None)
        })()
        .map_err(|error| error.to_string())?;
        let (driver, socket, flight) = linked(store, entropy)?;
        let (_, set) = identity_read(&flight).ok_or("the session read no identity")?;
        let mut armed = Self {
            driver,
            socket,
            version: (set, 0),
            ts: 1,
        };
        let (op, _) =
            asked(&armed.call(3, Some(1))).ok_or("the authentication asked for no token")?;
        let read = identity_read(&armed.token(value::Time::ZERO, op, Some(jwt(1))));
        let cached = armed.confirm(read);
        if let Some((op, true)) = asked(&cached) {
            let read = identity_read(&armed.token(value::Time::ZERO, op, Some(jwt(2))));
            armed.confirm(read);
        }
        Ok(armed)
    }

    fn call(&mut self, call: u64, provider: Option<u32>) -> Vec<Effect> {
        self.driver.input(
            value::Time::ZERO,
            Input::Call {
                call,
                command: Command::Authenticate { provider },
            },
        );
        self.driver.effects()
    }

    fn token(&mut self, now: value::Time, op: u32, token: Option<String>) -> Vec<Effect> {
        self.driver.input(
            now,
            Input::Token {
                op,
                result: Ok(token),
            },
        );
        self.driver.effects()
    }

    /// The deployment confirms the identity sent, answering the identity read `read` if any.
    fn confirm(&mut self, read: Option<(u64, u64)>) -> Vec<Effect> {
        let next = (
            read.map_or(self.version.0, |(_, next)| next),
            self.version.1 + 1,
        );
        let text = confirmed(read.map(|(query, _)| query), self.version, next, self.ts);
        self.driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket: self.socket,
                text: &text,
            },
        );
        (self.version, self.ts) = (next, self.ts + 1);
        self.driver.effects()
    }

    /// The clock 55 s in, past the token's lifetime less Convex's ten second leeway.
    fn due(&mut self) -> Result<(value::Time, Vec<Effect>), String> {
        let late = value::Time::decode(55_000.0, 55_000.0).ok_or("no time 55 s in")?;
        self.driver.due(late);
        Ok((late, self.driver.effects()))
    }
}

/// The forced token asks among `effects`.
fn forced(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Auth {
                    force_refresh: true,
                    ..
                }
            )
        })
        .count()
}

/// The queries `app:list` the `ModifyQuerySet` frames among `effects` add.
fn listed(effects: &[Effect]) -> usize {
    frames(effects)
        .iter()
        .filter(|frame| frame["type"] == "ModifyQuerySet")
        .filter_map(|frame| frame["modifications"].as_array())
        .flatten()
        .filter(|change| change["type"] == "Add" && change["udfPath"] == "app:list")
        .count()
}

/// docs/spec/sync/auth/switch.yaml, Refetch: a live session's user token, a minute long, confirmed,
/// holding a hosted query, then the clock past its lifetime less Convex's ten second leeway: the
/// forced token asks, the `Authenticate` frames, the socket closes and dials, and the held query
/// added again, that follow.
fn refreshed(dir: &Path) -> Result<[usize; 4], String> {
    let mut armed = Armed::open(dir, "late-refreshed")?;
    armed.driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 7,
            command: Command::Subscribe {
                query: 7,
                path: "app:list".to_owned(),
                args: value::Object::new(),
            },
        },
    );
    if listed(&armed.driver.effects()) != 1 {
        return Err("the session sent no hosted query to hold".to_owned());
    }
    let (late, mut after) = armed.due()?;
    let asks = forced(&after);
    if let Some((op, true)) = asked(&after) {
        after.extend(armed.token(late, op, Some(jwt(3))));
    }
    let redialed = after
        .iter()
        .filter(|effect| matches!(effect, Effect::Close { .. } | Effect::Connect { .. }))
        .count();
    let rerun = listed(&after);
    println!(
        "refreshed: {asks} forced token asks, {} Authenticate frames, {redialed} closes and dials, {rerun} held queries sent again",
        authenticates(&after)
    );
    Ok([asks, authenticates(&after), redialed, rerun])
}

/// Green where a live session's token, past its lifetime less the leeway, is fetched again forced
/// and sent on the same socket, which neither closes nor dials again, and no held query is sent
/// again.
///
/// # Errors
/// A store or driver failure.
pub fn refreshed_gate(dir: &Path) -> Result<bool, String> {
    let [forced, sent, redialed, rerun] = refreshed(dir)?;
    let holds = forced == 1 && sent == 1 && redialed == 0 && rerun == 0;
    println!(
        "{}",
        super::gate(
            "L2",
            "auth: a live session's token near its expiry",
            "forced token asks and Authenticate frames, closes, dials and held queries sent again",
            (1, 1),
            (forced + sent, redialed + rerun),
            "2, 0",
            holds
        )
    );
    Ok(holds)
}

/// docs/spec/sync/auth/switch.yaml, Refetch: a refetch the provider answers with no token. The
/// `Authenticate` frames naming no one, and the identity reads, that follow.
fn nulled(dir: &Path) -> Result<(usize, usize), String> {
    let mut armed = Armed::open(dir, "late-nulled")?;
    let (late, due) = armed.due()?;
    let (op, _) = asked(&due).ok_or("the due refetch asked for no token")?;
    let after = armed.token(late, op, None);
    let cleared = frames(&after)
        .iter()
        .filter(|frame| frame["type"] == "Authenticate" && frame["tokenType"] == "None")
        .count();
    Ok((cleared, usize::from(identity_read(&after).is_some())))
}

/// docs/spec/sync/auth/switch.yaml, Refetch: the network down when the refetch comes due, then up
/// and the socket open again: the forced token asks while down, and once open.
fn unreached(dir: &Path) -> Result<(usize, usize), String> {
    let mut armed = Armed::open(dir, "late-unreached")?;
    armed.driver.input(value::Time::ZERO, Input::Network(false));
    armed.driver.effects();
    let (late, down) = armed.due()?;
    armed.driver.input(late, Input::Network(true));
    let socket = connected(&armed.driver.effects()).ok_or("the driver did not connect again")?;
    armed.driver.input(
        late,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    armed.driver.effects();
    let (_, open) = armed.due()?;
    Ok((forced(&down), forced(&open)))
}

/// docs/spec/sync/auth/switch.yaml, Refetch: a provider switch while a refetch is with the
/// provider, and the same switch while it is only due: the operations each leaves outstanding.
fn switched(dir: &Path) -> Result<(usize, usize), String> {
    let mut due = Armed::open(dir, "late-switched-due")?;
    due.call(4, Some(2));
    let mut asked_ = Armed::open(dir, "late-switched-asked")?;
    asked_.due()?;
    asked_.call(4, Some(2));
    Ok((asked_.driver.outstanding(), due.driver.outstanding()))
}

/// docs/spec/sync/auth/switch.yaml, Refetch: the provider's token becoming none in place, the
/// deployment confirming it, then the clock past the old token's refetch: the forced token asks.
fn emptied(dir: &Path) -> Result<usize, String> {
    let mut armed = Armed::open(dir, "late-emptied")?;
    let (op, _) = asked(&armed.call(4, Some(1))).ok_or("the authentication asked for no token")?;
    let read = identity_read(&armed.token(value::Time::ZERO, op, None));
    let confirmed = armed.confirm(read);
    let (_, due) = armed.due()?;
    Ok(forced(&confirmed) + forced(&due))
}

/// docs/spec/sync/auth/switch.yaml, Refreshed: a relaunch whose provider answers its cached token,
/// expired, which the deployment refuses: the forced token asks, the `Refused` effects, and the
/// `Authenticate` frames naming the provider's fresh token on the socket dialed again.
fn relaunched(dir: &Path) -> Result<[usize; 3], String> {
    let (store, entropy) = store(dir, "late-relaunched")?;
    (|| {
        prepare(&store, &schema())?;
        store.identity().write("unauthenticated", None, None)
    })()
    .map_err(|error| error.to_string())?;
    let (mut driver, socket, _) = linked(store, entropy)?;
    let now = value::Time::ZERO;
    driver.input(
        now,
        Input::Call {
            call: 3,
            command: Command::Authenticate { provider: Some(1) },
        },
    );
    let mut effects = driver.effects();
    let (cached, _) = asked(&effects).ok_or("the relaunch asked for no token")?;
    driver.input(
        now,
        Input::Token {
            op: cached,
            result: Ok(Some(jwt(1))),
        },
    );
    effects.extend(driver.effects());
    driver.input(
        now,
        Input::Frame {
            socket,
            text: r#"{"type":"AuthError","error":"expired","baseVersion":0,"authUpdateAttempted":true}"#,
        },
    );
    let mut refused = driver.effects();
    if let Some(now) = driver
        .wake()
        .and_then(|wake| value::Time::decode(wake.at, wake.at))
    {
        driver.due(now);
    }
    refused.extend(driver.effects());
    let asks = forced(&refused);
    let (op, _) = asked(&refused).ok_or("the refused relaunch asked for no token")?;
    effects.extend(refused);
    driver.input(
        now,
        Input::Token {
            op,
            result: Ok(Some(jwt(2))),
        },
    );
    let dialed = driver.effects();
    let socket = connected(&dialed).ok_or("the relaunch did not dial again")?;
    effects.extend(dialed);
    driver.input(
        now,
        Input::Connected {
            socket,
            result: Ok(()),
        },
    );
    let opened = driver.effects();
    let fresh = frames(&opened)
        .iter()
        .filter(|frame| frame["type"] == "Authenticate" && frame["value"] == jwt(2))
        .count();
    effects.extend(opened);
    let signed_out = effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Refused))
        .count();
    Ok([asks, signed_out, fresh])
}

/// Green where a refetch answered with no token signs the open socket out in place and reads the
/// identity again; a refetch due while the network is down waits for the socket to open; a
/// provider switch lets go of the refetch in flight; a confirmed empty token arms none; and a
/// relaunch whose cached token expired resumes signed in under a forced one.
///
/// # Errors
/// A store or driver failure.
pub fn refetched_gate(dir: &Path) -> Result<bool, String> {
    let (cleared, read) = nulled(dir)?;
    let (down, open) = unreached(dir)?;
    let (asked_, due) = switched(dir)?;
    let emptied = emptied(dir)?;
    let [asks, signed_out, fresh] = relaunched(dir)?;
    let rows = [
        (
            "auth: a refetch answered with no token",
            "Authenticate naming no one, identity reads",
            (cleared, read),
            "1, 1",
            cleared == 1 && read == 1,
        ),
        (
            "auth: a refetch due while the network is down",
            "forced token asks (down, open again)",
            (down, open),
            "0, then 1",
            down == 0 && open == 1,
        ),
        (
            "auth: a provider switch while a refetch is in flight",
            "operations outstanding (in flight, only due)",
            (asked_, due),
            "equal",
            asked_ == due,
        ),
        (
            "auth: a token emptied in place and confirmed",
            "forced token asks",
            (emptied, 0),
            "0",
            emptied == 0,
        ),
        (
            "auth: a relaunch whose cached token expired",
            "forced token asks, Refused, Authenticate frames of the fresh token",
            (asks + fresh, signed_out),
            "2, 0",
            asks == 1 && fresh == 1 && signed_out == 0,
        ),
    ];
    let mut holds = true;
    for (name, unit, counts, bound, held) in rows {
        holds &= held;
        println!(
            "{}",
            super::gate("L2", name, unit, (1, 1), counts, bound, held)
        );
    }
    Ok(holds)
}
