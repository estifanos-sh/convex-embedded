//! The `sealer` row's texts: codes and fingerprints drawn at n and 10n, each read back from its
//! one text, a code's also in another case and through Crockford's aliases, each also split
//! across lines, and never as the other kind; and the forms the rule refuses, a QR payload of an
//! earlier layout among them (docs/spec/sync/keys.yaml, Texts).

use seal::{Code, Entropy, Fingerprint};
use value::Digest;

#[derive(Default)]
struct Texts {
    /// Values read back: each code from its text and its lowercased aliased text, and each
    /// fingerprint from its digits.
    read: u64,
    /// Codes whose first symbol is a letter from G to Q.
    led: u64,
    /// Values read as the other kind, and refused forms read at all.
    taken: u64,
    /// Values read back from their text split across lines: a code's groups and a fingerprint's
    /// each on a line of its own, between `\r\n` and a tab.
    wrapped: u64,
}

fn wrapped(text: &str, separator: char) -> String {
    format!("\r\n{}\n\t", text.replace(separator, "\r\n"))
}

fn aliased(text: &str) -> String {
    text.to_lowercase().replace('0', "o").replace('1', "l")
}

fn texts(seed: Digest, n: usize) -> Texts {
    let mut entropy = Entropy::new(seed);
    let mut counted = Texts::default();
    for _ in 0..n {
        let code = Code::fresh(&mut entropy);
        let text = code.text();
        for form in [text.clone(), aliased(&text)] {
            counted.read +=
                u64::from(Code::decode(&form).is_some_and(|read| read.bytes() == code.bytes()));
            counted.taken += u64::from(Fingerprint::decode(&form).is_some());
        }
        counted.led += u64::from(
            text.chars()
                .next()
                .is_some_and(|first| ('G'..='Q').contains(&first)),
        );
        counted.taken += u64::from(Code::decode(&format!("EMBEDDED-CODE:{text}")).is_some());
        counted.wrapped += u64::from(
            Code::decode(&wrapped(&text, '-')).is_some_and(|read| read.bytes() == code.bytes()),
        );
        let mut lead = text;
        lead.replace_range(..1, "0");
        counted.taken += u64::from(Code::decode(&lead).is_some());

        let root: Digest = entropy.draw();
        let fingerprint = Fingerprint::new(&root);
        let digits = fingerprint.text();
        counted.read +=
            u64::from(Fingerprint::decode(&digits).is_some_and(|read| read.names(&root)));
        counted.taken += u64::from(Code::decode(&digits).is_some());
        counted.wrapped += u64::from(
            Fingerprint::decode(&wrapped(&digits, ' ')).is_some_and(|read| read.names(&root)),
        );
        counted.taken +=
            u64::from(Fingerprint::decode(&format!("EMBEDDED-FINGERPRINT:{digits}")).is_some());
    }
    counted.taken += u64::from(Fingerprint::decode(&"9".repeat(40)).is_some());
    counted
}

/// The texts' gates and counted line, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> bool {
    let (n, m) = (texts([23; 32], 10), texts([24; 32], 100));
    let held =
        n.read == 30 && m.read == 300 && n.led == 10 && m.led == 100 && n.taken + m.taken == 0;
    lines.push(super::super::gate(
        "sealer: codes and fingerprints read back from their texts",
        "read",
        "values",
        (10, 100),
        (n.read, m.read),
        "= 3n (2 forms a code, 1 a fingerprint), every code led by G to Q, none read as the other kind or from a refused form",
        held,
    ));
    let split = n.wrapped == 20 && m.wrapped == 200;
    lines.push(super::super::gate(
        "sealer: codes and fingerprints read back split across lines".to_owned(),
        "read",
        "values",
        (10, 100),
        (n.wrapped, m.wrapped),
        "= 2n: every newline, carriage return and tab a separator, as `-` and a space are",
        split,
    ));
    let zero = Code::new([0; 16]);
    let example = Fingerprint::new(&[255; 32]);
    lines.push(format!(
        "sealer: texts: read n {} 10n {}; led by G to Q n {} 10n {}; taken n {} 10n {}; the zero code {}; the all-ones root's fingerprint {}",
        n.read,
        m.read,
        n.led,
        m.led,
        n.taken,
        m.taken,
        zero.text(),
        example.text()
    ));
    held && split
}
