//! The `sealer` row's unrootable account: keys whose principal is past a signed entry's bound
//! answer an approval entered on them with that refusal, typed, never loading
//! (docs/spec/sync/keys.yaml, Unlocked, Rooted, Approved).

use std::path::Path;

use seal::{Device, Request};
use storage::KeyringsHeld;

use super::{blank, fail};
use crate::scale::scratch;
use kernel::Sealing;

/// docs/spec/sync/keys.yaml, Rooted: twice a signed entry's 512 bytes.
const PRINCIPAL: usize = 1024;

/// Whether an approval entered on keys whose principal no root entry holds was answered anything
/// but `EMBEDDED_INADMISSIBLE` `limitExceeded`.
fn approved(dir: &Path) -> Result<u64, String> {
    let store = blank(dir, "scale-sealer-unrootable").map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&[91; 32], &"u".repeat(PRINCIPAL), KeyringsHeld::default())?;
    device.found(&[]);
    device.turn(&store)?;
    let asking = Device::new(&[92; 32]).map_err(fail)?;
    let request = Request::new(&asking, &[93; 32]).map_err(fail)?.text();
    let answer = device.unlock(&request);
    Ok(u64::from(!answer.as_ref().is_err_and(|error| {
        error.starts_with("EMBEDDED_INADMISSIBLE limitExceeded")
    })))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = scratch(None, "unrootable");
    let waited = approved(&dir)?;
    lines.push(super::super::gate(
        "sealer: an approval on keys no root entry holds",
        "unrefused",
        "approvals",
        (1, 1),
        (waited, waited),
        "= 0",
        waited == 0,
    ));
    Ok(waited == 0)
}
