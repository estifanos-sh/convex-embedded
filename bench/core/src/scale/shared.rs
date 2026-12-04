//! `shared <pack> <socket> [keystrokes] [dir]`: the `shared` check's `plain` control in process
//! (`packages/embedded/bench/shared.ts`, `shared-plain`), over the real kernel and driver and the
//! bench application's deployment (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). Two
//! devices hold one sheet; B goes offline; A writes the sheet's plain name `keystrokes` times
//! (`structured:rename`), each one more `a`; B, still offline, writes it `keystrokes` times, each
//! A's last name and one more `b`; B comes back and both answer their sockets until quiet, and
//! each device must show the deployment's name.
//!
//! `eager`: A's pushes are answered as it writes, so all of them commit before B returns, and the
//! deployment's name is B's last, every keystroke of both. `lazy`: A's pushes are left on the wire
//! until B has returned and landed, as a live device's writes return before its pushes land: B's
//! return lands B's last name, every keystroke of both (Principle 5), and A's pushes, committing
//! after it, leave A's last name, as plain Convex's last commit does.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use value::Value;

use super::device::Driven;
use super::heavy::Socket;
use super::structured::{Case, Device, SNAPSHOT, object};

/// The deployment's session that reads its own snapshot, apart from every device's.
const READER: u32 = 1_000;

fn name(value: &Value) -> String {
    match value {
        Value::Object(sheet) => match sheet.get("name") {
            Some(Value::String(name)) => name.clone(),
            _ => "null".to_owned(),
        },
        _ => "null".to_owned(),
    }
}

/// The deployment's own run of the snapshot's name.
fn deployed(case: &mut Case<'_>) -> Result<String, String> {
    case.socket.seat(READER);
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{
            "type": "Add",
            "queryId": 0,
            "udfPath": "structured:snapshot",
            "args": [{ "run": case.run }],
        }],
    });
    let frames = case.socket.read(&frame.to_string())?;
    let transition: serde_json::Value = frames
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    Ok(transition["modifications"][0]["value"]["name"]
        .as_str()
        .map_or_else(|| "null".to_owned(), str::to_owned))
}

fn count(text: &str, mark: char) -> usize {
    text.chars().filter(|&c| c == mark).count()
}

/// Each device's and the deployment's name once every device is quiet, against the last commit:
/// A's last name where B landed first (`landed_b`), every keystroke of both where A's did.
fn judged(
    case: &mut Case<'_>,
    keystrokes: usize,
    landed_b: Option<(usize, usize)>,
    sent_before: &BTreeMap<String, u64>,
) -> Result<serde_json::Value, String> {
    let want = deployed(case)?;
    let shown: Vec<String> = case
        .devices
        .iter()
        .map(|device| {
            device
                .driven
                .shown(SNAPSHOT)
                .and_then(|bytes| Value::decode(bytes).ok())
                .map_or_else(|| "loading".to_owned(), |value| name(&value))
        })
        .collect();
    let mut failures = Vec::new();
    if let Some((a, b)) = landed_b
        && (a != keystrokes || b != keystrokes)
    {
        failures.push(format!(
            "b's return landed {a} a and {b} b of {keystrokes} each before a's pushes"
        ));
    }
    let last = if landed_b.is_some() {
        "a".repeat(keystrokes)
    } else {
        format!("{}{}", "a".repeat(keystrokes), "b".repeat(keystrokes))
    };
    if want != last {
        failures.push(format!(
            "the deployment holds {} a and {} b, not the last commit's {} a and {} b",
            count(&want, 'a'),
            count(&want, 'b'),
            count(&last, 'a'),
            count(&last, 'b')
        ));
    }
    for (at, showing) in shown.iter().enumerate() {
        if *showing != want {
            failures.push(format!(
                "device {at} shows {} a {} b where the deployment shows {} a {} b",
                count(showing, 'a'),
                count(showing, 'b'),
                count(&want, 'a'),
                count(&want, 'b')
            ));
        }
    }
    let returned: serde_json::Map<String, serde_json::Value> = case
        .socket
        .sent
        .iter()
        .map(|(kind, n)| {
            let before = sent_before.get(kind).copied().unwrap_or(0);
            (
                kind.clone(),
                serde_json::Value::from(n.saturating_sub(before)),
            )
        })
        .collect();
    Ok(serde_json::json!({
        "landedB": landed_b,
        "deployed": [count(&want, 'a'), count(&want, 'b')],
        "failures": failures,
        "sent": case.socket.sent,
        "returned": returned,
        "failed": case.socket.failed,
        "closes": case.socket.closes,
    }))
}

