#[path = "container/list/list_op.rs"]
pub(crate) mod list_op;
#[path = "container/map/map_content.rs"]
pub(crate) mod map_content;
#[path = "container/tree/tree_op.rs"]
pub(crate) mod tree_op;

pub(crate) mod list {
    pub(crate) use super::list_op;
}

pub(crate) mod map {
    pub(crate) use super::map_content::MapSet;
}

pub(crate) mod tree {
    pub(crate) use super::tree_op;
}

pub(crate) mod richtext {
    use std::fmt::Debug;

    use serde::{Deserialize, Serialize};

    pub(crate) mod richtext_state {
        pub(crate) fn unicode_to_utf8_index(text: &str, unicode_index: usize) -> Option<usize> {
            text.char_indices()
                .map(|(byte_index, _)| byte_index)
                .chain(std::iter::once(text.len()))
                .nth(unicode_index)
        }
    }

    #[derive(Default, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
    pub(crate) struct TextStyleInfoFlag {
        data: u8,
    }

    impl Debug for TextStyleInfoFlag {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter
                .debug_struct("TextStyleInfo")
                .field("data", &format_args!("{:#010b}", self.data))
                .finish()
        }
    }

    impl TextStyleInfoFlag {
        pub(crate) const fn to_byte(self) -> u8 {
            self.data
        }

        pub(crate) const fn from_byte(data: u8) -> Self {
            Self { data }
        }
    }
}

pub(crate) mod idx {
    use super::ContainerType;

    #[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Hash)]
    pub(crate) struct ContainerIdx(u32);

    impl std::fmt::Debug for ContainerIdx {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(
                formatter,
                "ContainerIdx({} {})",
                self.get_type(),
                self.to_index()
            )
        }
    }

    impl ContainerIdx {
        const TYPE_MASK: u32 = 0b11111 << 27;
        const INDEX_MASK: u32 = !Self::TYPE_MASK;

        pub(crate) fn get_type(self) -> ContainerType {
            let value = (self.0 & Self::TYPE_MASK) >> 27;
            if self.is_unknown() {
                ContainerType::Unknown((value & 0b1111) as u8)
            } else {
                ContainerType::try_from_u8(value as u8).unwrap()
            }
        }

        pub(crate) fn to_index(self) -> u32 {
            self.0 & Self::INDEX_MASK
        }

        pub(crate) fn from_index_and_type(index: u32, container_type: ContainerType) -> Self {
            let prefix = match container_type {
                ContainerType::Unknown(value) => u32::from(0b10000 | value),
                known => u32::from(known.to_u8()),
            } << 27;
            Self(prefix | index)
        }

        pub(crate) fn is_unknown(self) -> bool {
            self.0 >> 31 == 1
        }
    }
}

pub(crate) use idx::ContainerIdx;
pub(crate) use loro_common::ContainerID;
pub(crate) use loro_common::ContainerType;
