//! The fixed drawn set: a derandomized Hegel draw of histories over every root and nested container
//! kind, each authored through `merge::testkit::History` and written as one line of stdout, its
//! frames in authored order as hex separated by spaces. It is generated at run time and never
//! stored: `tool fuzz` seeds its targets from it, and the contract digests it as the wire format's
//! fingerprint, so a change to the bytes the encoder writes rotates the wire contract.

use std::io::Write;

use hegel::{generators as gs, tuples, Generator, TestCase};
use merge::{
    bytes::hex,
    protocol::ContainerKind,
    testkit::{Edit, History, Step},
};

fn main() {
    let cases = std::env::args()
        .nth(1)
        .and_then(|cases| cases.parse().ok())
        .unwrap_or(200);
    let out = std::sync::Mutex::new(std::io::stdout().lock());
    hegel::Hegel::new(|tc: TestCase| {
        let root = tc.draw(
            gs::sampled_from(vec![
                ContainerKind::Map,
                ContainerKind::Text,
                ContainerKind::Count,
                ContainerKind::Set,
            ])
            .print_as_debug(),
        );
        let steps: Vec<Step> = tc
            .draw(
                gs::vecs(tuples!(
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::vecs(tuples!(
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                    ))
                    .min_size(1)
                    .max_size(3),
                ))
                .min_size(1)
                .max_size(12),
            )
            .into_iter()
            .map(|(author, peer, edits)| {
                Step(
                    author,
                    peer,
                    edits
                        .into_iter()
                        .map(|(target, action, a, b, value)| Edit(target, action, a, b, value))
                        .collect(),
                )
            })
            .collect();
        let line: Vec<String> = History::new(root)
            .author(&steps)
            .into_iter()
            .flatten()
            .map(|frame| hex(&frame))
            .collect();
        let mut out = out.lock().expect("stdout");
        writeln!(out, "{}", line.join(" ")).expect("stdout");
    })
    .settings(
        hegel::Settings::new()
            .test_cases(cases)
            .derandomize(true)
            .database(None),
    )
    .run();
}
