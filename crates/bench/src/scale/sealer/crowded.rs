//! The `sealer` row's audience bound: an `Add` that would take an audience past the most members
//! its keyring holds is never signed and stays owed, a membership write the `Add`s a device owes
//! would take past it is refused before it writes, and one a member short of it is signed or
//! allowed (docs/spec/sync/keys.yaml, Bounded).

use std::path::Path;

use value::Limits;

use super::super::store::numbered_id;
use super::attacks::vault;
use super::{Account, TABLE, blank, copied, fail};
use kernel::Sealing;
use seal::Entropy;

/// What a device that owes one more `Add` to an audience of `members` members signed and still
/// owes.
fn owed(seed: [u8; 32], members: usize, dir: &Path) -> Result<(usize, usize), String> {
    let row = numbered_id(200, 0);
    let mut vault = vault(seed, &row, members.saturating_sub(1))?;
    let extra = Account::new(&mut vault.entropy, "extra").map_err(fail)?;
    let mut held = copied(&vault.held);
    extra
        .held(&mut vault.entropy, false, &mut held)
        .map_err(fail)?;
    let store = blank(dir, &format!("scale-sealer-crowded-{members}"))
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&vault.owner.seed, "owner", held)?;
    device.know("extra", extra.root().map_err(fail)?);
    device.owe((TABLE, &row), "extra", ("", "extra"), false);
    device.advance(&store)?;
    Ok((device.appends().len(), device.owed()))
}

/// Whether a membership write is refused for an unrooted audience that its device already owes
/// `pending` `Add`s.
fn refused(pending: usize) -> Result<bool, String> {
    let mut entropy = Entropy::new([63; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = storage::KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    for at in 0..pending {
        device.owe(
            (TABLE, &numbered_id(200, 0)),
            "member",
            ("", &numbered_id(201, at)),
            false,
        );
    }
    Ok(device.crowded((TABLE, &numbered_id(200, 0))))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let bound = Limits::AUDIENCE_MEMBERS;
    let count = |at: usize| u64::try_from(at).unwrap_or(u64::MAX);
    let (short, full) = (
        owed([61; 32], bound - 1, &dir)?,
        owed([62; 32], bound, &dir)?,
    );
    let signed = short.0 == 1 && short.1 == 0 && full.0 == 0;
    lines.push(super::super::gate(
        "sealer: an Add owed to an audience at the bound",
        "signed",
        "signed",
        (count(bound - 1), count(bound)),
        (short.0, full.0),
        "n = 1 one member short of the bound, m = 0 at it: the device signs nothing past it",
        signed,
    ));
    let kept = full.1 == 1;
    lines.push(super::super::gate(
        "sealer: an Add owed to an audience at the bound",
        "owed",
        "owed",
        (count(bound - 1), count(bound)),
        (short.1, full.1),
        "n = 0 one member short of the bound, m = 1 at it: the owe is kept, never settled unsent",
        kept,
    ));
    let (room, last) = (refused(bound - 2)?, refused(bound - 1)?);
    let pending = !room && last;
    lines.push(super::super::gate(
        "sealer: a membership write to an unrooted audience beside the Adds its device owes",
        "refused",
        "refused",
        (count(bound - 2), count(bound - 1)),
        (u64::from(room), u64::from(last)),
        "n = 0 with room for one more, m = 1 once the creator and the owed Adds fill it: refused before it writes",
        pending,
    ));
    Ok(signed && kept && pending)
}
