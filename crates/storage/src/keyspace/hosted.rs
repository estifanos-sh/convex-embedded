//! docs/spec/storage/layout.md, `HostedIds`

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

pub(super) const TEXT: u8 = 0;
const HOSTED: u8 = 1;
const DIGEST: u8 = 2;

const CHECKED: usize = 5 + 16 + 2;

const SPELLED: usize = (CHECKED * 8).div_ceil(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hosted {
    pub(crate) table: u32,
    pub(crate) internal: [u8; 16],
}

impl Hosted {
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
        let (body, sum) = bytes.get(..len)?.split_at_checked(len.checked_sub(2)?)?;
        let hosted = Self::unpacked(body)?;
        let (packed, size) = hosted.packed();
        (bits < 5
            && held & ((1 << bits) - 1) == 0
            && packed.get(..size)? == body
            && Self::sum(body) == sum)
            .then_some(hosted)
    }

    fn sum(bytes: &[u8]) -> [u8; 2] {
        let (mut low, mut high) = (0u8, 0u8);
        for byte in bytes {
            low = low.wrapping_add(*byte);
            high = high.wrapping_add(low);
        }
        [low, high]
    }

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

    /// docs/spec/storage/end.md, Corrupt
    pub(crate) fn columned(bytes: &[u8]) -> Option<&[u8]> {
        let read = match bytes.split_first()? {
            (&HOSTED, rest) => Self::unpacked(rest).is_some(),
            (&DIGEST, rest) => rest.len() == 32,
            (&TEXT, rest) => std::str::from_utf8(rest).is_ok(),
            _ => false,
        };
        read.then_some(bytes)
    }

    pub(crate) fn uncolumn(bytes: &[u8]) -> Option<String> {
        match bytes.split_first()? {
            (&HOSTED, rest) => Self::unpacked(rest).map(|hosted| hosted.text()),
            (&DIGEST, rest) => (rest.len() == 32).then(|| value::Hex::encode(rest)),
            (&TEXT, rest) => String::from_utf8(rest.to_vec()).ok(),
            _ => None,
        }
    }

    pub(crate) fn text(&self) -> String {
        let mut out = String::with_capacity(SPELLED);
        self.push(&mut out);
        out
    }

    pub(crate) fn push(&self, out: &mut String) {
        let (text, len) = self.spelled();
        out.extend(text[..len].iter().map(|&digit| char::from(digit)));
    }

    fn spelled(&self) -> ([u8; SPELLED], usize) {
        let (mut checked, mut len) = self.packed();
        let sum = Self::sum(&checked[..len]);
        checked[len..len + 2].copy_from_slice(&sum);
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
