//! `auth <pack> [dir]`: what one `setAuth` costs the core (docs/laws/identity.md, Partition
//! switch). A client's provider, its source set and `n` watches open as it, sets a new source
//! whose token names no one, as the store's signed-out identity does: counted are the inputs the
//! host hands the core (the set and each token read's answer), the effects the core answers with
//! by kind, the publications, and the allocations, until the core idles. A host that restarts
//! its watches on a switch (a page's client) adds their `unwatch` and `watch`, counted on its side
//! (`walker authswitch`).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Reply, Stand};

use super::device::{now, request, watch_args, Driven};
use crate::HEAP;

#[derive(Default)]
struct Switched {
    inputs: u64,
    effects: BTreeMap<&'static str, u64>,
    blocks: u64,
    settled: Vec<(u32, CoreAnswer)>,
}

const fn kind(effect: &CoreEffect) -> &'static str {
    match effect {
        CoreEffect::Settle { .. } => "settle",
        CoreEffect::Publish { .. } => "publish",
        CoreEffect::Auth { .. } => "auth",
        CoreEffect::Identity { .. } => "identity",
        CoreEffect::Holder { .. } => "holder",
        CoreEffect::Moved { .. } => "moved",
        CoreEffect::Status { .. } => "status",
        CoreEffect::Tick { .. } => "tick",
        _ => "other",
    }
}

/// Runs the core with `inputs` until it idles, answering each token read with no token, and
/// counting what crossed.
fn run(driven: &mut Driven, mut inputs: Vec<CoreInput>) -> Result<Switched, String> {
    let mut switched = Switched::default();
    let (usage, ran) = HEAP.measure(|| {
        for _ in 0..10_000 {
            driven.step += 1;
            switched.inputs += inputs.len() as u64;
            let reply = driven
                .core
                .run(now(driven.step), std::mem::take(&mut inputs));
            let busy = Reply::decode(&reply, &mut |input| {
                let busy = input.bool()?;
                if input.bool()? {
                    input.f64()?;
                }
                while !input.rest().is_empty() {
                    let effect = CoreEffect::decode(input)?;
                    *switched.effects.entry(kind(&effect)).or_default() += 1;
                    match effect {
                        CoreEffect::Auth { op, .. } => inputs.push(CoreInput::Token {
                            op,
                            token: None,
                            failure: None,
                        }),
                        CoreEffect::Settle { call, answer } => {
                            switched.settled.push((call, answer));
                        }
                        _ => {}
                    }
                }
                Ok(busy)
            })
            .map_err(|failure| failure.message)?;
            if !busy && inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    });
    ran?;
    switched.blocks = usage.blocks;
    Ok(switched)
}

/// The provider a client of the core arrived with.
fn arrive(driven: &mut Driven) -> Result<u32, String> {
    let call = driven.next_call();
    let ran = run(
        driven,
        vec![CoreInput::Arrive {
            call,
            hosted: false,
        }],
    )?;
    ran.settled
        .into_iter()
        .find_map(|(settled, answer)| match answer {
            CoreAnswer::Provider { provider } if settled == call => Some(provider),
            _ => None,
        })
        .ok_or_else(|| "arrive numbered no provider".to_owned())
}

fn set(driven: &mut Driven, provider: u32) -> Result<Switched, String> {
    let call = driven.next_call();
    run(
        driven,
        vec![CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        }],
    )
}

/// The subscriber `id` of the `at`th window, made as `provider`.
fn watch(id: u32, at: u32, provider: u32) -> CoreInput<'static> {
    let mut request = request(
        CallKind::Query,
        "watch:window",
        &watch_args("a", &[("lo", 0.0), ("hi", f64::from(20 + at))]),
    );
    request.stand = Stand::Provider { provider };
    CoreInput::Watch {
        watch: id,
        provider,
        request,
        hosted: false,
    }
}

/// One switch of a provider `n` watches are open as; with `restart`, the host closes and opens
/// each again with it, as a page's client does.
fn switch(pack: &str, dir: &Path, n: u32, restart: bool) -> Result<Switched, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("auth-{n}-{restart}")))?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &watch_args("a", &[("count", 20.0), ("bytes", 64.0)]),
    )?;
    let provider = arrive(&mut driven)?;
    set(&mut driven, provider)?;
    let watches = (1..=n).map(|at| watch(at, at, provider)).collect();
    run(&mut driven, watches)?;
    let call = driven.next_call();
    let mut inputs = vec![CoreInput::Auth {
        call,
        provider,
        source: true,
        fresh: true,
    }];
    if restart {
        inputs.extend((1..=n).map(|at| CoreInput::Unwatch { watch: at }));
        inputs.extend((1..=n).map(|at| watch(n + at, at, provider)));
    }
    run(&mut driven, inputs)
}

fn laws(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 10;
    for (restart, label) in [
        (false, "auth switch"),
        (true, "auth switch, watches reopened"),
    ] {
        let (small, large) = (
            switch(pack, dir, n, restart)?,
            switch(pack, dir, 10 * n, restart)?,
        );
        let mut rows = vec![
            (
                "inputs",
                "inputs handed the core",
                small.inputs,
                large.inputs,
            ),
            ("allocations", "allocations", small.blocks, large.blocks),
        ];
        let kinds: std::collections::BTreeSet<_> =
            small.effects.keys().chain(large.effects.keys()).collect();
        for kind in kinds {
            rows.push((
                *kind,
                "effects of the kind",
                small.effects.get(kind).copied().unwrap_or(0),
                large.effects.get(kind).copied().unwrap_or(0),
            ));
        }
        for (name, unit, at, at_m) in rows {
            println!(
                "{}",
                super::gate(
                    "A1",
                    &format!("{label} {name}"),
                    &format!("{unit} per setAuth"),
                    (u64::from(n), u64::from(10 * n)),
                    (at, at_m),
                    "report",
                    true,
                )
            );
        }
    }
    Ok(true)
}

/// `auth <pack> [dir]`: the auth switch counts alone.
pub(crate) fn auth(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale auth <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("auth-scale"),
        std::path::PathBuf::from,
    );
    let measured = laws(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("auth: {error}");
            ExitCode::FAILURE
        }
    }
}
