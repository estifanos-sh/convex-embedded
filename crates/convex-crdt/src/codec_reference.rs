use crate::protocol::{CanonicalValue, ContainerKind, Group, MarkBoundaryAffinity, Operation};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde_json::{json, Value};

use crate::limits_reference::{LimitExceeded, Limits};

const MAGIC: &[u8; 4] = b"CCRD";
const VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CodecError {
    InvalidMagic,
    UnsupportedVersion,
    Truncated,
    TrailingBytes,
    InvalidUtf8,
    UnknownTag,
    NonCanonical,
    LimitExceeded,
}

impl CodecError {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::InvalidMagic => "invalidMagic",
            Self::UnsupportedVersion => "unsupportedVersion",
            Self::Truncated => "truncated",
            Self::TrailingBytes => "trailingBytes",
            Self::InvalidUtf8 => "invalidUtf8",
            Self::UnknownTag => "unknownTag",
            Self::NonCanonical => "nonCanonical",
            Self::LimitExceeded => "limitExceeded",
        }
    }
}

fn is_unsigned_decimal(value: &str) -> bool {
    value == "0"
        || value
            .as_bytes()
            .first()
            .is_some_and(|byte| (b'1'..=b'9').contains(byte))
            && value.as_bytes()[1..].iter().all(u8::is_ascii_digit)
}

fn is_signed_decimal(value: &str) -> bool {
    is_unsigned_decimal(value)
        || value
            .strip_prefix('-')
            .is_some_and(|magnitude| magnitude != "0" && is_unsigned_decimal(magnitude))
}

fn is_actor(value: &str) -> bool {
    !value.is_empty() && !value.contains(':')
}

fn is_group_id(value: &str) -> bool {
    value
        .rsplit_once(':')
        .is_some_and(|(actor, counter)| is_actor(actor) && is_unsigned_decimal(counter))
}

fn is_operation_id(value: &str) -> bool {
    value
        .rsplit_once(':')
        .is_some_and(|(group, ordinal)| is_group_id(group) && is_unsigned_decimal(ordinal))
}

fn is_scalar_id(value: &str) -> bool {
    value.rsplit_once('/').is_some_and(|(operation, offset)| {
        is_operation_id(operation) && is_unsigned_decimal(offset)
    })
}

fn is_strictly_sorted(values: &[String]) -> bool {
    values
        .windows(2)
        .all(|pair| pair[0].as_bytes() < pair[1].as_bytes())
}

fn write_varint(mut value: u32, output: &mut Vec<u8>) {
    loop {
        let payload = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            output.push(payload);
            return;
        }
        output.push(payload | 0x80);
    }
}

fn write_len(length: usize, output: &mut Vec<u8>) -> Result<(), CodecError> {
    write_varint(
        u32::try_from(length).map_err(|_| CodecError::NonCanonical)?,
        output,
    );
    Ok(())
}

fn write_bytes(bytes: &[u8], output: &mut Vec<u8>) -> Result<(), CodecError> {
    write_len(bytes.len(), output)?;
    output.extend_from_slice(bytes);
    Ok(())
}

fn write_string(value: &str, output: &mut Vec<u8>) -> Result<(), CodecError> {
    write_bytes(value.as_bytes(), output)
}

fn write_container_id(value: &str, output: &mut Vec<u8>) -> Result<(), CodecError> {
    if value.is_empty() {
        return Err(CodecError::NonCanonical);
    }
    write_string(value, output)
}

fn write_nullable(value: Option<&str>, output: &mut Vec<u8>) -> Result<(), CodecError> {
    if let Some(value) = value {
        output.push(1);
        write_string(value, output)?;
    } else {
        output.push(0);
    }
    Ok(())
}

fn mark_affinity_tag(
    affinity: Option<crate::protocol::TextMarkAffinity>,
) -> Result<u8, CodecError> {
    let affinity = affinity.ok_or(CodecError::NonCanonical)?;
    Ok(match (affinity.start, affinity.end) {
        (MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Fixed) => 0,
        (MarkBoundaryAffinity::Fixed, MarkBoundaryAffinity::Expand) => 1,
        (MarkBoundaryAffinity::Expand, MarkBoundaryAffinity::Fixed) => 2,
        (MarkBoundaryAffinity::Expand, MarkBoundaryAffinity::Expand) => 3,
    })
}

