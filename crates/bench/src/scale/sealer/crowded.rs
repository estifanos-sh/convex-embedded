//! The `sealer` row's audience bound: an `Add` that would take an audience past the most members
//! one re-key carries is never signed, and one a member short of it is (docs/spec/sync/keys.yaml,
//! Bounded).

use value::Limits;

use super::attacks::vault;
use super::{Account, TABLE, copied, fail};
use kernel::Sealing;

/// The appends a device signed to add a user to an audience that held `members` members.
fn appended(seed: [u8; 32], members: usize) -> Result<usize, String> {
    let mut vault = vault(seed, "crowded", members.saturating_sub(1))?;
    let extra = Account::new(&mut vault.entropy, "extra").map_err(fail)?;
    let mut held = copied(&vault.held);
    extra
        .held(&mut vault.entropy, false, &mut held)
        .map_err(fail)?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", held)?;
    device.add(
        (TABLE, "crowded"),
        "extra",
        extra.root().map_err(fail)?,
        false,
    )?;
    Ok(device.appends().len())
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let bound = Limits::AUDIENCE_MEMBERS;
    let (short, full) = (appended([61; 32], bound - 1)?, appended([62; 32], bound)?);
    let pass = short == 1 && full == 0;
    lines.push(super::super::gate(
        "sealer: an Add to an audience at the bound",
        "signed",
        "signed",
        (
            u64::try_from(bound - 1).unwrap_or(u64::MAX),
            u64::try_from(bound).unwrap_or(u64::MAX),
        ),
        (short, full),
        "n = 1 one member short of the bound, m = 0 at it: the device refuses before it signs",
        pass,
    ));
    Ok(pass)
}
