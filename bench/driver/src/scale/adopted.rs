//! `adopted`: docs/spec/sync/pages.yaml, Echo, each window at `n` and `10n` held pages.

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input};
use storage::{RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, StoreSchema};
use value::{Object, Value};

use super::driver::{Body, Deployment, entered, inserting, prepare, report, store};

const HOSTED: usize = 900_003;

#[derive(Clone, Copy)]
enum Window {
    Crashed,
    Closed,
    Deleted,
    Followed,
}

fn born(hosted: &str) -> String {
    format!(r#"{{"table":"notes","rowId":"{hosted}","fields":{{"body":"x"}}}}"#)
}

/// The followed field is rich: a held text field is followed by no field log
/// (docs/spec/fields/merge.yaml, Unlogged).
const RICH: &str = r#"{"text":"x","marks":[]}"#;

fn followed(hosted: &str) -> String {
    format!(
        r#"{{"table":"notes","rowId":"{hosted}","fields":{{"body":{RICH}}},"caps":[{{"field":"body","cap":"00112233445566778899aabbccddeeff","upTo":0}}]}}"#
    )
}

fn answer(hosted: &str, body: &str) -> String {
    format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[[{{"table":"notes","rowId":"{hosted}","fields":{{"body":{body}}}}}]],"effects":{{"inserts":[["{hosted}"]],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    )
}

fn removed(hosted: &str) -> String {
    format!(
        r#"{{"outcome":"none","readyThrough":1,"rows":[[{{"table":"notes","rowId":"{hosted}"}}]],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    )
}

fn delete(store: &storage::EmbeddedStore, id: &str) -> Result<(), storage::StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "deleted".to_owned(),
            function: "notes:remove".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
        }),
    })?;
    store.run().write(
        &RunWrite::Delete {
            table: "notes".to_owned(),
            id: id.to_owned(),
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        },
        &[],
    )?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn pushed(deployment: &mut Deployment) -> Result<(), String> {
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push".to_owned());
    }
    Ok(())
}

fn rows(deployment: &Deployment, n: usize) -> Result<i64, String> {
    let held = deployment
        .store
        .doc()
        .count()
        .read("notes")
        .map_err(|error| error.to_string())?;
    Ok(held - i64::try_from(n).unwrap_or(i64::MAX))
}

fn learned(deployment: &Deployment, hosted: &str) -> Result<i64, String> {
    let id = value::RowId::decode(hosted).ok_or("the hosted id does not decode")?;
    let mapping = deployment
        .store
        .id()
        .mapping("notes", id)
        .map_err(|error| error.to_string())?;
    Ok(i64::from(mapping.is_some()))
}

/// The schema, page body and inserted body of `window`: rich where a field is followed.
fn bodies(window: Window) -> (Body, StoreSchema, &'static str, Value) {
    if matches!(window, Window::Followed) {
        (
            Body::Rich,
            crate::fixture::device::rich(),
            RICH,
            super::fold::rich("x"),
        )
    } else {
        (
            Body::Text,
            crate::fixture::device::schema(),
            r#""x""#,
            Value::String("x".to_owned()),
        )
    }
}

