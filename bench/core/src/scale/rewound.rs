//! `rewound`: a nested call that inserts a row and is refused after it returns, at its seat
//! (mutations/nested.yaml, Seated) or past its answer (runtime/limits/transactions.yaml, Carried),
//! leaves the meter neither the row it inserted nor the prefix that row first reached, as a call
//! refused before it returns leaves none (docs/spec/runtime/dispatch.yaml, Foreseen).

use std::process::ExitCode;

use bench_trace::gate;

const ITEM: &str = "core rewound calls";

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
                ITEM,
                &format!("inserted rows and prefixes a call refused past {name} leaves"),
                "entries",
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