fn kind_tag(kind: ContainerKind) -> u8 {
    match kind {
        ContainerKind::Register => 0,
        ContainerKind::Count => 1,
        ContainerKind::Set => 2,
        ContainerKind::Map => 3,
        ContainerKind::Sequence => 4,
        ContainerKind::Text => 5,
        ContainerKind::Tree => 6,
    }
}

fn write_sorted_strings(
    values: &[String],
    syntax: fn(&str) -> bool,
    output: &mut Vec<u8>,
) -> Result<(), CodecError> {
    if !is_strictly_sorted(values) || values.iter().any(|value| !syntax(value)) {
        return Err(CodecError::NonCanonical);
    }
    write_len(values.len(), output)?;
    for value in values {
        write_string(value, output)?;
    }
    Ok(())
}

fn encode_value(value: &CanonicalValue, output: &mut Vec<u8>) -> Result<(), CodecError> {
    match value {
        CanonicalValue::Null => output.push(0),
        CanonicalValue::Boolean { value: false } => output.push(1),
        CanonicalValue::Boolean { value: true } => output.push(2),
        CanonicalValue::String { value } => {
            output.push(3);
            write_string(value, output)?;
        }
        CanonicalValue::Integer { value } => {
            if !is_signed_decimal(value) {
                return Err(CodecError::NonCanonical);
            }
            output.push(4);
            write_string(value, output)?;
        }
        CanonicalValue::Float { bits } => {
            if bits.len() != 16
                || bits
                    .bytes()
                    .any(|byte| !matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(CodecError::NonCanonical);
            }
            let raw = u64::from_str_radix(bits, 16).map_err(|_| CodecError::NonCanonical)?;
            let is_nan = raw & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                && raw & 0x000f_ffff_ffff_ffff != 0;
            if is_nan && raw != 0x7ff8_0000_0000_0000 {
                return Err(CodecError::NonCanonical);
            }
            output.push(5);
            output.extend_from_slice(&raw.to_be_bytes());
        }
        CanonicalValue::Bytes { base64 } => {
            let bytes = BASE64
                .decode(base64)
                .map_err(|_| CodecError::NonCanonical)?;
            if BASE64.encode(&bytes) != *base64 {
                return Err(CodecError::NonCanonical);
            }
            output.push(6);
            write_bytes(&bytes, output)?;
        }
        CanonicalValue::Container {
            container_id: id,
            kind,
        } => {
            if !is_operation_id(id) {
                return Err(CodecError::NonCanonical);
            }
            output.push(7);
            write_string(id, output)?;
            output.push(kind_tag(*kind));
        }
        CanonicalValue::Array { items } => {
            output.push(8);
            write_len(items.len(), output)?;
            for item in items {
                encode_value(item, output)?;
            }
        }
        CanonicalValue::Object { entries } => {
            if !entries
                .windows(2)
                .all(|pair| pair[0].key.as_bytes() < pair[1].key.as_bytes())
            {
                return Err(CodecError::NonCanonical);
            }
            output.push(9);
            write_len(entries.len(), output)?;
            for entry in entries {
                write_string(&entry.key, output)?;
                encode_value(&entry.value, output)?;
            }
        }
    }
    Ok(())
}

