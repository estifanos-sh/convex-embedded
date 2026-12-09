//! Answers that arrive after the phase they were asked in ended, each driven through the driver's
//! own inputs:
//!
//! - `token`: an in-place authentication's token is still with the provider when the deployment
//!   refuses the session (an `AuthError`, then a provider that answers the forced token with none).
//!   The late token then authenticates nothing: no `Authenticate` names it, and the session reads
//!   signed out (docs/spec/sync/auth/switch.yaml, Refused).
//! - `reset`: the identity read answers `resetting`, the deployment refuses the `reset` the session
//!   sent, and the read's next answer says no reset runs: the refused `reset` goes again, once
//!   (docs/spec/sync/reset.md, Begin).

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Effect, Input, Operations};

use super::driver::{
    connected, identity_read, linked, open, prepare, signed_out, store, timestamp,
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
    let running = quiet.replacen('{', r#"{"resetting":"running","#, 1);
    let mut feed = |text: &str| {
        driver.input(now, Input::Frame { socket, text });
        driver.effects()
    };
    let first = resets(&feed(&identified(query, (0, set), 0, &running)));
    let [request] = first[..] else {
        return Err(format!("a resetting answer sent {} resets", first.len()));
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
