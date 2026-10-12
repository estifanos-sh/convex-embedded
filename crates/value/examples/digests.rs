//! Prints every registered domain's digest over the fixed parts `tool contract` derives the
//! fixtures from (`tools/src/tool/contract/digests.py`), a line each: its name and its hex.
use value::{Domain, Hasher, Hex, Keyed, Local};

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
    for (name, domain) in Local::ALL {
        println!("{name} {:016x}", domain.fixed(&fixed));
    }
}