fn encode_owner_path(
    owner: &impl serde::Serialize,
    output: &mut Vec<u8>,
) -> Result<(), CodecError> {
    let value = serde_json::to_value(owner).map_err(|_| CodecError::NonCanonical)?;
    let path = value
        .get("path")
        .and_then(Value::as_array)
        .ok_or(CodecError::NonCanonical)?;
    write_len(path.len(), output)?;
    for segment in path {
        if let Some(key) = segment.get("key").and_then(Value::as_str) {
            output.push(0);
            write_string(key, output)?;
        } else if let Some(index) = segment.get("index").and_then(Value::as_str) {
            if !is_unsigned_decimal(index) {
                return Err(CodecError::NonCanonical);
            }
            output.push(1);
            write_string(index, output)?;
        } else {
            return Err(CodecError::NonCanonical);
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "keeping the exhaustive operation-tag table contiguous makes field-order review safer"
)]
fn encode_operation(operation: &Operation, output: &mut Vec<u8>) -> Result<(), CodecError> {
    match operation {
        Operation::ContainerCreate { kind, owner, .. } => {
            if !is_operation_id(&owner.operation_id) {
                return Err(CodecError::NonCanonical);
            }
            output.extend([0, kind_tag(*kind)]);
            write_string(&owner.operation_id, output)?;
            encode_owner_path(owner, output)?;
        }
        Operation::RegisterAssign {
            container_id,
            value,
            ..
        } => {
            output.push(1);
            write_container_id(container_id, output)?;
            encode_value(value, output)?;
        }
        Operation::CountAdd {
            container_id,
            delta,
            ..
        } => {
            if !is_signed_decimal(delta) {
                return Err(CodecError::NonCanonical);
            }
            output.push(2);
            write_container_id(container_id, output)?;
            write_string(delta, output)?;
        }
        Operation::SetAdd {
            container_id,
            value,
            ..
        } => {
            output.push(3);
            write_container_id(container_id, output)?;
            encode_value(value, output)?;
        }
        Operation::SetRetract {
            container_id,
            value,
            ..
        } => {
            output.push(4);
            write_container_id(container_id, output)?;
            encode_value(value, output)?;
        }
        Operation::MapAssign {
            container_id,
            key,
            value,
            ..
        } => {
            output.push(5);
            write_container_id(container_id, output)?;
            write_string(key, output)?;
            encode_value(value, output)?;
        }
        Operation::MapRetract {
            container_id, key, ..
        } => {
            output.push(6);
            write_container_id(container_id, output)?;
            write_string(key, output)?;
        }
        Operation::SequenceInsert {
            container_id,
            after_position_id,
            value,
            ..
        } => {
            if after_position_id
                .as_deref()
                .is_some_and(|id| !is_operation_id(id))
            {
                return Err(CodecError::NonCanonical);
            }
            output.push(7);
            write_container_id(container_id, output)?;
            write_nullable(after_position_id.as_deref(), output)?;
            encode_value(value, output)?;
        }
        Operation::SequenceMove {
            container_id,
            element_id,
            after_position_id,
            ..
        } => {
            if !is_operation_id(element_id)
                || after_position_id
                    .as_deref()
                    .is_some_and(|id| !is_operation_id(id))
            {
                return Err(CodecError::NonCanonical);
            }
            output.push(8);
            write_container_id(container_id, output)?;
            write_string(element_id, output)?;
            write_nullable(after_position_id.as_deref(), output)?;
        }
        Operation::SequenceRetract {
            container_id,
            element_id,
            ..
        } => {
            if !is_operation_id(element_id) {
                return Err(CodecError::NonCanonical);
            }
            output.push(9);
            write_container_id(container_id, output)?;
            write_string(element_id, output)?;
        }
        Operation::TextInsert {
            container_id,
            after_scalar_id: after,
            text,
            ..
        } => {
            if text.is_empty() || after.as_deref().is_some_and(|id| !is_scalar_id(id)) {
                return Err(CodecError::NonCanonical);
            }
            output.push(10);
            write_container_id(container_id, output)?;
            write_nullable(after.as_deref(), output)?;
            write_string(text, output)?;
        }
        Operation::TextRetract {
            container_id,
            scalar_ids: items,
            ..
        } => {
            output.push(11);
            write_container_id(container_id, output)?;
            write_sorted_strings(items, is_scalar_id, output)?;
        }
        Operation::TextMarkAssign {
            container_id,
            scalar_ids: items,
            key,
            value,
            affinity,
            ..
        } => {
            output.push(12);
            write_container_id(container_id, output)?;
            write_sorted_strings(items, is_scalar_id, output)?;
            write_string(key, output)?;
            encode_value(value, output)?;
            output.push(mark_affinity_tag(*affinity)?);
        }
        Operation::TextMarkRetract {
            container_id,
            scalar_ids: items,
            key,
            affinity,
            ..
        } => {
            output.push(13);
            write_container_id(container_id, output)?;
            write_sorted_strings(items, is_scalar_id, output)?;
            write_string(key, output)?;
            output.push(mark_affinity_tag(*affinity)?);
        }
        Operation::TreeInsert {
            container_id,
            parent_node_id,
            after_position_id,
            value,
            ..
        } => {
            if parent_node_id
                .as_deref()
                .is_some_and(|id| !is_operation_id(id))
                || after_position_id
                    .as_deref()
                    .is_some_and(|id| !is_operation_id(id))
            {
                return Err(CodecError::NonCanonical);
            }
            output.push(14);
            write_container_id(container_id, output)?;
            write_nullable(parent_node_id.as_deref(), output)?;
            write_nullable(after_position_id.as_deref(), output)?;
            encode_value(value, output)?;
        }
        Operation::TreeMove {
            container_id,
            node_id,
            parent_node_id,
            after_position_id,
            ..
        } => {
            if !is_operation_id(node_id)
                || parent_node_id
                    .as_deref()
                    .is_some_and(|id| !is_operation_id(id))
                || after_position_id
                    .as_deref()
                    .is_some_and(|id| !is_operation_id(id))
            {
                return Err(CodecError::NonCanonical);
            }
            output.push(15);
            write_container_id(container_id, output)?;
            write_string(node_id, output)?;
            write_nullable(parent_node_id.as_deref(), output)?;
            write_nullable(after_position_id.as_deref(), output)?;
        }
        Operation::TreeRetract {
            container_id,
            node_id,
            ..
        } => {
            if !is_operation_id(node_id) {
                return Err(CodecError::NonCanonical);
            }
            output.push(16);
            write_container_id(container_id, output)?;
            write_string(node_id, output)?;
        }
        Operation::GroupVisibilityAssign {
            group_id: target,
            visible,
            ..
        } => {
            if !is_group_id(target) {
                return Err(CodecError::NonCanonical);
            }
            output.push(17);
            write_string(target, output)?;
            output.push(u8::from(*visible));
        }
    }
    Ok(())
}

pub(crate) fn encode_group(group: &Group) -> Result<Vec<u8>, CodecError> {
    if !is_actor(&group.actor_id)
        || !is_unsigned_decimal(&group.counter)
        || !is_unsigned_decimal(&group.epoch)
        || group.id != format!("{}:{}", group.actor_id, group.counter)
    {
        return Err(CodecError::NonCanonical);
    }
    let mut output = Vec::new();
    output.extend_from_slice(MAGIC);
    output.push(VERSION);
    write_string(&group.actor_id, &mut output)?;
    write_string(&group.counter, &mut output)?;
    write_string(&group.epoch, &mut output)?;
    write_sorted_strings(&group.dependency_group_ids, is_group_id, &mut output)?;
    write_len(group.operations.len(), &mut output)?;
    for (ordinal, operation) in group.operations.iter().enumerate() {
        let derived = format!("{}:{}:{ordinal}", group.actor_id, group.counter);
        if operation.id() != derived {
            return Err(CodecError::NonCanonical);
        }
        match operation {
            Operation::SequenceInsert { element_id, .. } if element_id != &derived => {
                return Err(CodecError::NonCanonical);
            }
            Operation::TreeInsert { node_id, .. } if node_id != &derived => {
                return Err(CodecError::NonCanonical);
            }
            _ => {}
        }
        encode_operation(operation, &mut output)?;
    }
    Ok(output)
}

struct Reader<'a> {
    bytes: &'a [u8],
    cursor: usize,
    limits: &'a Limits,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], limits: &'a Limits) -> Self {
        Self {
            bytes,
            cursor: 0,
            limits,
        }
    }

    fn byte(&mut self) -> Result<u8, CodecError> {
        let byte = *self.bytes.get(self.cursor).ok_or(CodecError::Truncated)?;
        self.cursor += 1;
        Ok(byte)
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], CodecError> {
        let end = self
            .cursor
            .checked_add(length)
            .ok_or(CodecError::Truncated)?;
        let bytes = self
            .bytes
            .get(self.cursor..end)
            .ok_or(CodecError::Truncated)?;
        self.cursor = end;
        Ok(bytes)
    }

    fn varint(&mut self) -> Result<u32, CodecError> {
        let mut value = 0_u32;
        for index in 0..5 {
            let byte = self.byte()?;
            if index == 4 && byte > 0x0f {
                return Err(CodecError::NonCanonical);
            }
            value |= u32::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                if index > 0 && byte == 0 {
                    return Err(CodecError::NonCanonical);
                }
                return Ok(value);
            }
        }
        Err(CodecError::NonCanonical)
    }

    fn bytes(&mut self) -> Result<&'a [u8], CodecError> {
        let length = usize::try_from(self.varint()?).map_err(|_| CodecError::NonCanonical)?;
        self.take(length)
    }

    fn limited_bytes(&mut self, limit: &str) -> Result<&'a [u8], CodecError> {
        let length = usize::try_from(self.varint()?).map_err(|_| CodecError::NonCanonical)?;
        self.limits.enforce_number(limit, length)?;
        self.take(length)
    }

    fn string(&mut self) -> Result<String, CodecError> {
        std::str::from_utf8(self.bytes()?)
            .map(str::to_owned)
            .map_err(|_| CodecError::InvalidUtf8)
    }

    fn nullable(&mut self, syntax: fn(&str) -> bool) -> Result<Option<String>, CodecError> {
        match self.byte()? {
            0 => Ok(None),
            1 => {
                let value = self.string()?;
                if syntax(&value) {
                    Ok(Some(value))
                } else {
                    Err(CodecError::NonCanonical)
                }
            }
            _ => Err(CodecError::NonCanonical),
        }
    }

    fn count(&mut self, limit: &str, minimum_bytes: usize) -> Result<usize, CodecError> {
        let count = usize::try_from(self.varint()?).map_err(|_| CodecError::NonCanonical)?;
        self.limits.enforce_number(limit, count)?;
        if count > self.bytes.len().saturating_sub(self.cursor) / minimum_bytes {
            return Err(CodecError::Truncated);
        }
        Ok(count)
    }

    fn sorted_strings(
        &mut self,
        syntax: fn(&str) -> bool,
        count_limit: &str,
    ) -> Result<Vec<String>, CodecError> {
        let count = self.count(count_limit, 1)?;
        let mut values = Vec::with_capacity(count);
        for _ in 0..count {
            values.push(self.string()?);
        }
        if values.iter().any(|value| !syntax(value)) || !is_strictly_sorted(&values) {
            return Err(CodecError::NonCanonical);
        }
        Ok(values)
    }
}

