//! docs/spec/storage/layout.md, Documents

const ID_DIGITS: usize = 32;
const DIGITS: &[u8; 16] = b"0123456789abcdef";

pub(super) enum Placed {
    Id(u128),
    After(u128),
}

impl Placed {
    pub(super) fn below(table: &str, rest: &[u8]) -> Option<Self> {
        let held = (rest.iter().take(ID_DIGITS))
            .take_while(|byte| DIGITS.contains(byte))
            .count();
        let value = (std::str::from_utf8(&rest[..held]).ok())
            .and_then(|digits| u128::from_str_radix(digits, 16).ok())
            .unwrap_or(0);
        if held == ID_DIGITS {
            let id = value::Minted {
                table,
                bits: value.to_be_bytes(),
            };
            return match rest[ID_DIGITS..].cmp(&id.check_digits()) {
                std::cmp::Ordering::Equal => Some(Self::Id(value)),
                std::cmp::Ordering::Greater => Some(Self::After(value)),
                std::cmp::Ordering::Less => value.checked_sub(1).map(Self::After),
            };
        }
        // docs/spec/storage/layout.md, Documents
        let free = 4 * (ID_DIGITS - held);
        let low = value
            .checked_shl(u32::try_from(free).unwrap_or(u32::MAX))
            .unwrap_or(0);
        let fill = |bits: usize| {
            u128::MAX
                .checked_shr(u32::try_from(128 - bits).unwrap_or(u32::MAX))
                .unwrap_or(0)
        };
        let under = rest.get(held).and_then(|&byte| {
            (0u128..)
                .zip(DIGITS)
                .take_while(|&(_, &digit)| digit < byte)
                .last()
        });
        under
            .map_or_else(
                || low.checked_sub(1),
                |(digit, _)| Some(low | digit << (free - 4) | fill(free - 4)),
            )
            .map(Self::After)
    }
}
