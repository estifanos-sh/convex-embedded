//! `owned <pack> [dir]`: W5, `n` and `10n` hosted watches each first opened while connected over a
//! store holding the device's own unsettled insert into the range it reads and none of the
//! deployment's rows of it, as a device's store holds once its applied rows were released
//! (docs/spec/sync/pages.yaml, Applied): the values each is handed before the deployment's page
//! lands, the store's part of the rows standing in for that copy (docs/spec/queries/watches.yaml,
//! `OwnWrites`, `Call`; Principle 4).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, Played, handed, request, watch_args};

/// The watches handed a value before the deployment's page lands. Errs unless the deployment's
/// answer reaches every watch once its page lands.
fn owned(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::opened(pack, &dir.join(format!("owned-{n}")), true, &|_| Ok(()))?;
    let mut played = Played {
        socket: 0,
        version: 0,
        rows: 4,
        covered: false,
        opens: 0,
    };
    played.answer(&mut driven)?;
    let mut seed = Object::new();
    seed.insert("run", Value::String("r".to_owned()));
    seed.insert("count", Value::Float64(1.0));
    seed.insert("bytes", Value::Float64(4.0));
    seed.insert("from", Value::Float64(4.0));
    driven.call(CallKind::Mutation, "watch:seed", &Value::Object(seed))?;
    driven.published = Some(Vec::new());
    driven.drive(
        (1..=n)
            .map(|watch| CoreInput::Watch {
                watch,
                provider: 0,
                request: request(
                    CallKind::Query,
                    "watch:window",
                    &watch_args("r", &[("lo", 0.0), ("hi", f64::from(4 + watch))]),
                ),
                hosted: true,
            })
            .collect(),
    )?;
    let stand_ins = (1..=n)
        .filter(|watch| handed(&driven, *watch).iter().any(|value| *value))
        .count();
    driven.published = Some(Vec::new());
    played.answer(&mut driven)?;
    if let Some(watch) = (1..=n).find(|watch| !handed(&driven, *watch).iter().any(|value| *value)) {
        return Err(format!(
            "the deployment's answer never reached watch {watch} once its page landed"
        ));
    }
    Ok(u64::try_from(stand_ins).unwrap_or(u64::MAX))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale owned <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("owned-scale"),
        std::path::PathBuf::from,
    );
    let n = 10;
    let measured = (|| -> Result<bool, String> {
        Ok(super::none(
            "W5",
            "watch own stand-ins",
            "watches first opened over the device's own write handed the store's answer before the deployment's copy lands",
            u64::from(n),
            owned(pack, &dir, n)?,
            owned(pack, &dir, 10 * n)?,
        ))
    })();
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("owned: {error}");
            ExitCode::FAILURE
        }
    }
}
