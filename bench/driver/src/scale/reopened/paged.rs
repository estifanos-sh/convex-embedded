//! Paged, opened, unanswered, past, resubscribed and identified reopens.

use remote::Command;
use std::path::Path;
use std::sync::Arc;
use storage::{EmbeddedStore, Value};

use super::{
    Answers, CAP, Ended, MOVED, Played, Pushes, ROW, Setup, fresh, leave, read, text, written,
};

/// docs/spec/fields/log.yaml, Unrendered.
pub fn paged(
    dir: &Path,
    pages: u64,
    left: bool,
) -> Result<(usize, &'static str, usize, usize, u64), String> {
    let setup = Setup {
        answers: if left {
            Answers::Withheld
        } else {
            Answers::Now
        },
        pages,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) =
        Played::open(dir, &format!("paged-{pages}-{left}"), setup, &["notes:get"])?;
    let operations = || reader.maintenance().counters().operations;
    let before = operations();
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    if left {
        played.scoped(5, leave("notes:get"))?;
        played.release()?;
    }
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let rendered = match image {
        Some(Value::Object(row)) => match row.get("body") {
            Some(body) => text(body).len(),
            _ => 0,
        },
        _ => 0,
    };
    let answer = read(&reader)?;
    Ok((
        played.reads,
        answer,
        rendered,
        played.followed(),
        operations() - before,
    ))
}

pub fn paged_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for left in [false, true] {
        let (few, many) = (3_u64, 30_u64);
        let small = paged(dir, few, left)?;
        let large = paged(dir, many, left)?;
        let shape = if left { "left" } else { "watched" };
        println!(
            "H1 paged, {shape}: {few} pages, {} reads, {} store operations ({} a page), a read finds {}, {} characters; {many} pages, {} reads, {} store operations ({} a page), a read finds {}, {} characters",
            small.0,
            small.4,
            small.4 / few,
            small.1,
            small.2,
            large.0,
            large.4,
            large.4 / many,
            large.1,
            large.2,
        );
        for (name, unit, shown, expected, pass) in [
            (
                "feed reads sent, a read a page",
                "feed reads",
                (small.0, large.0),
                "= pages + 2, the last tail's and the landing's",
                small.0 as u64 == few + 2 && large.0 as u64 == many + 2,
            ),
            (
                "a run reads the field its write landed on",
                "characters rendered",
                (small.2, large.2),
                "= pages + 1",
                small.2 as u64 == few + 1 && large.2 as u64 == many + 1 && large.1 == "readable",
            ),
            (
                "reads on the wire once it answered no more, its record unanswered",
                "feed reads on the wire",
                (small.3, large.3),
                "= 1",
                small.3 == 1 && large.3 == 1,
            ),
        ] {
            println!(
                "{}",
                super::super::gate(
                    "H1",
                    &format!("paged, {shape}: {name}"),
                    unit,
                    (few, many),
                    shown,
                    expected,
                    pass
                )
            );
            held &= pass;
        }
    }
    Ok(held)
}

/// docs/spec/fields/log.yaml, Seeded.
pub fn opens(dir: &Path) -> Result<(usize, usize, u64, usize), String> {
    let setup = Setup {
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "opens", setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "written")?;
    let asked = played.seeds;
    written(&mut played, &reader, "m2", "again")?;
    Ok((asked, played.seeds, reader.fields().let_go(), played.pushed))
}

