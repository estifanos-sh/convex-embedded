//! docs/spec/sync/pages.yaml, Transport, Projected, Stand, Withheld

use std::borrow::Cow;
use std::fmt;

use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use storage::json::{Decoder, Raw, Seed};
use storage::landing::{File, HostedId, ReadAnswer, RowAt, Stand, Text};
use storage::page::Failure;
use storage::{FileSeal, HostedFile, Packed, RemoteFileState, ServedFile, Unreturned};

use crate::codec::Number;
use crate::{RemoteError, RemoteResult};

/// docs/spec/sync/pages.yaml, Transport; docs/spec/sync/link.yaml, Decoded
pub(crate) fn decode(text: &str) -> RemoteResult<ReadAnswer<'_>> {
    let mut reader = serde_json::Deserializer::from_str(text);
    let answer = (&mut reader)
        .deserialize_map(Answer::default())
        .map_err(|error| RemoteError::protocol(&error.to_string()))?;
    reader
        .end()
        .map_err(|_| RemoteError::protocol("a read's answer runs past its object"))?;
    Ok(answer)
}

/// docs/spec/sync/link.yaml, Decoded
#[derive(Clone, Copy)]
struct Spelled;

impl<'de> DeserializeSeed<'de> for Spelled {
    type Value = Cow<'de, str>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for Spelled {
    type Value = Cow<'de, str>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_borrowed_str<E: de::Error>(self, text: &'de str) -> Result<Self::Value, E> {
        Ok(Cow::Borrowed(text))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
        Ok(Cow::Owned(text.to_owned()))
    }
}

/// docs/spec/storage/ids.md, Spelled
#[derive(Clone, Copy)]
struct Bare;

impl<'de> DeserializeSeed<'de> for Bare {
    type Value = &'de str;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for Bare {
    type Value = &'de str;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a name or id with nothing escaped")
    }

    fn visit_borrowed_str<E: de::Error>(self, text: &'de str) -> Result<Self::Value, E> {
        Ok(text)
    }
}

/// docs/spec/sync/link.yaml, Decoded
fn bytes<'de, A: MapAccess<'de>>(fields: &mut A) -> Result<Vec<u8>, A::Error> {
    let mut reading = Decoder::default();
    match fields.next_value_seed(Seed::new(&mut reading))? {
        value::Value::Bytes(bytes) => Ok(bytes),
        _ => Err(de::Error::custom("bytes")),
    }
}

/// docs/spec/sync/link.yaml, Decoded
fn integer<'de, A: MapAccess<'de>>(fields: &mut A) -> Result<i64, A::Error> {
    Number::decode(fields.next_value::<f64>()?).ok_or_else(|| de::Error::custom("an integer"))
}

/// docs/spec/sync/link.yaml, Decoded
fn required<T, E: de::Error>(field: Option<T>, name: &'static str) -> Result<T, E> {
    field.ok_or_else(|| de::Error::missing_field(name))
}

/// docs/spec/sync/pages.yaml, Transport
struct List<'v, T, S> {
    out: &'v mut Vec<T>,
    item: S,
}

impl<'de, T, S: DeserializeSeed<'de, Value = T> + Copy> DeserializeSeed<'de> for List<'_, T, S> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<(), D::Error> {
        reader.deserialize_seq(self)
    }
}

impl<'de, T, S: DeserializeSeed<'de, Value = T> + Copy> Visitor<'de> for List<'_, T, S> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("an array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<(), A::Error> {
        while let Some(item) = items.next_element_seed(self.item)? {
            self.out.push(item);
        }
        Ok(())
    }
}

/// docs/spec/sync/pages.yaml, Transport
struct Paged<'v, T, S>(List<'v, T, S>);

impl<'de, T, S: DeserializeSeed<'de, Value = T> + Copy> DeserializeSeed<'de> for Paged<'_, T, S> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<(), D::Error> {
        reader.deserialize_seq(self)
    }
}

impl<'de, T, S: DeserializeSeed<'de, Value = T> + Copy> Visitor<'de> for Paged<'_, T, S> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("pages of an array")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut pages: A) -> Result<(), A::Error> {
        let Self(List { out, item }) = self;
        while pages
            .next_element_seed(List {
                out: &mut *out,
                item,
            })?
            .is_some()
        {}
        Ok(())
    }
}

/// docs/spec/sync/pages.yaml, Transport, Withheld; docs/spec/queries/watches.yaml, Refused
#[derive(Default)]
struct Answer<'de> {
    kind: Option<Cow<'de, str>>,
    text: Option<Cow<'de, str>>,
    withheld: Option<Cow<'de, str>>,
    rows: Vec<RowAt<'de>>,
    files: Vec<File<'de>>,
    texts: Vec<Text<'de>>,
    stand: Vec<Stand<'de>>,
    refused: Option<Cow<'de, str>>,
    code: Option<Cow<'de, str>>,
    refusal: Option<Cow<'de, str>>,
    data: Option<Cow<'de, str>>,
}

