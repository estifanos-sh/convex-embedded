//! The few DER structures the natives write, encoded as OpenSSL encodes them: the key
//! documents Convex's exports answer are byte for byte these.

/// A tag-length-value of `content`, its length in DER's shortest form.
pub(super) fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 4);
    out.push(tag);
    let length = content.len();
    if length < 0x80 {
        out.push(length.to_be_bytes()[size_of::<usize>() - 1]);
    } else {
        let bytes = length.to_be_bytes();
        let skip = bytes.iter().take_while(|&&byte| byte == 0).count();
        let count = bytes.len() - skip;
        out.push(0x80 | count.to_be_bytes()[size_of::<usize>() - 1]);
        out.extend_from_slice(&bytes[skip..]);
    }
    out.extend_from_slice(content);
    out
}

pub(super) fn sequence(parts: &[&[u8]]) -> Vec<u8> {
    tlv(0x30, &parts.concat())
}

pub(super) fn octets(content: &[u8]) -> Vec<u8> {
    tlv(0x04, content)
}

/// A BIT STRING of whole bytes.
pub(super) fn bits(content: &[u8]) -> Vec<u8> {
    tlv(0x03, &[&[0u8][..], content].concat())
}

/// An OBJECT IDENTIFIER of its encoded arcs.
pub(super) fn oid(arcs: &[u8]) -> Vec<u8> {
    tlv(0x06, arcs)
}

/// `INTEGER 0`, a `PrivateKeyInfo`'s version.
pub(super) const VERSION: &[u8] = &[0x02, 0x01, 0x00];
