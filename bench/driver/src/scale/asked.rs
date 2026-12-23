//! The `asked` group: the asks a device's write carries (docs/spec/sync/pages.yaml, Unreturned).
//! A driver holds `n` and `10n` pages, each read's latest run withholding hosted rows, as a list
//! that projects or joins its rows withholds them; one record is then pushed, inserting one row.
//! Gated: the asks that write's push carries stay at most one at both sizes, the page the row
//! lands in, for an ask the write's own push carries is a rerun of its page the write waits on
//! (docs/spec/principles.yaml, Cost).

use std::path::Path;
use std::sync::Arc;

use remote::RemoteSubscription;
use value::Value;

use super::driver::{queue, watching};

/// The query the driver of [`watching`] holds as its page `at`.
fn page(at: usize) -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: "notes:list".into(),
        pull_args: Value::Object(
            std::iter::once((
                "n".to_owned(),
                Value::Float64(f64::from(u32::try_from(at).unwrap_or(0))),
            ))
            .collect(),
        ),
        result_cache_key: format!("notes:list:{at}").into(),
        cursor: None,
        end: None,
    })
}

/// `n` held pages, each handed the digest of what its run withheld, which its watch carries, then
/// a second digest, as a later landing reruns it; then one record pushed: the asks that push
/// carried.
fn carried(dir: &Path, n: usize) -> Result<u64, String> {
    let mut deployment = watching(dir, &format!("asked-{n}"), n, None)?;
    for round in ["watched", "landed"] {
        let asked = (0..n)
            .map(|at| {
                let digest = value::Domain::PLAIN.hash(format!("{round} {at}").as_bytes());
                (page(at), digest)
            })
            .collect();
        deployment.driver.asked(value::Time::ZERO, asked);
        deployment.drain()?;
    }
    let before = deployment.requests.len();
    queue(&deployment.store, "m0", None).map_err(|error| error.to_string())?;
    super::tails::woken(&mut deployment, 7)?;
    let push = deployment.requests[before..]
        .iter()
        .find(|request| request.get("record").is_some())
        .ok_or("the record was not pushed")?;
    Ok(push["asks"]["written"]
        .as_array()
        .map_or(0, |written| written.len() as u64))
}

pub(super) fn asked(dir: &Path) -> Result<bool, String> {
    let n = 10;
    let counts = (carried(dir, n)?, carried(dir, 10 * n)?);
    let pass = counts.0 <= 1 && counts.1 <= 1;
    println!(
        "{}",
        super::gate(
            "driver",
            "asked: one record pushed while n and 10n held pages each withhold hosted rows, the record inserting one row",
            "asks its push carries",
            (n as u64, 10 * n as u64),
            counts,
            "<= 1",
            pass,
        )
    );
    Ok(pass)
}