fn decode_mark_affinity(reader: &mut Reader<'_>) -> Result<Value, CodecError> {
    let (start, end) = match reader.byte()? {
        0 => ("fixed", "fixed"),
        1 => ("fixed", "expand"),
        2 => ("expand", "fixed"),
        3 => ("expand", "expand"),
        _ => return Err(CodecError::UnknownTag),
    };
    Ok(json!({ "start": start, "end": end }))
}

impl From<LimitExceeded> for CodecError {
    fn from(_: LimitExceeded) -> Self {
        Self::LimitExceeded
    }
}

fn decode_kind(reader: &mut Reader<'_>) -> Result<&'static str, CodecError> {
    match reader.byte()? {
        0 => Ok("register"),
        1 => Ok("count"),
        2 => Ok("set"),
        3 => Ok("map"),
        4 => Ok("sequence"),
        5 => Ok("text"),
        6 => Ok("tree"),
        _ => Err(CodecError::UnknownTag),
    }
}

fn decode_value(reader: &mut Reader<'_>, depth: usize) -> Result<Value, CodecError> {
    match reader.byte()? {
        0 => Ok(json!({ "type": "null" })),
        1 => Ok(json!({ "type": "boolean", "value": false })),
        2 => Ok(json!({ "type": "boolean", "value": true })),
        3 => Ok(json!({ "type": "string", "value": reader.string()? })),
        4 => {
            let value = reader.string()?;
            if !is_signed_decimal(&value) {
                return Err(CodecError::NonCanonical);
            }
            Ok(json!({ "type": "integer", "value": value }))
        }
        5 => {
            let raw = u64::from_be_bytes(
                reader
                    .take(8)?
                    .try_into()
                    .map_err(|_| CodecError::Truncated)?,
            );
            let is_nan = raw & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                && raw & 0x000f_ffff_ffff_ffff != 0;
            if is_nan && raw != 0x7ff8_0000_0000_0000 {
                return Err(CodecError::NonCanonical);
            }
            Ok(json!({ "type": "float", "bits": format!("{raw:016x}") }))
        }
        6 => Ok(json!({
            "type": "bytes",
            "base64": BASE64.encode(reader.limited_bytes("decodedByteStringBytesPerLeaf")?)
        })),
        7 => {
            let id = reader.string()?;
            if !is_operation_id(&id) {
                return Err(CodecError::NonCanonical);
            }
            Ok(json!({ "type": "container", "containerId": id, "kind": decode_kind(reader)? }))
        }
        8 => {
            let nested = depth.checked_add(1).ok_or(CodecError::LimitExceeded)?;
            reader.limits.enforce_number("valueNesting", nested)?;
            let count = reader.count("arrayItems", 1)?;
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(decode_value(reader, nested)?);
            }
            Ok(json!({ "type": "array", "items": items }))
        }
        9 => {
            let nested = depth.checked_add(1).ok_or(CodecError::LimitExceeded)?;
            reader.limits.enforce_number("valueNesting", nested)?;
            let count = reader.count("objectEntries", 2)?;
            let mut entries = Vec::with_capacity(count);
            let mut previous: Option<String> = None;
            for _ in 0..count {
                let key = reader.string()?;
                if previous
                    .as_ref()
                    .is_some_and(|value| value.as_bytes() >= key.as_bytes())
                {
                    return Err(CodecError::NonCanonical);
                }
                let value = decode_value(reader, nested)?;
                previous = Some(key.clone());
                entries.push(json!({ "key": key, "value": value }));
            }
            Ok(json!({ "type": "object", "entries": entries }))
        }
        _ => Err(CodecError::UnknownTag),
    }
}