fn case(
    pack: &str,
    program: &str,
    dir: &Path,
    keystrokes: usize,
    lazy: bool,
    log: &mut Vec<String>,
) -> Result<serde_json::Value, String> {
    let run = format!("shared-{}", if lazy { "lazy" } else { "eager" });
    let mut socket = Socket::open(program)?;
    socket.write(
        "structured:create",
        &serde_json::json!({ "run": run, "name": "" }),
    )?;
    let mut case = Case {
        socket,
        devices: Vec::new(),
        run,
        log,
        lazy,
    };
    let ran = (|| -> Result<serde_json::Value, String> {
        for at in 0..2 {
            let driven = Driven::apart(pack, &dir.join(format!("{lazy}-{at}")))?;
            case.devices.push(Device {
                driven,
                online: true,
            });
            case.watch(at)?;
        }
        case.relaunch(1, false)?;
        let mut typed_a = String::new();
        for _ in 0..keystrokes {
            typed_a.push('a');
            let args = object(&case.run, &[("name", Value::String(typed_a.clone()))]);
            case.write(0, "structured:rename", &args)?;
        }
        let mut typed_b = String::new();
        for _ in 0..keystrokes {
            typed_b.push('b');
            let args = object(
                &case.run,
                &[("name", Value::String(format!("{typed_a}{typed_b}")))],
            );
            case.write(1, "structured:rename", &args)?;
        }
        let sent_before = case.socket.sent.clone();
        let landed_b = if lazy {
            let b = case.devices.get_mut(1).ok_or("no device b")?;
            b.driven.relaunch(true)?;
            b.online = true;
            case.socket.seat(1);
            case.socket.answer(&mut b.driven)?;
            let deployed_b = deployed(&mut case)?;
            case.watch(1)?;
            Some((count(&deployed_b, 'a'), count(&deployed_b, 'b')))
        } else {
            case.relaunch(1, true)?;
            None
        };
        for _ in 0..3 {
            for at in 0..2 {
                case.quiet(at)?;
            }
        }
        judged(&mut case, keystrokes, landed_b, &sent_before)
    })();
    case.socket.close();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale shared <pack> <socket.mjs> [keystrokes] [dir]");
        return ExitCode::FAILURE;
    };
    let keystrokes = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(200);
    let dir = args.get(3).map_or_else(
        || std::env::temp_dir().join("device-harness/shared"),
        std::path::PathBuf::from,
    );
    let mut red = [0_u64; 2];
    for (lazy, schedule) in [(false, "eager"), (true, "lazy")] {
        let mut log = Vec::new();
        let line = match case(pack, program, &dir, keystrokes, lazy, &mut log) {
            Ok(mut report) => {
                report["schedule"] = schedule.into();
                report["pass"] = report["failures"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
                    .into();
                report
            }
            Err(error) => serde_json::json!({
                "schedule": schedule,
                "error": error,
                "pass": false,
                "steps": log.iter().rev().take(20).collect::<Vec<_>>(),
            }),
        };
        if line["pass"] != true
            && let Some(red) = red.get_mut(usize::from(lazy))
        {
            *red += 1;
        }
        println!("{line}");
    }
    std::fs::remove_dir_all(&dir).ok();
    let [eager, lazy] = red;
    let pass = eager == 0 && lazy == 0;
    println!(
        "{}",
        bench_trace::gate(
            "core",
            "shared plain lands",
            "cases whose deployment landed other than the last commit or a device showed other than the deployment, pushes answered at once, then left on the wire past b's return",
            (1, 1),
            (eager, lazy),
            "= 0",
            pass,
        )
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