pub fn opens_gate(dir: &Path) -> Result<bool, String> {
    let (asked, again, went, pushed) = opens(dir)?;
    println!(
        "H1 opens: {asked} fields opened by a first write, {again} once a second stood on it, {went} let go, {pushed} pushes"
    );
    let mut held = true;
    for (name, unit, shown, expected, pass) in [
        (
            "a started field with no row under the bound: a first write opens it",
            "fields opened",
            asked,
            "= 1",
            asked == 1,
        ),
        (
            "no log reaches the value: let go at head, a second write opens nothing",
            "fields let go",
            usize::try_from(went).unwrap_or(0),
            "= 1",
            went == 1 && again == asked && pushed == 1,
        ),
    ] {
        println!(
            "{}",
            super::super::gate("H1", name, unit, (1, 1), (shown, shown), expected, pass)
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/log.yaml, Seeded: a field followed and its `open` held on the wire, the field
/// let go (gone from the driver's follows) and granted again, so followed anew, before that open
/// answers; then the first open answered while the second's is still on the wire, and the field
/// written again. Answers the opens sent for the first follow, for the second, and after the
/// first's answer, and the fields the second follow still holds once the first's answer is in:
/// that answer is the first follow's, so it neither ends nor opens the second.
pub fn refollowed(dir: &Path) -> Result<[usize; 4], String> {
    let setup = Setup {
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "refollowed", setup, &["notes:get"])?;
    played.sealing = true;
    written(&mut played, &reader, "m1", "written")?;
    let first = played.seeds;
    let followed = |store: &storage::EmbeddedStore| {
        store.fields().followed().map_err(|error| error.to_string())
    };
    let place = (
        "notes".to_owned(),
        followed(&reader)?
            .first()
            .ok_or("the write followed no field")?
            .row
            .clone(),
        "body".to_owned(),
    );
    reader
        .fields()
        .unreached(&place)
        .map_err(|error| error.to_string())?;
    played.call(11, super::pull());
    played.drain()?;
    reader
        .fields()
        .grant_all(&[(place.0, place.1, place.2, CAP.to_owned(), 0)])
        .map_err(|error| error.to_string())?;
    written(&mut played, &reader, "m2", "again")?;
    let second = played.seeds - first;
    played.sealing = false;
    let mut sealed = std::mem::take(&mut played.sealed).into_iter();
    let opened = sealed.next().ok_or("no open went on the wire")?;
    played.answer(&opened)?;
    let replayed = played.seeds;
    played.drain()?;
    let kept = followed(&reader)?.len();
    written(&mut played, &reader, "m3", "third")?;
    played.handed()?;
    played.drain()?;
    let during = played.seeds - replayed;
    for frame in sealed {
        played.answer(&frame)?;
    }
    played.drain()?;
    println!(
        "H1 refollowed: {first} opens for the first follow, {second} for the second, {during} after the first's answer, {kept} fields the second follow holds after it, {} let go",
        reader.fields().let_go()
    );
    Ok([first, second, during, kept])
}

pub fn refollowed_gate(dir: &Path) -> Result<bool, String> {
    let [first, second, during, kept] = refollowed(dir)?;
    let pass = first == 1 && second == 1 && during == 0 && kept == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "refollowed: a field gone and followed again while its open is on the wire",
            "opens a follow",
            (1, 1),
            (first, second + during),
            &format!("= 1 each, the first's answer ending no follow ({kept} kept, = 1)"),
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Seeded, Unlanded.
pub fn unanswered(dir: &Path, again: bool) -> Result<[usize; 4], String> {
    let setup = Setup {
        answers: Answers::Ungranted,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let name = format!("unanswered-{again}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "written")?;
    if again {
        reader
            .fields()
            .grant_all(&[(
                "notes".to_owned(),
                ROW.to_owned(),
                "body".to_owned(),
                CAP.to_owned(),
                0,
            )])
            .map_err(|error| error.to_string())?;
    }
    written(&mut played, &reader, "m2", "again")?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    let went = usize::try_from(reader.fields().let_go()).unwrap_or(usize::MAX);
    Ok([played.seeds, went, waiting, played.followed()])
}

pub fn unanswered_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for (again, opens, went) in [(false, 1, 1), (true, 2, 2)] {
        let [seeds, gone, waiting, reads] = unanswered(dir, again)?;
        let how = if again {
            "the bound granted again"
        } else {
            "the bound spent"
        };
        println!(
            "H1 unanswered, {how}: {seeds} opens, {gone} let go, {waiting} writes waiting on a feed, {reads} feed reads"
        );
        let pass = seeds == opens && gone == went && waiting == 0;
        println!(
            "{}",
            super::super::gate(
                "H1",
                &format!("unanswered, {how}: a write waits on no open"),
                "fields waiting",
                (1, 1),
                (waiting, waiting),
                &format!("= 0, {opens} opens, {went} let go"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/feeds.yaml, Tail: a write waiting under its `open`'s bound, its page's runs
/// reading the tail at a later snapshot than the bound, as each run after the open does.
pub fn past(dir: &Path, ahead: u64) -> Result<(usize, usize), String> {
    let setup = Setup {
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("ahead-{ahead}"), setup, &["notes:get"])?;
    played.ahead = ahead;
    written(&mut played, &reader, "m1", "hellox")?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    let landed = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.landed)
        .count();
    Ok((waiting, landed))
}

pub fn past_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for (shift, name) in [
        (
            0,
            "a write under its open's bound, its tail read at the bound",
        ),
        (
            1,
            "a write under its open's bound, its tail read past the bound",
        ),
    ] {
        let (waiting, landed) = past(dir, shift)?;
        let pass = waiting == 0;
        println!(
            "{}",
            super::super::gate(
                "H1",
                name,
                "writes waiting unlanded",
                (1, 1),
                (waiting, waiting),
                &format!("= 0, {landed} landed"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/feeds.yaml, Tail: a rerun of the watch a write's bound replaces, read past
/// the bound, files nothing the writes could not stand on.
pub fn resubscribed(dir: &Path) -> Result<(usize, u64, usize), String> {
    let setup = Setup {
        pages: 2,
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "resubscribed", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    super::super::lacked::rich(&reader, "m1", ROW, &value)?;
    played.edited("there")?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    played.tails()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, reader.fields().let_go(), played.pushed))
}

pub fn resubscribed_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, let_go, pushed) = resubscribed(dir)?;
    let pass = waiting == 0 && let_go == 0 && pushed == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "resubscribed: another device's edit past the bound of waiting writes",
            "writes let go to run at head",
            (1, 1),
            (let_go, let_go),
            &format!("= 0, {waiting} waiting, {pushed} pushed"),
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Unlisted: the row leaves the run before its field's write lands.
pub fn unlisted(dir: &Path) -> Result<(usize, u64, usize), String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "unlisted", setup, &["notes:get"])?;
    played.gone = true;
    written(&mut played, &reader, "m1", "hellox")?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, reader.fields().let_go(), played.pushed))
}

pub fn unlisted_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, let_go, pushed) = unlisted(dir)?;
    let pass = waiting == 0 && let_go == 1 && pushed == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "unlisted: the row leaves the run while a write of its field waits unlanded",
            "records pushed",
            (1, 1),
            (pushed, pushed),
            &format!("= 1, {waiting} waiting, {let_go} let go"),
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/sync/auth/switch.yaml, `InPlace`, `Ends`: an identity the deployment accepts in the
/// store's partition while a write of a held page's field waits unlanded.
pub fn identified(dir: &Path) -> Result<(usize, usize, usize, usize), String> {
    let setup = Setup {
        answers: Answers::Withheld,
        pushes: Pushes::Merged,
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "identified", setup, &["notes:get"])?;
    let logged = played.log.len();
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.call(20, Command::Authenticate { provider: None });
    played.drain()?;
    played.accepted("")?;
    played.release()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((
        waiting,
        played.pushed,
        played.log.len() - logged,
        played.followed(),
    ))
}

/// docs/spec/sync/auth/switch.yaml, `Ends`: an identity read moves the store while a held page's
/// write waits.
pub fn identified_away(dir: &Path) -> Result<(usize, Ended, usize, u64), String> {
    let setup = Setup {
        answers: Answers::Withheld,
        pushes: Pushes::Merged,
        pages: 1,
        ..Setup::default()
    };
    let (store, mut entropy) = fresh(dir, "identified-away", setup)?;
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    let opened = played.opened;
    played.call(20, Command::Authenticate { provider: None });
    played.drain()?;
    played.accepted(MOVED)?;
    let (opened, ended) = (played.opened - opened, played.ended.clone());
    let (pushed, queued) = replaced(played, &reader, &mut entropy, setup)?;
    Ok((opened, ended, pushed, queued))
}

/// The records pushed once a session replaced `played`, and those the left partition queues.
pub fn replaced(
    played: Played,
    reader: &Arc<EmbeddedStore>,
    entropy: &mut value::Entropy,
    setup: Setup,
) -> Result<(usize, u64), String> {
    let mut next = Played::restarted(played, reader, entropy, setup, false)?;
    next.drain()?;
    let failed = |error: storage::StorageError| error.to_string();
    reader
        .identity()
        .write("unauthenticated", None, None)
        .map_err(failed)?;
    let queued = reader.remote().pending().queued().map_err(failed)?.count;
    Ok((next.pushed, u64::try_from(queued).unwrap_or(u64::MAX)))
}

pub fn identified_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, pushed, fielded, followed) = identified(dir)?;
    let pass = waiting == 0 && pushed == 1 && fielded == 1 && followed == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "identified: authenticated in place in the partition, a write of a held page waiting",
            "field rows pushed",
            (1, 1),
            (fielded, fielded),
            &format!("= 1, {pushed} pushed, {waiting} waiting, {followed} watches following"),
            pass
        )
    );
    let (opened, ended, pushed, queued) = identified_away(dir)?;
    let closed = matches!(ended, Some(Ok(())));
    let held = opened == 0 && closed && pushed == 0 && queued == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "identified: moved to another partition, a write waiting, the session ends and restarts",
            "records pushed",
            (1, 1),
            (pushed, pushed),
            &format!(
                "= 0, {opened} opened again, ended closed {closed}, 1 restart, {queued} queued in the left (= 1)"
            ),
            held
        )
    );
    Ok(pass & held)
}