fn decode_path(reader: &mut Reader<'_>) -> Result<Value, CodecError> {
    let count = reader.count("valueNesting", 2)?;
    let mut path = Vec::with_capacity(count);
    for _ in 0..count {
        match reader.byte()? {
            0 => path.push(json!({ "key": reader.string()? })),
            1 => {
                let index = reader.string()?;
                if !is_unsigned_decimal(&index) {
                    return Err(CodecError::NonCanonical);
                }
                path.push(json!({ "index": index }));
            }
            _ => return Err(CodecError::UnknownTag),
        }
    }
    Ok(Value::Array(path))
}

#[expect(
    clippy::too_many_lines,
    reason = "keeping the exhaustive operation-tag table contiguous makes field-order review safer"
)]
fn decode_operation(reader: &mut Reader<'_>, id: &str) -> Result<Value, CodecError> {
    let tag = reader.byte()?;
    let container_id = |reader: &mut Reader<'_>| {
        let value = reader.string()?;
        if value.is_empty() {
            Err(CodecError::NonCanonical)
        } else {
            Ok(value)
        }
    };
    match tag {
        0 => {
            let kind = decode_kind(reader)?;
            let owner = reader.string()?;
            if !is_operation_id(&owner) {
                return Err(CodecError::NonCanonical);
            }
            Ok(json!({
                "type": "containerCreate", "id": id, "kind": kind,
                "owner": { "operationId": owner, "path": decode_path(reader)? }
            }))
        }
        1 => Ok(json!({
            "type": "registerAssign", "id": id, "containerId": container_id(reader)?,
            "value": decode_value(reader, 0)?
        })),
        2 => {
            let target = container_id(reader)?;
            let delta = reader.string()?;
            if !is_signed_decimal(&delta) {
                return Err(CodecError::NonCanonical);
            }
            Ok(json!({ "type": "countAdd", "id": id, "containerId": target, "delta": delta }))
        }
        3 => Ok(json!({
            "type": "setAdd", "id": id, "containerId": container_id(reader)?,
            "value": decode_value(reader, 0)?
        })),
        4 => Ok(json!({
            "type": "setRetract", "id": id, "containerId": container_id(reader)?,
            "value": decode_value(reader, 0)?
        })),
        5 => Ok(json!({
            "type": "mapAssign", "id": id, "containerId": container_id(reader)?,
            "key": reader.string()?, "value": decode_value(reader, 0)?
        })),
        6 => Ok(json!({
            "type": "mapRetract", "id": id, "containerId": container_id(reader)?,
            "key": reader.string()?
        })),
        7 => Ok(json!({
            "type": "sequenceInsert", "id": id, "containerId": container_id(reader)?, "elementId": id,
            "afterPositionId": reader.nullable(is_operation_id)?, "value": decode_value(reader, 0)?
        })),
        8 => {
            let target = container_id(reader)?;
            let element_id = reader.string()?;
            if !is_operation_id(&element_id) {
                return Err(CodecError::NonCanonical);
            }
            Ok(json!({
                "type": "sequenceMove", "id": id, "containerId": target, "elementId": element_id,
                "afterPositionId": reader.nullable(is_operation_id)?
            }))
        }
        9 => {
            let target = container_id(reader)?;
            let element_id = reader.string()?;
            if !is_operation_id(&element_id) {
                return Err(CodecError::NonCanonical);
            }
            Ok(
                json!({ "type": "sequenceRetract", "id": id, "containerId": target, "elementId": element_id }),
            )
        }
        10 => {
            let target = container_id(reader)?;
            let after = reader.nullable(is_scalar_id)?;
            let text = reader.string()?;
            if text.is_empty() {
                return Err(CodecError::NonCanonical);
            }
            Ok(
                json!({ "type": "textInsert", "id": id, "containerId": target, "afterScalarId": after, "text": text }),
            )
        }
        11 => Ok(json!({
            "type": "textRetract", "id": id, "containerId": container_id(reader)?,
            "scalarIds": reader.sorted_strings(is_scalar_id, "referencedIdsPerOperation")?
        })),
        12 => Ok(json!({
            "type": "textMarkAssign", "id": id, "containerId": container_id(reader)?,
            "scalarIds": reader.sorted_strings(is_scalar_id, "referencedIdsPerOperation")?,
            "key": reader.string()?, "value": decode_value(reader, 0)?,
            "affinity": decode_mark_affinity(reader)?
        })),
        13 => Ok(json!({
            "type": "textMarkRetract", "id": id, "containerId": container_id(reader)?,
            "scalarIds": reader.sorted_strings(is_scalar_id, "referencedIdsPerOperation")?,
            "key": reader.string()?, "affinity": decode_mark_affinity(reader)?
        })),
        14 => Ok(json!({
            "type": "treeInsert", "id": id, "containerId": container_id(reader)?, "nodeId": id,
            "parentNodeId": reader.nullable(is_operation_id)?,
            "afterPositionId": reader.nullable(is_operation_id)?, "value": decode_value(reader, 0)?
        })),
        15 => {
            let target = container_id(reader)?;
            let node_id = reader.string()?;
            if !is_operation_id(&node_id) {
                return Err(CodecError::NonCanonical);
            }
            Ok(json!({
                "type": "treeMove", "id": id, "containerId": target, "nodeId": node_id,
                "parentNodeId": reader.nullable(is_operation_id)?,
                "afterPositionId": reader.nullable(is_operation_id)?
            }))
        }
        16 => {
            let target = container_id(reader)?;
            let node_id = reader.string()?;
            if !is_operation_id(&node_id) {
                return Err(CodecError::NonCanonical);
            }
            Ok(json!({ "type": "treeRetract", "id": id, "containerId": target, "nodeId": node_id }))
        }
        17 => {
            let target = reader.string()?;
            if !is_group_id(&target) {
                return Err(CodecError::NonCanonical);
            }
            let visible = match reader.byte()? {
                0 => false,
                1 => true,
                _ => return Err(CodecError::NonCanonical),
            };
            Ok(
                json!({ "type": "groupVisibilityAssign", "id": id, "groupId": target, "visible": visible }),
            )
        }
        _ => Err(CodecError::UnknownTag),
    }
}

