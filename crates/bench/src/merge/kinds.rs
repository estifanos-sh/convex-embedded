//! The schemas the fold's harnesses drive by name, and the short digest their lines print.

use sequence::Kind;
use value::Domain;

/// The schemas the harnesses drive, by name.
pub(crate) fn named(name: &str) -> Option<Kind> {
    let block = || Kind::Map(vec![("content".to_owned(), Kind::Rich)]);
    Some(match name {
        "text" => Kind::Text,
        "rich" => Kind::Rich,
        "list" => Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)]))),
        "tree" | "cycle" => Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        "map" => Kind::Map(vec![
            ("tags".to_owned(), Kind::Set),
            ("score".to_owned(), Kind::Count),
        ]),
        "set" => Kind::Set,
        "count" => Kind::Count,
        "cell" => Kind::Cell,
        "doc" => Kind::Map(vec![
            ("title".to_owned(), Kind::Rich),
            ("blocks".to_owned(), Kind::Tree(Box::new(block()))),
        ]),
        "ids" => Kind::List(Box::new(Kind::Value)),
        "optional" => Kind::Map(vec![("cell".to_owned(), Kind::Cell)]),
        _ => return None,
    })
}

/// A message's digest as a harness line prints it: the first 8 bytes of its hash, in hex.
pub(crate) fn short(bytes: &[u8]) -> String {
    let digest = Domain::FILE.hash(bytes);
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    out
}
