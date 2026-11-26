//! Crossed, crowded, unrevoked and rotated reopens.

use remote::Command;
use std::path::Path;

use super::{Answers, Ended, Played, Pushes, Setup, fresh, pull, written};

/// docs/spec/fields/log.yaml, Unlisted: the row moves to the query's other page while a write of
/// its field waits, the other page's rows landing first or the row's exit from its page.
pub(super) fn crossed(dir: &Path, exit_first: bool) -> Result<(usize, u64, usize), String> {
    let setup = Setup {
        answers: Answers::Withheld,
        pushes: Pushes::Merged,
        pages: 1,
        split: Some(0),
        ..Setup::default()
    };
    let name = format!("crossed-{exit_first}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.split = Some(1);
    let pages = (0..2)
        .map(|at| serde_json::from_str(&played.page_at("notes:get", Some(at))))
        .collect::<Result<Vec<serde_json::Value>, _>>()
        .map_err(|error| error.to_string())?;
    let mut updates = Vec::new();
    if exit_first {
        let exits = played
            .feeds
            .iter()
            .filter(|(_, (request, _))| request["at"].as_u64() == Some(0))
            .map(|(query, (request, _))| (*query, request.clone()))
            .collect::<Vec<_>>();
        for (query, request) in exits {
            let answer = super::super::driver::fetched(&pages[0], &request)?;
            played.served.repage(&request, pages[0].clone());
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{answer},"logLines":[]}}"#
            ));
        }
    }
    for (query, moved) in played.served.moved()? {
        let mut moved =
            serde_json::from_str::<serde_json::Value>(&moved).map_err(|error| error.to_string())?;
        moved["pages"] = serde_json::Value::Array(pages.clone());
        for span in moved["spans"].as_array_mut().into_iter().flatten() {
            if let Some(span) = span.as_object_mut() {
                span.remove("moved");
            }
        }
        played.served.keep(&moved.to_string());
        updates.push(format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{moved},"logLines":[]}}"#
        ));
    }
    played.transition(&updates);
    played.drain()?;
    played.answers = Answers::Now;
    let updates = std::mem::take(&mut played.withheld)
        .into_iter()
        .map(|query| played.tail(query, false))
        .collect::<Vec<_>>();
    played.transition(&updates);
    played.drain()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, reader.fields().let_go(), played.pushed))
}

pub(super) fn crossed_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, let_go, pushed) = crossed(dir, false)?;
    let entered = waiting == 0 && let_go == 0 && pushed == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "crossed: the row enters the query's other page, then leaves its own, a write waiting",
            "fields let go",
            (1, 1),
            (let_go, let_go),
            &format!("= 0, {waiting} waiting, {pushed} pushed"),
            entered
        )
    );
    let (waiting, let_go, pushed) = crossed(dir, true)?;
    let exited = waiting == 0 && let_go == 0 && pushed == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "crossed: the row leaves its page in the transition the query's other page lands it",
            "fields let go",
            (1, 1),
            (let_go, let_go),
            &format!("= 0, {waiting} waiting, {pushed} pushed"),
            exited
        )
    );
    Ok(entered && exited)
}

/// docs/spec/fields/feeds.yaml, Walked: a page whose run carries none of `n` fields' tails.
pub(super) fn crowded(dir: &Path, n: usize) -> Result<(usize, u64, usize), String> {
    let setup = Setup {
        answers: Answers::Walked,
        count: n,
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("crowded-{n}"), setup, &["notes:get"])?;
    let first = played.reads;
    for at in 0..n {
        super::super::lacked::rich(&reader, &format!("m{at}"), &format!("r{at}"), "hellox")?;
    }
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, reader.fields().let_go(), played.reads - first))
}

pub(super) fn crowded_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 3;
    let (small, large) = (crowded(dir, N)?, crowded(dir, 10 * N)?);
    println!(
        "H1 crowded: {N} fields, {} waiting, {} let go, {} reads; {} fields, {} waiting, {} let go, {} reads",
        small.0,
        small.1,
        small.2,
        10 * N,
        large.0,
        large.1,
        large.2
    );
    let n = u64::try_from(N).unwrap_or(0);
    let waiting = small.0 == 0 && large.0 == 0 && small.1 == n && large.1 == 10 * n;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "crowded: fields' writes waiting on a page that carries no tail",
            "writes waiting unlanded",
            (n, 10 * n),
            (small.0, large.0),
            "= 0, every field let go",
            waiting
        )
    );
    let reads = small.2 == large.2;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "crowded: rows reads to let them go",
            "rows reads",
            (n, 10 * n),
            (small.2, large.2),
            "equal at n and 10n",
            reads
        )
    );
    Ok(waiting && reads)
}

