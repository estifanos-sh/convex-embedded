//! `fresh <pack> [dir]`: a host's first open of a store nothing laid out, installed through
//! `CoreInput::Install` as the host gives it, once the pack is placed (docs/spec/storage/migration.md,
//! Install):
//!
//! - `at once`: the install is the core's first input;
//! - `after a reachability turn`: the platform's reachability reaches the core first, as Android's
//!   network callback does while the pack is still being placed, and the core idles before the
//!   install arrives.
//!
//! Each installs, its store standing bootstrapped, and a mutation of the pack runs.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::Driven;
use super::gate;

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale fresh <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("fresh-scale"),
        std::path::PathBuf::from,
    );
    let ran = cases(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("fresh: {error}");
            ExitCode::FAILURE
        }
    }
}

fn cases(pack: &str, dir: &Path) -> Result<bool, String> {
    let cases: [(&str, Vec<CoreInput<'static>>); 2] = [
        ("at once", Vec::new()),
        (
            "after a reachability turn",
            vec![CoreInput::Network { online: true }],
        ),
    ];
    let mut held = true;
    for (case, first) in cases {
        let (mut driven, root) = Driven::fresh(pack, &dir.join(case.replace(' ', "-")))?;
        if !first.is_empty() {
            driven.drive(first)?;
        }
        let refused = driven.install(root, None, Vec::new())?;
        let ran = refused.is_none()
            && driven
                .call(
                    CallKind::Mutation,
                    "notes:create",
                    &Value::Object(Object::new()),
                )?
                .is_some();
        held &= ran;
        let count = u64::from(ran);
        println!(
            "{}",
            gate(
                "fresh store",
                &format!("{case} installs and runs"),
                "installs",
                (1, 1),
                (count, count),
                "= 1",
                ran
            )
        );
        if let Some(failure) = refused {
            eprintln!("{case}: install refused: {}", failure.message);
        }
    }
    Ok(held)
}
