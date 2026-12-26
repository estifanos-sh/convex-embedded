//! What the core's harness spells as the deployment's wire does.

/// The partition a deployment's signed-out identity answer names, which the gates' stores open in.
pub(super) const SIGNED_OUT: &str = "unauthenticated";

/// The request a query set's `add` carries: an `embedded:pull`'s, or a page read's with its query
/// and arguments beside it as the pull carried them (docs/spec/sync/pages.yaml, Transport).
#[must_use]
pub(super) fn request(add: &serde_json::Value) -> serde_json::Value {
    let args = &add["args"][0];
    let Some(query) = add["udfPath"]
        .as_str()
        .and_then(|path| path.strip_prefix("_embedded/read/"))
    else {
        return args["request"].clone();
    };
    let mut request = args["embeddedRead"].clone();
    let named = if request["kind"] == "open" {
        "functionName"
    } else {
        "query"
    };
    request[named] = query.into();
    request["args"] = args["args"].clone();
    request
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` in base64, as Convex's JSON spells bytes (`{"$bytes": ...}`) and timestamps.
pub(super) fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().enumerate().fold(0_u32, |word, (at, byte)| {
            word | u32::from(*byte) << (16 - 8 * at)
        });
        for at in 0..=chunk.len() {
            out.push(char::from(DIGITS[(word >> (18 - 6 * at) & 63) as usize]));
        }
        for _ in chunk.len() + 1..4 {
            out.push('=');
        }
    }
    out
}
