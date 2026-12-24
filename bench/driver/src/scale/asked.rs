//! The `asked` group: what a device's write carries of the pages it holds (docs/spec/sync/pages.yaml,
//! Unreturned). A driver holds `n` and `10n` pages; one record is then pushed. Gated: the push
//! spells the same bytes at both sizes, for a push names nothing of a held page: whatever it
//! carried of one would rerun that page's read before the transition that carries the write
//! (docs/spec/principles.yaml, Cost).

use std::path::Path;

use super::driver::{queue, watching};

/// One record pushed over `n` held pages: the bytes its push spells.
fn carried(dir: &Path, n: usize) -> Result<u64, String> {
    let mut deployment = watching(dir, &format!("asked-{n}"), n, None)?;
    let before = deployment.requests.len();
    queue(&deployment.store, "m0", None).map_err(|error| error.to_string())?;
    super::tails::woken(&mut deployment, 7)?;
    let push = deployment.requests[before..]
        .iter()
        .find(|request| request.get("records").is_some())
        .ok_or("the record was not pushed")?;
    Ok(push.to_string().len() as u64)
}

pub(super) fn asked(dir: &Path) -> Result<bool, String> {
    let n = 10;
    let counts = (carried(dir, n)?, carried(dir, 10 * n)?);
    let pass = counts.0 == counts.1;
    println!(
        "{}",
        super::gate(
            "driver",
            "asked: one record pushed while n and 10n pages are held",
            "bytes its push spells",
            (n as u64, 10 * n as u64),
            counts,
            "equal",
            pass,
        )
    );
    Ok(pass)
}
