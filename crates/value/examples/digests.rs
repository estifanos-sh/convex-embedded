//! Prints every registered domain's digest over the fixed parts `node scripts/generate.ts` derives
//! the fixtures from (`scripts/contract/digests.ts`), a line each: its name and its hex.
#![expect(clippy::print_stdout, reason = "a harness: its output is its report")]
use value::{Domain, Hasher, Hex, Keyed};

const TEXT: &[u8] = b"convex-embedded";

fn main() {
    let fixed: Vec<u8> = (0..32).collect();
    let secret: Vec<u8> = (32..64).collect();
    for (name, domain) in Domain::ALL {
        let mut hasher = Hasher::new(*domain);
        hasher.bytes(&[]).bytes(TEXT).fixed(&fixed);
        println!("{name} {}", Hex::encode(&hasher.finish()));
    }
    for (name, domain) in Keyed::ALL {
        let mut hasher = Hasher::keyed(*domain, &secret);
        hasher.bytes(&[]).bytes(TEXT).fixed(&fixed);
        println!("{name} {}", Hex::encode(&hasher.finish()));
    }
}
