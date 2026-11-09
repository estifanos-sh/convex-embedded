//! `adopted`: a row a record inserted reaching the device in a page before the record's answer
//! (docs/spec/sync/pages.yaml, Echo): the device holds one row a record, the one it minted, never
//! the deployment's beside it. Each window is forced with `n` and `10n` held pages:
//!
//! - `crashed`: the store ended after handing the call, and a page write it lost fences replay,
//!   so the reopened store's page lands while no record can go; then the record goes and settles.
//! - `closed`: the socket closed before the call's answer; a page read past the commit lands on
//!   the next socket while the record goes again; then it settles.

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input};

use super::driver::{entered, prepare, queue, report, store, Deployment};
use crate::fixture::device::schema;

const HOSTED: usize = 900_003;

#[derive(Clone, Copy)]
enum Window {
    Crashed,
    Closed,
}

fn born(hosted: &str, minted: &str) -> String {
    format!(
        r#"{{"table":"notes","rowId":"{hosted}","fields":{{"body":"x"}},"lineage":"{minted}"}}"#
    )
}

fn answer(hosted: &str) -> String {
    format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[{{"op":"put","table":"notes","rowId":"{hosted}","fields":{{"body":"x"}},"plainHash":"h"}}],"effects":{{"inserts":[{{"ordinal":0,"table":"notes","id":"{hosted}"}}],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    )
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

fn adopted(dir: &Path, window: Window, n: usize) -> Result<[i64; 3], String> {
    let name = match window {
        Window::Crashed => format!("adopted-crashed-{n}"),
        Window::Closed => format!("adopted-closed-{n}"),
    };
    let (store, mut entropy) = store(dir, &name)?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(Arc::clone(&store), value::Entropy::new(entropy.read()), n)?;
    deployment.drain()?;
    queue(&store, "pushed", None).map_err(|error| error.to_string())?;
    pushed(&mut deployment)?;
    let hosted = super::store::convex_id(HOSTED);
    let row = born(&hosted, &crate::fixture::minted("notes", 0));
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
            deployment.born = Some((format!(r#"{{"table":"notes","rowId":"{hosted}"}}"#), row));
            deployment.drain()?;
            if deployment.opens == 0 {
                return Err("the reopened store opened no page".to_owned());
            }
            let landed = [learned(&deployment, &hosted)?, rows(&deployment, n)?];
            pushed(&mut deployment)?;
            landed
        }
        Window::Closed => {
            deployment.pushes.clear();
            deployment.reconnect()?;
            if deployment.pushes.is_empty() {
                return Err("the record did not go again".to_owned());
            }
            let query = deployment.watch("pg0").ok_or("no watch of the page")?;
            let changed =
                format!(r#"{{"pageId":"pg0","removed":[],"changes":[{row}],"files":[]}}"#);
            deployment.transition(deployment.version.0, &[(query, changed)]);
            deployment.drain()?;
            [learned(&deployment, &hosted)?, rows(&deployment, n)?]
        }
    };
    deployment.commit(&answer(&hosted));
    deployment.drain()?;
    Ok([landed[0], landed[1], rows(&deployment, n)?])
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 1;
    let mut held = true;
    for (window, label) in [
        (Window::Crashed, "crashed after handing, replay fenced"),
        (Window::Closed, "socket closed before the answer"),
    ] {
        let at = adopted(dir, window, n)?;
        let at_m = adopted(dir, window, 10 * n)?;
        for (step, unit, index) in [
            ("the page past the commit landed first", "pages landed", 0),
            ("then", "rows a record", 1),
            ("the record settled", "rows a record", 2),
        ] {
            held &= report(
                &format!("adopted: {label}: {step}"),
                unit,
                n,
                at[index],
                at_m[index],
                "= 1",
                at[index] == 1 && at_m[index] == 1,
            );
        }
    }
    Ok(held)
}