fn adopted(dir: &Path, window: Window, n: usize) -> Result<[i64; 3], String> {
    let name = match window {
        Window::Crashed => format!("adopted-crashed-{n}"),
        Window::Closed => format!("adopted-closed-{n}"),
        Window::Deleted => format!("adopted-deleted-{n}"),
        Window::Followed => format!("adopted-followed-{n}"),
    };
    let (kind, schema, body, written) = bodies(window);
    let (store, mut entropy) = store(dir, &name)?;
    prepare(&store, &schema).map_err(|error| error.to_string())?;
    let mut deployment = entered(Arc::clone(&store), value::Entropy::new(entropy.read()), n)?;
    deployment.body = kind;
    deployment.drain()?;
    deployment.moved()?;
    inserting(&store, "pushed", None, written).map_err(|error| error.to_string())?;
    let minted = crate::fixture::minted("notes", 0);
    if matches!(window, Window::Deleted) {
        delete(&store, &minted).map_err(|error| error.to_string())?;
    }
    pushed(&mut deployment)?;
    let hosted = super::store::convex_id(HOSTED);
    let row = if matches!(window, Window::Followed) {
        followed(&hosted)
    } else {
        born(&hosted)
    };
    let name = storage::reference("notes", &hosted, crate::fixture::device::FIELD);
    let landed = match window {
        Window::Crashed => {
            let (store, pages) = deployment.close();
            let held = store.remote().held().list().map_err(|e| e.to_string())?;
            let first = value::Value::Object(value::Object::from([(
                "n".to_owned(),
                value::Value::Float64(0.0),
            )]));
            let page = held
                .iter()
                .find(|page| page.args == first)
                .ok_or("the store holds no first page")?;
            store
                .remote()
                .page()
                .attempt()
                .write(&page.subscription, &"f".repeat(64))
                .map_err(|error| error.to_string())?;
            deployment = entered(store, value::Entropy::new(entropy.read()), n)?.holding(pages);
            deployment.mints.insert(minted, hosted.clone());
            deployment.born = Some((format!(r#"{{"table":"notes","rowId":"{hosted}"}}"#), row));
            deployment.drain()?;
            if deployment.opens == 0 {
                return Err("the reopened store opened no page".to_owned());
            }
            let landed = [learned(&deployment, &hosted)?, rows(&deployment, n)?];
            pushed(&mut deployment)?;
            landed
        }
        Window::Closed | Window::Deleted | Window::Followed => {
            if matches!(window, Window::Closed | Window::Followed) {
                deployment.pushes.clear();
                deployment.reconnect()?;
                if deployment.pushes.is_empty() {
                    return Err("the record did not go again".to_owned());
                }
            }
            deployment.mints.insert(minted, hosted.clone());
            let query = deployment.watch("pg0").ok_or("no watch of the page")?;
            let changed =
                format!(r#"{{"pageId":"pg0","removed":[],"changes":[[{row}]],"files":[]}}"#);
            deployment.transition(deployment.version.0, &[(query, changed)]);
            deployment.drain()?;
            if matches!(window, Window::Followed) {
                let refused = deployment
                    .feeds
                    .iter()
                    .filter(|field| **field != name)
                    .count();
                let opened = deployment.feeds.len();
                deployment.feeds.clear();
                deployment.commit(&answer(&hosted, body));
                deployment.drain()?;
                let after = deployment
                    .feeds
                    .iter()
                    .filter(|field| **field != name)
                    .count();
                return Ok(
                    [opened, refused, after].map(|count| i64::try_from(count).unwrap_or(i64::MAX))
                );
            }
            [learned(&deployment, &hosted)?, rows(&deployment, n)?]
        }
    };
    let answers = match window {
        Window::Deleted => format!("{},{}", answer(&hosted, body), removed(&hosted)),
        Window::Crashed | Window::Closed | Window::Followed => answer(&hosted, body),
    };
    deployment.commit(&answers);
    deployment.drain()?;
    Ok([landed[0], landed[1], rows(&deployment, n)?])
}

/// docs/spec/sync/pages.yaml, Echo, and docs/spec/sync/peers.yaml, Placed: another member's
/// insert placed here, its author listed (docs/spec/sync/peers.yaml, Bounded), then, past the
/// link's `hello` (docs/spec/sync/peers.yaml, Link), `k` verdicts from it naming its row under a
/// forged hosted id: no verdict files a pair; the driver's one resolve names the row once, and the
/// deployment's answer files the true pair. `[resolves, rows named, request bytes, forged filed,
/// true filed]`.
fn peered(dir: &Path, k: u64) -> Result<[i64; 5], String> {
    use remote::link::wire::{Message, Verdict};
    let (store, mut entropy) = store(dir, &format!("adopted-peered-{k}"))?;
    prepare(&store, &crate::fixture::device::schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(Arc::clone(&store), value::Entropy::new(entropy.read()), 1)?;
    deployment.drain()?;
    deployment.moved()?;
    store.session().open(0).map_err(|error| error.to_string())?;
    let minted = crate::fixture::minted("notes", 7);
    let mut body = Object::new();
    body.insert("body", Value::String("x".to_owned()));
    let frame = storage::push::Frame {
        author: 1,
        draw: 0,
        counter: 1,
        push: 0,
        stamp: 1,
        needs: Vec::new(),
        inserts: vec![storage::push::Insert {
            table: "notes".to_owned(),
            local_id: minted.clone(),
        }],
        fields: Vec::new(),
        held: Vec::new(),
        writer: None,
        succeeds: None,
        images: vec![storage::push::Image::Value {
            table: "notes".to_owned(),
            row_id: minted.clone(),
            value: Value::Object(body),
            collaborative: Vec::new(),
            creation_time: 1.0,
        }],
        unset: Vec::new(),
    };
    store
        .session()
        .place(&[frame], &[], &[])
        .map_err(|error| error.to_string())?;
    let (hosted, forged) = (
        super::store::convex_id(HOSTED),
        super::store::convex_id(HOSTED + 1),
    );
    deployment.mints.insert(minted.clone(), hosted.clone());
    let seed = seal::Seed::take(vec![1; 32]).ok_or("a seed")?;
    let mut links =
        remote::link::Links::open(&store, 0, seed, true).map_err(|error| error.to_string())?;
    let author = seal::Seed::take(vec![2; 32]).ok_or("a seed")?.key();
    links.listed(std::collections::BTreeMap::from([(1, author)]));
    links
        .opened(&store, 9, [9; 32])
        .map_err(|error| error.to_string())?;
    let hello = Message::Hello {
        vector: Vec::new(),
        tips: Vec::new(),
    }
    .encode();
    links
        .received(&store, 9, &hello)
        .map_err(|error| error.to_string())?;
    links.effects().for_each(drop);
    let verdict = Message::Verdict(Verdict {
        author: 1,
        counter: storage::Turn::new(0, 1),
        rejected: false,
        inserts: vec![("notes".to_owned(), minted, forged.clone())],
        proof: None,
    })
    .encode();
    for _ in 0..k {
        links
            .received(&store, 9, &verdict)
            .map_err(|error| error.to_string())?;
        for effect in links.effects() {
            if let remote::link::Effect::Resolve { inserts } = effect {
                deployment.resolve(inserts);
            }
        }
    }
    let filed = |id: &str| -> Result<i64, String> {
        let id = value::RowId::decode(id).ok_or("the hosted id does not decode")?;
        Ok(i64::from(
            store
                .id()
                .mapping("notes", id)
                .map_err(|error| error.to_string())?
                .is_some(),
        ))
    };
    let forged_before = filed(&forged)?;
    deployment.drain()?;
    let (resolves, named) = deployment.resolves();
    let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    Ok([
        count(resolves),
        count(named),
        i64::try_from(deployment.resolved).unwrap_or(i64::MAX),
        forged_before + filed(&forged)?,
        filed(&hosted)?,
    ])
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 1;
    let mut held = true;
    let (at, at_m) = (peered(dir, 100)?, peered(dir, 1000)?);
    for (step, unit, index, bound) in [
        ("resolves sent", "resolves", 0, 1),
        ("rows they named", "rows", 1, 1),
        ("forged pairs filed", "pairs", 3, 0),
        ("true pairs filed by the answer", "pairs", 4, 1),
    ] {
        held &= report(
            &format!("adopted: peered verdicts: {step}"),
            unit,
            100,
            at[index],
            at_m[index],
            &format!("= {bound}"),
            at[index] == bound && at_m[index] == bound,
        );
    }
    held &= report(
        "adopted: peered verdicts: resolve request bytes",
        "bytes",
        100,
        at[2],
        at_m[2],
        "equal",
        at[2] == at_m[2] && at[2] > 0,
    );
    for (window, label, shown) in [
        (Window::Crashed, "crashed after handing, replay fenced", 1),
        (Window::Closed, "socket closed before the answer", 1),
        (Window::Deleted, "a queued delete behind the insert", 0),
    ] {
        let at = adopted(dir, window, n)?;
        let at_m = adopted(dir, window, 10 * n)?;
        for (step, unit, index, bound) in [
            (
                "the page past the commit landed first",
                "pages landed",
                0,
                1,
            ),
            ("then", "rows a record", 1, shown),
            ("the records settled", "rows a record", 2, shown),
        ] {
            held &= report(
                &format!("adopted: {label}: {step}"),
                unit,
                n,
                at[index],
                at_m[index],
                &format!("= {bound}"),
                at[index] == bound && at_m[index] == bound,
            );
        }
    }
    let at = adopted(dir, Window::Followed, n)?;
    let at_m = adopted(dir, Window::Followed, 10 * n)?;
    for (step, index, bound, pass) in [
        (
            "feed reads of the row filed under its minted id",
            0,
            ">= 1",
            at[0] >= 1 && at_m[0] >= 1,
        ),
        (
            "of them naming another field than its hosted id's",
            1,
            "= 0",
            at[1] == 0 && at_m[1] == 0,
        ),
        (
            "feed reads naming another field once settled",
            2,
            "= 0",
            at[2] == 0 && at_m[2] == 0,
        ),
    ] {
        held &= report(
            &format!("adopted: followed before settlement: {step}"),
            "feed reads",
            n,
            at[index],
            at_m[index],
            bound,
            pass,
        );
    }
    Ok(held)
}