impl<'de> Answer<'de> {
    fn answer<E: de::Error>(self) -> Result<ReadAnswer<'de>, E> {
        let owned = |text: Option<Cow<'_, str>>| text.map(|text| Box::from(&*text));
        match required(self.kind, "kind")?.as_ref() {
            "result" => Ok(ReadAnswer::Result {
                text: required(self.text, "text")?,
                withheld: self
                    .withheld
                    .map(|mark| {
                        Unreturned::decode(&mark)
                            .ok_or_else(|| de::Error::custom("scan, unique or both"))
                    })
                    .transpose()?,
                rows: self.rows,
                files: self.files,
                texts: self.texts,
                stand: self.stand,
            }),
            "refused" => Ok(ReadAnswer::Refused(Failure {
                message: Box::from(&*required(self.refused, "refused")?),
                code: owned(self.code),
                refusal: owned(self.refusal),
                data: self
                    .data
                    .map(|data| {
                        storage::json::value(&data)
                            .map_err(|_| de::Error::custom("Convex JSON text"))
                    })
                    .transpose()?,
            })),
            "withheld" => Ok(ReadAnswer::Withheld(Failure {
                message: Box::from(&*required(self.withheld, "withheld")?),
                code: Some(Box::from(&*required(self.code, "code")?)),
                refusal: owned(self.refusal),
                data: None,
            })),
            _ => Err(de::Error::custom("result, refused or withheld")),
        }
    }
}

impl<'de> Visitor<'de> for Answer<'de> {
    type Value = ReadAnswer<'de>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a read's answer")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut fields: A) -> Result<Self::Value, A::Error> {
        while let Some(name) = fields.next_key_seed(Spelled)? {
            match &*name {
                "kind" => self.kind = Some(fields.next_value_seed(Spelled)?),
                "text" => self.text = Some(fields.next_value_seed(Spelled)?),
                "withheld" => self.withheld = Some(fields.next_value_seed(Spelled)?),
                "rows" => fields.next_value_seed(Paged(List {
                    out: &mut self.rows,
                    item: Row,
                }))?,
                "files" => fields.next_value_seed(List {
                    out: &mut self.files,
                    item: Filed,
                })?,
                "texts" => fields.next_value_seed(Paged(List {
                    out: &mut self.texts,
                    item: Brought,
                }))?,
                "stand" => fields.next_value_seed(List {
                    out: &mut self.stand,
                    item: Stood,
                })?,
                "refused" => self.refused = Some(fields.next_value_seed(Spelled)?),
                "code" => self.code = Some(fields.next_value_seed(Spelled)?),
                "refusal" => self.refusal = Some(fields.next_value_seed(Spelled)?),
                "data" => self.data = Some(fields.next_value_seed(Spelled)?),
                _ => drop(fields.next_value::<IgnoredAny>()?),
            }
        }
        self.answer()
    }
}

/// docs/spec/sync/pages.yaml, Projected
#[derive(Clone, Copy)]
struct Row;

impl<'de> DeserializeSeed<'de> for Row {
    type Value = RowAt<'de>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Row {
    type Value = RowAt<'de>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a read row")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        let (mut path, mut table, mut keys, mut embedded) = (None, None, None, None);
        let (mut units, mut refs, mut lineage) = (None, None, None);
        while let Some(name) = fields.next_key_seed(Spelled)? {
            match &*name {
                "path" => path = Some(fields.next_value_seed(Spelled)?),
                "table" => table = Some(fields.next_value_seed(Bare)?),
                "keys" => {
                    let mut named = Vec::new();
                    fields.next_value_seed(List {
                        out: &mut named,
                        item: Spelled,
                    })?;
                    keys = Some(named);
                }
                "embedded" => embedded = Some(fields.next_value::<&'de Raw>()?),
                "units" => {
                    let landed = crate::link::room::landed([("", "", &*bytes(&mut fields)?)], None)
                        .map_err(|_| de::Error::custom("a row's roomed units"))?;
                    units = landed.into_iter().next().map(|(_, _, units)| units);
                }
                "refs" => {
                    refs = Some(
                        Packed::decode(&bytes(&mut fields)?)
                            .map_err(|_| de::Error::custom("a row's packed pairs"))?,
                    );
                }
                "lineage" => lineage = Some(fields.next_value_seed(Bare)?),
                _ => return Err(de::Error::custom("a read row's field")),
            }
        }
        Ok(RowAt {
            path: required(path, "path")?,
            table: required(table, "table")?,
            keys,
            embedded,
            units,
            refs,
            lineage,
        })
    }
}

/// docs/spec/sync/pages.yaml, Abreast
#[derive(Clone, Copy)]
struct Brought;

