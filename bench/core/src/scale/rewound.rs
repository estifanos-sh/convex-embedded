//! `rewound`: a nested call that inserts a row and is refused after it returns, at its seat
//! (mutations/nested.yaml, Seated) or past its answer (runtime/limits/transactions.yaml, Carried),
//! leaves the meter neither the row it inserted nor the prefix that row first reached, as a call
//! refused before it returns leaves none (docs/spec/runtime/dispatch.yaml, Foreseen); a nested call
//! that inserts the id past a full mints block and throws leaves no predicted block write
//! (docs/spec/fields/lineage.yaml, Filed).

use std::process::ExitCode;

use bench_trace::gate;

pub(super) fn run() -> ExitCode {
    let mut pass = true;
    for (name, seated) in [("its seat", true), ("its answer", false)] {
        let left = match kernel::meter_rewound(seated) {
            Ok([born, prefixes]) => (born + prefixes) as u64,
            Err(error) => {
                eprintln!("rewound: {error}");
                return ExitCode::FAILURE;
            }
        };
        let ok = left == 0;
        pass &= ok;
        println!(
            "{}",
            gate(
                "",
                &format!("inserted rows and prefixes a call refused past {name} leaves"),
                "entries",
                (1, 1),
                (left, left),
                "= 0",
                ok,
            )
        );
    }
    let stranded = match kernel::meter_thrown() {
        Ok(written) => written,
        Err(error) => {
            eprintln!("rewound: {error}");
            return ExitCode::FAILURE;
        }
    };
    for (unit, left) in ["documents", "bytes"].into_iter().zip(stranded) {
        let ok = left == 0;
        pass &= ok;
        println!(
            "{}",
            gate(
                "",
                "predicted writes a call thrown past a full block leaves",
                unit,
                (1, 1),
                (left, left),
                "= 0",
                ok,
            )
        );
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