pub(crate) fn decode_group(bytes: &[u8]) -> Result<Group, CodecError> {
    let limits = Limits::load()?;
    limits.enforce_number("rawGroupBytes", bytes.len())?;
    let mut reader = Reader::new(bytes, &limits);
    if reader.take(4)? != MAGIC {
        return Err(CodecError::InvalidMagic);
    }
    if reader.byte()? != VERSION {
        return Err(CodecError::UnsupportedVersion);
    }
    let actor = reader.string()?;
    let counter = reader.string()?;
    let epoch = reader.string()?;
    if !is_actor(&actor) || !is_unsigned_decimal(&counter) || !is_unsigned_decimal(&epoch) {
        return Err(CodecError::NonCanonical);
    }
    let dependency_group_ids = reader.sorted_strings(is_group_id, "dependencyGroupIdsPerGroup")?;
    let count = reader.count("operationsPerGroup", 1)?;
    let mut operations = Vec::with_capacity(count);
    for ordinal in 0..count {
        let id = format!("{actor}:{counter}:{ordinal}");
        operations.push(decode_operation(&mut reader, &id)?);
    }
    if reader.cursor != bytes.len() {
        return Err(CodecError::TrailingBytes);
    }
    let group = serde_json::from_value(json!({
        "id": format!("{actor}:{counter}"),
        "actorId": actor,
        "counter": counter,
        "epoch": epoch,
        "dependencyGroupIds": dependency_group_ids,
        "operations": operations
    }))
    .map_err(|_| CodecError::NonCanonical)?;
    limits.measure_group(&group)?;
    Ok(group)
}