/// docs/spec/fields/feeds.yaml, Unrevoked: `n` followed fields under capabilities on one page,
/// half with writes waiting, every `open` refused in a frame of its own, then the page handing the
/// same capabilities again. Answers the rows reads from the refusals on and the opens the handing
/// sent again; `sealed` instead holds the opens on the wire while the page hands a newer bound and
/// answers the writes made after the refusals, before any page hands again, that wait under a
/// capability.
pub(super) fn unrevoked(dir: &Path, n: usize, sealed: bool) -> Result<[usize; 3], String> {
    let setup = Setup {
        answers: Answers::Withheld,
        count: n,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(
        dir,
        &format!("unrevoked-{n}-{sealed}"),
        setup,
        &["notes:get"],
    )?;
    for at in (0..n).step_by(2) {
        super::super::lacked::rich(&reader, &format!("m{at}"), &format!("r{at}"), "hellox")?;
    }
    played.answers = Answers::Refused;
    played.sealing = sealed;
    let (watches, refusals) = (played.watches, played.refusals);
    let withheld = std::mem::take(&mut played.withheld);
    let updates = withheld
        .iter()
        .map(|query| played.tail(*query, true))
        .collect::<Vec<_>>();
    played.transition(&updates);
    played.drain()?;
    if sealed {
        played.bound += 1;
        played.handed()?;
        played.drain()?;
    }
    played.sealing = false;
    for frame in std::mem::take(&mut played.sealed) {
        played.answer(&frame)?;
    }
    if sealed {
        played.deaf = true;
        played.drain()?;
        for at in (0..n).step_by(2) {
            super::super::lacked::rich(&reader, &format!("w{at}"), &format!("r{at}"), "helloxy")?;
        }
        let capped = reader
            .fields()
            .followed()
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|follow| follow.cap.is_some() && !follow.landed)
            .count();
        let refused = played.refusals - refusals;
        println!("H1 unrevoked {n} sealed: {refused} refused, {capped} waiting under a capability");
        return Ok([0, 0, capped]);
    }
    played.drain()?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    let reads = played.watches - watches;
    let refused = played.refusals - refusals;
    let seeds = played.seeds;
    played.call(
        11,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    played.handed()?;
    played.drain()?;
    let again = played.seeds - seeds;
    println!("H1 unrevoked {n}: {refused} refused, {reads} reads, {again} opens again");
    Ok([reads, again, 0])
}

pub(super) fn unrevoked_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 4;
    let (small, large) = (unrevoked(dir, N, false)?, unrevoked(dir, 10 * N, false)?);
    let (early, late) = (unrevoked(dir, N, true)?, unrevoked(dir, 10 * N, true)?);
    let n = u64::try_from(N).unwrap_or(0);
    let reads = small[0] == large[0];
    println!(
        "{}",
        super::super::gate(
            "H1",
            "unrevoked: rows reads from the refusals on, one page held",
            "rows reads",
            (n, 10 * n),
            (small[0], large[0]),
            "equal at n and 10n",
            reads
        )
    );
    let again = small[1] + large[1] == 0;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "unrevoked: opens sent again when the page hands the refused capability",
            "opens",
            (n, 10 * n),
            (small[1], large[1]),
            "= 0",
            again
        )
    );
    let capped = early[2] + late[2] == 0;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "unrevoked: writes after the refusal waiting under a capability",
            "follows",
            (n, 10 * n),
            (early[2], late[2]),
            "= 0",
            capped
        )
    );
    Ok(reads && again && capped)
}

/// docs/spec/sync/drift.yaml, Rotated
pub(super) fn rotated(dir: &Path) -> Result<(usize, Ended), String> {
    let (store, mut entropy) = fresh(dir, "rotated", Setup::default())?;
    let setup = Setup {
        answers: Answers::Withheld,
        ..Setup::default()
    };
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "written")?;
    let Played { driver, .. } = played;
    drop(driver.retire());
    let setup = Setup {
        answers: Answers::Refused,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, _) = Played::over(reader, &mut entropy, setup, &["notes:get"])?;
    played.call(3, pull());
    played.drain()?;
    played.call(4, Command::Authenticate { provider: None });
    played.drain()?;
    Ok((played.refusals, played.ended))
}

pub(super) fn rotated_gate(dir: &Path) -> Result<bool, String> {
    let (refused, ended) = rotated(dir)?;
    let reset = matches!(&ended, Some(Err(why)) if why.contains("reset"));
    println!("H1 rotated: {refused} opens refused, the epoch ended the driver: {reset}");
    let pass = refused == 1 && reset;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "rotated: a refused capability ends with its epoch",
            "drivers running on",
            (1, 1),
            (usize::from(!pass), usize::from(!pass)),
            "= 0",
            pass
        )
    );
    Ok(pass)
}