impl<'de> DeserializeSeed<'de> for Brought {
    type Value = Text<'de>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Brought {
    type Value = Text<'de>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a read text")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        let (mut table, mut row, mut name, mut read) = (None, None, None, None);
        while let Some(field) = fields.next_key_seed(Spelled)? {
            match &*field {
                "table" => table = Some(fields.next_value_seed(Bare)?),
                "rowId" => row = Some(fields.next_value_seed(Bare)?),
                "name" => name = Some(fields.next_value_seed(Spelled)?),
                "read" => read = Some(fields.next_value::<&'de Raw>()?),
                _ => return Err(de::Error::custom("a read text's field")),
            }
        }
        Ok(Text {
            table: required(table, "table")?,
            row: required(row, "rowId")?,
            name: required(name, "name")?,
            read: required(read, "read")?,
        })
    }
}

/// docs/spec/sync/pages.yaml, Stand
#[derive(Clone, Copy)]
struct Stood;

impl<'de> DeserializeSeed<'de> for Stood {
    type Value = Stand<'de>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Stood {
    type Value = Stand<'de>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a read stand")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        let (mut cursor, mut at) = (None, None);
        while let Some(field) = fields.next_key_seed(Spelled)? {
            match &*field {
                "cursor" => cursor = Some(fields.next_value_seed(Spelled)?),
                "at" => at = Some(fields.next_value_seed(Spelled)?),
                _ => return Err(de::Error::custom("a read stand's field")),
            }
        }
        Ok(Stand {
            cursor: required(cursor, "cursor")?,
            at: required(at, "at")?,
        })
    }
}

/// docs/spec/files/hosted.yaml, Rows
#[derive(Clone, Copy)]
struct Filed;

impl<'de> DeserializeSeed<'de> for Filed {
    type Value = File<'de>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Filed {
    type Value = File<'de>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a page file")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        let (mut storage, mut file) = (None, None);
        while let Some(field) = fields.next_key_seed(Spelled)? {
            match &*field {
                "storageId" => {
                    let id = fields.next_value_seed(Bare)?;
                    storage = Some(
                        HostedId::decode(id)
                            .ok_or_else(|| de::Error::custom("a deployment storage id"))?,
                    );
                }
                "file" => file = Some(fields.next_value_seed(Body)?),
                _ => return Err(de::Error::custom("a page file's field")),
            }
        }
        Ok(File {
            storage: required(storage, "storageId")?,
            file: required(file, "file")?,
        })
    }
}

/// docs/spec/files/hosted.yaml, Rows
#[derive(Clone, Copy)]
struct Body;

impl<'de> DeserializeSeed<'de> for Body {
    type Value = RemoteFileState;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_option(self)
    }
}

impl<'de> Visitor<'de> for Body {
    type Value = RemoteFileState;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a hosted file or null")
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(RemoteFileState::Gone)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(RemoteFileState::Gone)
    }

    fn visit_some<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_map(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        let (mut sha256, mut size, mut content_type) = (None, None, None);
        let (mut created_time, mut served) = (None, None);
        while let Some(field) = fields.next_key_seed(Spelled)? {
            match &*field {
                "sha256" => sha256 = Some(fields.next_value_seed(Spelled)?.into_owned()),
                "size" => size = Some(integer(&mut fields)?),
                "contentType" => {
                    content_type = Some(fields.next_value_seed(Spelled)?.into_owned());
                }
                "creationTime" => created_time = Some(integer(&mut fields)?),
                "served" => served = Some(fields.next_value_seed(Served)?),
                _ => return Err(de::Error::custom("a hosted file's field")),
            }
        }
        Ok(RemoteFileState::Hosted(HostedFile {
            sha256: required(sha256, "sha256")?,
            size: required(size, "size")?,
            content_type,
            created_time,
            served,
        }))
    }
}

/// docs/spec/fields/sealed.yaml, Stated
#[derive(Clone, Copy)]
struct Served;

impl<'de> DeserializeSeed<'de> for Served {
    type Value = ServedFile;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Served {
    type Value = ServedFile;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a served file")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        let (mut url, mut seal) = (None, None);
        while let Some(field) = fields.next_key_seed(Spelled)? {
            match &*field {
                "url" => url = Some(fields.next_value_seed(Spelled)?.into_owned()),
                "seal" => {
                    let mut reading = Decoder::default();
                    seal = Some(sealed(fields.next_value_seed(Seed::new(&mut reading))?)?);
                }
                _ => return Err(de::Error::custom("a served file's field")),
            }
        }
        Ok(ServedFile {
            url: required(url, "url")?,
            seal: required(seal, "seal")?,
        })
    }
}

/// docs/spec/fields/sealed.yaml, Stated
fn sealed<E: de::Error>(seal: value::Value) -> Result<FileSeal, E> {
    match seal {
        value::Value::String(seal) if seal == "plain" => Ok(FileSeal::Plain),
        value::Value::String(seal) if seal == "sealed" => Ok(FileSeal::Sealed),
        value::Value::Object(mut audience) if audience.len() == 2 => {
            match (audience.remove("table"), audience.remove("row")) {
                (Some(value::Value::String(table)), Some(value::Value::String(row))) => {
                    Ok(FileSeal::Under { table, row })
                }
                _ => Err(de::Error::custom("an audience")),
            }
        }
        _ => Err(de::Error::custom("plain, sealed or an audience")),
    }
}
