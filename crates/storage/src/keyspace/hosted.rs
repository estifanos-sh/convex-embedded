//! A deployment's document id (convex-backend `crates/value/src/id_v6.rs`): base32 text of its
//! table number's varint, its sixteen-byte internal id and their Fletcher-16 checksum. The store
//! keeps it as its number and its sixteen bytes, and spells the text again for whatever reads it:
//! the checksum and the base32 are the text's, which only the Convex edge carries.

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// The first byte of a packed column ([`Hosted::column`]): text as itself, a hosted id, or a
/// digest in lowercase hex as its thirty-two bytes.
const TEXT: u8 = 0;
const HOSTED: u8 = 1;
const DIGEST: u8 = 2;

/// The bytes of a packed id and its checksum at most: a `u32`'s varint, sixteen bytes and two.
const CHECKED: usize = 5 + 16 + 2;

/// The digits an id spells at most, five bits a digit.
const SPELLED: usize = (CHECKED * 8).div_ceil(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hosted {
    pub(crate) table: u32,
    pub(crate) internal: [u8; 16],
}

impl Hosted {
    /// The id `text` spells in its one canonical spelling, or `None` for any other text.
    pub(crate) fn decode(text: &str) -> Option<Self> {
        if !(28..=40).contains(&text.len()) {
            return None;
        }
        let mut bytes = [0u8; 25];
        let (mut len, mut held, mut bits) = (0, 0u32, 0u32);
        for &char in text.as_bytes() {
            let digit = Self::digit(char)?;
            held = (held << 5 | u32::from(digit)) & 0xFFF;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                *bytes.get_mut(len)? = u8::try_from((held >> bits) & 0xFF).ok()?;
                len += 1;
            }
        }
        let hosted = Self::unpacked(bytes.get(..len.checked_sub(2)?)?)?;
        let (spelled, len) = hosted.spelled();
        (&spelled[..len] == text.as_bytes()).then_some(hosted)
    }

    /// The id [`Self::pack`] wrote: its table number's varint and its sixteen bytes, whole.
    pub(crate) fn unpacked(bytes: &[u8]) -> Option<Self> {
        let (mut table, mut at) = (0u32, 0);
        loop {
            let byte = *bytes.get(at)?;
            table |= u32::from(byte & 0x7F).checked_shl(7 * u32::try_from(at).ok()?)?;
            at += 1;
            if byte & 0x80 == 0 {
                break;
            }
        }
        let internal = *bytes.get(at..)?.as_array()?;
        (table != 0).then_some(Self { table, internal })
    }

    /// Its table number's varint and its sixteen bytes, with room left for their checksum, and
    /// how many of the bytes they take.
    fn packed(&self) -> ([u8; CHECKED], usize) {
        let mut bytes = [0; CHECKED];
        let mut table = self.table;
        let mut len = 0;
        loop {
            let low = u8::try_from(table & 0x7F).unwrap_or(0);
            table >>= 7;
            bytes[len] = if table == 0 { low } else { low | 0x80 };
            len += 1;
            if table == 0 {
                break;
            }
        }
        bytes[len..len + 16].copy_from_slice(&self.internal);
        (bytes, len + 16)
    }

    /// The digits base32 character `char` stands for.
    const fn digit(char: u8) -> Option<u8> {
        match char {
            b'0'..=b'9' => Some(char - b'0'),
            b'a'..=b'h' => Some(char - b'a' + 10),
            b'j' | b'k' => Some(char - b'j' + 18),
            b'm' | b'n' => Some(char - b'm' + 20),
            b'p'..=b't' => Some(char - b'p' + 22),
            b'v'..=b'z' => Some(char - b'v' + 27),
            _ => None,
        }
    }

    /// `text` as a packed column holds it: a hosted id as its table number and sixteen bytes
    /// behind [`HOSTED`], a digest in lowercase hex as its bytes behind [`DIGEST`], any other
    /// text as itself behind [`TEXT`].
    pub(crate) fn column(text: &str) -> Vec<u8> {
        if let Some((bytes, len)) = Self::fixed(text) {
            return bytes[..len].to_vec();
        }
        let mut bytes = Vec::with_capacity(1 + text.len());
        bytes.push(TEXT);
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    /// [`Self::column`] of a hosted id or a digest, which fits a fixed buffer, and how many of
    /// its bytes it takes; `None` for other text.
    pub(crate) fn fixed(text: &str) -> Option<([u8; 33], usize)> {
        let mut bytes = [0; 33];
        if let Some(hosted) = Self::decode(text) {
            let (packed, len) = hosted.packed();
            bytes[0] = HOSTED;
            bytes[1..=len].copy_from_slice(&packed[..len]);
            return Some((bytes, len + 1));
        }
        let digest = value::Hex::array::<32>(text)?;
        bytes[0] = DIGEST;
        bytes[1..].copy_from_slice(&digest);
        Some((bytes, 33))
    }

    /// The text a [`Self::column`] holds, or `None` for bytes it never wrote.
    pub(crate) fn uncolumn(bytes: &[u8]) -> Option<String> {
        match bytes.split_first()? {
            (&HOSTED, rest) => Self::unpacked(rest).map(|hosted| hosted.text()),
            (&DIGEST, rest) => (rest.len() == 32).then(|| value::Hex::encode(rest)),
            (&TEXT, rest) => String::from_utf8(rest.to_vec()).ok(),
            _ => None,
        }
    }

    /// The text the id spells.
    pub(crate) fn text(&self) -> String {
        let mut out = String::with_capacity(SPELLED);
        self.push(&mut out);
        out
    }

    /// Appends the text the id spells to `out`.
    pub(crate) fn push(&self, out: &mut String) {
        let (text, len) = self.spelled();
        out.extend(text[..len].iter().map(|&digit| char::from(digit)));
    }

    /// The base32 digits the id spells, and how many of them there are.
    fn spelled(&self) -> ([u8; SPELLED], usize) {
        let (mut checked, mut len) = self.packed();
        let (mut low, mut high) = (0u8, 0u8);
        for byte in &checked[..len] {
            low = low.wrapping_add(*byte);
            high = high.wrapping_add(low);
        }
        checked[len] = low;
        checked[len + 1] = high;
        len += 2;
        let mut text = [0; SPELLED];
        let mut spelled = 0;
        let (mut held, mut bits) = (0u32, 0u32);
        for &byte in &checked[..len] {
            held = (held << 8 | u32::from(byte)) & 0xFFFF;
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                text[spelled] = ALPHABET[((held >> bits) & 31) as usize];
                spelled += 1;
            }
        }
        if bits > 0 {
            text[spelled] = ALPHABET[((held << (5 - bits)) & 31) as usize];
            spelled += 1;
        }
        (text, spelled)
    }
}
