//! What a field declares: its root kind and, inside a map (a `doc`, a list item, a tree node), the
//! keys that hold nested kinds. Every other key of a map is plain.

/// A kind and its role tag in the digest (protocol §2.5).
#[derive(Clone, Debug)]
pub enum Kind {
    Text,
    Rich,
    /// Items, each a map of the fields its schema declares.
    List(Box<Kind>),
    /// Nodes, each a map, ordered under their parent.
    Tree(Box<Kind>),
    Map(Vec<(String, Kind)>),
    Set,
    Count,
    Cell,
}

impl Kind {
    #[must_use]
    pub const fn tag(&self) -> u8 {
        match self {
            Self::Text => 0x01,
            Self::Rich => 0x02,
            Self::List(_) => 0x03,
            Self::Tree(_) => 0x04,
            Self::Map(_) => 0x05,
            Self::Set => 0x06,
            Self::Count => 0x07,
            Self::Cell => 0x08,
        }
    }

    /// The kind a nested key of this map declares.
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(fields) => fields
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, kind)| kind),
            _ => None,
        }
    }

    /// An item's or node's kind.
    #[must_use]
    pub fn item(&self) -> Option<&Self> {
        match self {
            Self::List(item) | Self::Tree(item) => Some(item),
            _ => None,
        }
    }

    /// The schemas the harness drives, by name.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let block = || Self::Map(vec![("content".to_owned(), Self::Rich)]);
        Some(match name {
            "text" => Self::Text,
            "rich" => Self::Rich,
            "list" => Self::List(Box::new(Self::Map(vec![("n".to_owned(), Self::Count)]))),
            "tree" | "cycle" => Self::Tree(Box::new(Self::Map(Vec::new()))),
            "map" => Self::Map(vec![
                ("tags".to_owned(), Self::Set),
                ("score".to_owned(), Self::Count),
            ]),
            "set" => Self::Set,
            "count" => Self::Count,
            "cell" => Self::Cell,
            "doc" => Self::Map(vec![
                ("title".to_owned(), Self::Rich),
                ("blocks".to_owned(), Self::Tree(Box::new(block()))),
            ]),
            _ => return None,
        })
    }
}
