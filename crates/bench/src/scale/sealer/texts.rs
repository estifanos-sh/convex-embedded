//! The `sealer` row's texts: codes and fingerprints drawn at n and 10n, each read back from its
//! text and its QR payload, in another case and through Crockford's aliases, and never as the
//! other kind; and the forms the rule refuses (docs/spec/sync/keys.yaml, Texts).

use seal::{Code, Entropy, Fingerprint};
use value::Digest;

#[derive(Default)]
struct Texts {
    /// Values read back: each code from its text, its QR payload and its lowercased aliased text,
    /// and each fingerprint from its digits and its QR payload.
    read: u64,
    /// Codes whose first symbol is a letter from G to Q.
    led: u64,
    /// Values read as the other kind, and refused forms read at all.
    taken: u64,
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
        for form in [text.clone(), code.qr(), aliased(&text)] {
            counted.read +=
                u64::from(Code::decode(&form).is_some_and(|read| read.bytes() == code.bytes()));
            counted.taken += u64::from(Fingerprint::decode(&form).is_some());
        }
        counted.led += u64::from(
            text.chars()
                .next()
                .is_some_and(|first| ('G'..='Q').contains(&first)),
        );
        let mut lead = text;
        lead.replace_range(..1, "0");
        counted.taken += u64::from(Code::decode(&lead).is_some());

        let root: Digest = entropy.draw();
        let fingerprint = Fingerprint::new(&root);
        let digits = fingerprint.text();
        let qr = fingerprint.qr().unwrap_or_default();
        for form in [&digits, &qr] {
            counted.read +=
                u64::from(Fingerprint::decode(form).is_some_and(|read| read.names(&root)));
            counted.taken += u64::from(Code::decode(form).is_some());
        }
        let mut padded = qr;
        padded.pop();
        padded.push('1');
        counted.taken += u64::from(Fingerprint::decode(&padded).is_some());
    }
    counted.taken += u64::from(Fingerprint::decode(&"9".repeat(40)).is_some());
    counted
}

/// The texts' gates and counted line, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> bool {
    let (n, m) = (texts([23; 32], 10), texts([24; 32], 100));
    let held =
        n.read == 50 && m.read == 500 && n.led == 10 && m.led == 100 && n.taken + m.taken == 0;
    lines.push(super::super::gate(
        "sealer: codes and fingerprints read back from their texts",
        "read",
        "values",
        (10, 100),
        (n.read, m.read),
        "= 5n (3 forms a code, 2 a fingerprint), every code led by G to Q, none read as the other kind or from a refused form",
        held,
    ));
    let zero = Code::new([0; 16]);
    let example = Fingerprint::new(&[255; 32]);
    lines.push(format!(
        "sealer: texts: read n {} 10n {}; led by G to Q n {} 10n {}; taken n {} 10n {}; the zero code {} ({}); the all-ones root's fingerprint {}",
        n.read,
        m.read,
        n.led,
        m.led,
        n.taken,
        m.taken,
        zero.text(),
        zero.qr(),
        example.text()
    ));
    held
}
