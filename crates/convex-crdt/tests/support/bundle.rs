use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Corpus {
    pub format: String,
    pub limits: Limits,
    pub valid: Vec<ValidVector>,
    pub per_group_boundary_cases: Vec<PerGroupBoundaryCase>,
    pub invalid: Vec<InvalidVector>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Limits {
    pub members: usize,
    pub operations: usize,
    pub raw_group_bytes: usize,
    pub field_lineages: usize,
    pub frame_bytes: usize,
    pub table_bytes: usize,
    pub hosted_row_id_bytes: usize,
    pub field_bytes: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ValidVector {
    pub name: String,
    pub frame_hex: String,
    pub expected_fingerprint_hex: String,
    pub expected_members: Vec<Member>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct InvalidVector {
    pub name: String,
    pub frame_hex: String,
    pub expected: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct PerGroupBoundaryCase {
    pub name: String,
    pub counter: String,
    pub group_bytes: usize,
    pub expected: PerGroupBoundaryExpected,
}

#[derive(Debug, Deserialize)]
#[serde(
    deny_unknown_fields,
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum PerGroupBoundaryExpected {
    Valid {
        fingerprint_hex: String,
        members: Vec<Member>,
    },
    Rejected {
        code: String,
    },
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Member {
    pub lineage_key_hex: String,
    pub scope_hex: String,
    pub group_id_hex: String,
    pub group_bytes: usize,
    pub operations: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub fingerprint_hex: String,
    pub members: Vec<Member>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    cursor: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, cursor: 0 }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        let end = self.cursor.checked_add(length).ok_or("truncated")?;
        let result = self.bytes.get(self.cursor..end).ok_or("truncated")?;
        self.cursor = end;
        Ok(result)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<usize, String> {
        Ok(usize::from(u16::from_be_bytes(
            self.take(2)?.try_into().map_err(|_| "truncated")?,
        )))
    }

    fn u32(&mut self) -> Result<usize, String> {
        Ok(usize::try_from(u32::from_be_bytes(
            self.take(4)?.try_into().map_err(|_| "truncated")?,
        ))
        .map_err(|_| "limitExceeded")?)
    }

    fn vu32(&mut self) -> Result<usize, String> {
        let mut value = 0_u32;
        for index in 0..5 {
            let current = self.byte()?;
            if index == 4 && current & 0xf0 != 0 {
                return Err("nonminimalVarint".into());
            }
            value |= u32::from(current & 0x7f) << (index * 7);
            if current & 0x80 == 0 {
                if index > 0 && current.trailing_zeros() >= 7 {
                    return Err("nonminimalVarint".into());
                }
                return usize::try_from(value).map_err(|_| "limitExceeded".into());
            }
        }
        Err("nonminimalVarint".into())
    }

    fn text(&mut self, maximum: usize) -> Result<String, String> {
        let length = self.vu32()?;
        if length > maximum {
            return Err("limitExceeded".into());
        }
        std::str::from_utf8(self.take(length)?)
            .map(str::to_owned)
            .map_err(|_| "invalidUtf8".into())
    }
}

/// Independent consumer for the complete production group body. Bundle
/// admission must not infer validity from the fixed prelude: every operation
/// and nested value byte is consumed before a member is admitted.
struct BodyReader<'a> {
    bytes: &'a [u8],
    cursor: usize,
    value_nodes: usize,
    referenced_ids: usize,
    text_scalars: usize,
    touched_containers: BTreeSet<Vec<u8>>,
}

impl<'a> BodyReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            cursor: 0,
            value_nodes: 0,
            referenced_ids: 0,
            text_scalars: 0,
            touched_containers: BTreeSet::new(),
        }
    }

    fn fail(code: &str) -> String {
        format!("group:{code}")
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        let end = self
            .cursor
            .checked_add(length)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| Self::fail("truncated"))?;
        let value = &self.bytes[self.cursor..end];
        self.cursor = end;
        Ok(value)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn vu32(&mut self) -> Result<usize, String> {
        let mut value = 0_u32;
        for index in 0..5 {
            let byte = self.byte()?;
            if index == 4 && byte & 0xf0 != 0 {
                return Err(Self::fail("nonCanonical"));
            }
            value |= u32::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                if index > 0 && byte == 0 {
                    return Err(Self::fail("nonCanonical"));
                }
                return usize::try_from(value).map_err(|_| Self::fail("limitExceeded"));
            }
        }
        Err(Self::fail("nonCanonical"))
    }

    fn fixed(&mut self, width: usize) -> Result<&'a [u8], String> {
        let value = self.take(width)?;
        if value[..16].iter().all(|byte| *byte == 0) {
            return Err(Self::fail("zeroActor"));
        }
        if width == 27 && u16::from_be_bytes([value[25], value[26]]) >= 32_768 {
            return Err(Self::fail("scalarOffsetOverflow"));
        }
        Ok(value)
    }

    fn nullable(&mut self, width: usize) -> Result<(), String> {
        match self.byte()? {
            0 => Ok(()),
            1 => self.fixed(width).map(|_| ()),
            _ => Err(Self::fail("nonCanonical")),
        }
    }

    fn touch(&mut self, value: Vec<u8>) -> Result<(), String> {
        self.touched_containers.insert(value);
        if self.touched_containers.len() > 64 {
            return Err(Self::fail("limitExceeded"));
        }
        Ok(())
    }

    fn address(&mut self) -> Result<(), String> {
        match self.byte()? {
            0 => self.touch(vec![0]),
            1 => {
                let id = self.fixed(25)?.to_vec();
                self.touch(id)
            }
            _ => Err(Self::fail("unknownTag")),
        }
    }

    fn string(&mut self, maximum: Option<usize>) -> Result<&'a [u8], String> {
        let length = self.vu32()?;
        if maximum.is_some_and(|maximum| length > maximum) {
            return Err(Self::fail("limitExceeded"));
        }
        let bytes = self.take(length)?;
        std::str::from_utf8(bytes).map_err(|_| Self::fail("invalidUtf8"))?;
        Ok(bytes)
    }

    fn integer(&mut self) -> Result<(), String> {
        let descriptor = self.byte()?;
        if descriptor == 0 {
            return Ok(());
        }
        if descriptor == 0x80 || (descriptor > 0x20 && !(0x81..=0xa0).contains(&descriptor)) {
            return Err(Self::fail("nonCanonical"));
        }
        let length = if descriptor >= 0x81 {
            descriptor - 0x80
        } else {
            descriptor
        };
        if self.take(usize::from(length))?[0] == 0 {
            return Err(Self::fail("nonCanonical"));
        }
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<(), String> {
        let start = self.cursor;
        let tag = self.byte()?;
        self.value_nodes += 1;
        if self.value_nodes > 8_193 {
            return Err(Self::fail("limitExceeded"));
        }
        match tag {
            0..=2 => {}
            3 | 6 => {
                let length = self.vu32()?;
                if self.cursor - start + length > 196_608 {
                    return Err(Self::fail("limitExceeded"));
                }
                let value = self.take(length)?;
                if tag == 3 {
                    std::str::from_utf8(value).map_err(|_| Self::fail("invalidUtf8"))?;
                }
            }
            4 => self.integer()?,
            5 => {
                let raw = u64::from_be_bytes(self.take(8)?.try_into().expect("eight bytes"));
                let is_nan = raw & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                    && raw & 0x000f_ffff_ffff_ffff != 0;
                if is_nan && raw != 0x7ff8_0000_0000_0000 {
                    return Err(Self::fail("nonCanonical"));
                }
            }
            7 => {
                let id = self.fixed(25)?.to_vec();
                self.touch(id)?;
            }
            8 => {
                if depth >= 16 {
                    return Err(Self::fail("limitExceeded"));
                }
                let count = self.vu32()?;
                if count > 8_192 || count > self.bytes.len() - self.cursor {
                    return Err(Self::fail(if count > 8_192 {
                        "limitExceeded"
                    } else {
                        "truncated"
                    }));
                }
                for _ in 0..count {
                    self.value(depth + 1)?;
                }
            }
            9 => {
                if depth >= 16 {
                    return Err(Self::fail("limitExceeded"));
                }
                let count = self.vu32()?;
                if count > 1_024 || count.saturating_mul(2) > self.bytes.len() - self.cursor {
                    return Err(Self::fail(if count > 1_024 {
                        "limitExceeded"
                    } else {
                        "truncated"
                    }));
                }
                let mut prior: Option<&[u8]> = None;
                for _ in 0..count {
                    let key = self.string(Some(1_024))?;
                    if prior.is_some_and(|prior| prior >= key) {
                        return Err(Self::fail("nonCanonical"));
                    }
                    prior = Some(key);
                    self.value(depth + 1)?;
                }
            }
            _ => return Err(Self::fail("unknownTag")),
        }
        if self.cursor - start > 196_608 {
            return Err(Self::fail("limitExceeded"));
        }
        Ok(())
    }

    fn scalar_list(&mut self) -> Result<usize, String> {
        let count = self.vu32()?;
        if count > 4_096 || self.referenced_ids.saturating_add(count) > 8_192 {
            return Err(Self::fail("limitExceeded"));
        }
        if count.saturating_mul(27) > self.bytes.len() - self.cursor {
            return Err(Self::fail("truncated"));
        }
        self.referenced_ids += count;
        let mut prior: Option<&[u8]> = None;
        for _ in 0..count {
            let id = self.fixed(27)?;
            if prior.is_some_and(|prior| prior >= id) {
                return Err(Self::fail("nonCanonical"));
            }
            prior = Some(id);
        }
        Ok(count)
    }

    fn operation(&mut self) -> Result<(), String> {
        let tag = self.byte()?;
        if tag == 0 {
            if self.byte()? > 6 {
                return Err(Self::fail("unknownTag"));
            }
            return Ok(());
        }
        if tag == 0x11 {
            self.fixed(24)?;
            if self.byte()? > 1 {
                return Err(Self::fail("nonCanonical"));
            }
            return Ok(());
        }
        if tag > 0x11 {
            return Err(Self::fail("unknownTag"));
        }
        self.address()?;
        match tag {
            1 | 3 | 4 => self.value(0),
            2 => self.integer(),
            5 => {
                self.string(Some(1_024))?;
                self.value(0)
            }
            6 => self.string(Some(1_024)).map(|_| ()),
            7 => {
                self.nullable(25)?;
                self.value(0)
            }
            8 => {
                self.fixed(25)?;
                self.nullable(25)
            }
            9 => self.fixed(25).map(|_| ()),
            10 => {
                self.nullable(27)?;
                let text = self.string(None)?;
                if text.is_empty() {
                    return Err(Self::fail("nonCanonical"));
                }
                let scalars = std::str::from_utf8(text)
                    .map_err(|_| Self::fail("invalidUtf8"))?
                    .chars()
                    .count();
                self.text_scalars = self.text_scalars.saturating_add(scalars);
                if scalars > 32_768 || self.text_scalars > 32_768 {
                    return Err(Self::fail("limitExceeded"));
                }
                Ok(())
            }
            11 => self.scalar_list().map(|_| ()),
            12 => {
                if self.scalar_list()? == 0 {
                    return Err(Self::fail("nonCanonical"));
                }
                self.string(Some(1_024))?;
                self.value(0)?;
                if self.byte()? > 3 {
                    return Err(Self::fail("unknownTag"));
                }
                Ok(())
            }
            13 => {
                if self.scalar_list()? == 0 {
                    return Err(Self::fail("nonCanonical"));
                }
                self.string(Some(1_024))?;
                if self.byte()? > 3 {
                    return Err(Self::fail("unknownTag"));
                }
                Ok(())
            }
            14 => {
                self.nullable(25)?;
                self.nullable(25)?;
                self.value(0)
            }
            15 => {
                self.fixed(25)?;
                self.nullable(25)?;
                self.nullable(25)
            }
            16 => self.fixed(25).map(|_| ()),
            _ => Err(Self::fail("unknownTag")),
        }
    }
}

fn lower_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    output
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    if value.is_empty()
        || !value.len().is_multiple_of(2)
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err("hex".into());
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).map_err(|_| "hex")?;
            u8::from_str_radix(text, 16).map_err(|_| "hex".into())
        })
        .collect()
}

fn lineage_key(kind: u8, body: &[u8]) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"convex-crdt/field-lineage-key/v1\0");
    digest.update([kind]);
    digest.update(
        u32::try_from(body.len())
            .expect("bounded lineage body")
            .to_be_bytes(),
    );
    digest.update(body);
    digest.finalize().into()
}

fn final_lineage_body(table: &str, row: &str, field: &str) -> Vec<u8> {
    let mut body = Vec::new();
    for value in [table, row, field] {
        body.extend_from_slice(
            &u32::try_from(value.len())
                .expect("bounded lineage string")
                .to_be_bytes(),
        );
        body.extend_from_slice(value.as_bytes());
    }
    body
}

fn validate_group(group: &[u8]) -> Result<(usize, [u8; 24], [u8; 8]), String> {
    let mut prelude = BodyReader::new(group);
    if prelude.take(4)? != b"CGRP" {
        return Err("group:invalidMagic".into());
    }
    if prelude.byte()? != 1 {
        return Err("group:unsupportedVersion".into());
    }
    let declared = usize::try_from(u32::from_be_bytes(
        prelude.take(4)?.try_into().expect("four bytes"),
    ))
    .map_err(|_| "group:declaredLengthMismatch")?;
    let group_id: [u8; 24] = prelude.fixed(24)?.try_into().expect("fixed group id");
    let epoch = prelude.take(8)?.try_into().expect("fixed epoch");
    prelude.take(32)?;
    let operations = usize::from(u16::from_be_bytes(
        prelude.take(2)?.try_into().expect("two bytes"),
    ));
    if declared != group.len() {
        return Err("group:declaredLengthMismatch".into());
    }
    if operations == 0 {
        return Err("group:emptyGroup".into());
    }
    if operations > 256 {
        return Err("group:limitExceeded".into());
    }
    if group.len() > 262_144 {
        return Err("group:limitExceeded".into());
    }
    let mut body = BodyReader::new(&group[prelude.cursor..]);
    for ordinal in 0..operations {
        let tag_at = body.cursor;
        body.operation()?;
        if group[prelude.cursor + tag_at] == 0 {
            let mut container_id = group_id.to_vec();
            container_id.push(u8::try_from(ordinal).expect("operation ordinal fits u8"));
            body.touch(container_id)?;
        }
    }
    if body.cursor != body.bytes.len() {
        return Err("group:trailingBytes".into());
    }
    Ok((operations, group_id, epoch))
}

pub(crate) fn decode_bundle(frame_hex: &str, limits: Limits) -> Result<Decoded, String> {
    let bytes = decode_hex(frame_hex)?;
    let mut reader = Reader::new(&bytes);
    if reader.take(4)? != b"CBND" {
        return Err("invalidMagic".into());
    }
    if reader.byte()? != 1 {
        return Err("unsupportedVersion".into());
    }
    let declared = reader.u32()?;
    if declared > limits.frame_bytes {
        return Err("limitExceeded".into());
    }
    if declared != bytes.len() {
        return Err("declaredLengthMismatch".into());
    }
    let count = reader.u16()?;
    if count == 0 {
        return Err("emptyBundle".into());
    }
    if count > limits.members {
        return Err("limitExceeded".into());
    }

    let mut members = Vec::with_capacity(count);
    let mut identities = BTreeMap::<([u8; 32], [u8; 24]), (usize, [u8; 32])>::new();
    let mut lineages = BTreeSet::new();
    let mut raw_group_bytes = 0_usize;
    let mut operation_total = 0_usize;
    for _ in 0..count {
        let tag = reader.byte()?;
        let key = match tag {
            0 => {
                let table = reader.text(limits.table_bytes)?;
                let row = reader.text(limits.hosted_row_id_bytes)?;
                let field = reader.text(limits.field_bytes)?;
                if table.is_empty() || row.is_empty() || field.is_empty() {
                    return Err("emptyLineagePart".into());
                }
                lineage_key(0, &final_lineage_body(&table, &row, &field))
            }
            1 => {
                let digest = reader.take(32)?;
                lineage_key(1, digest)
            }
            _ => return Err("unknownLineageTag".into()),
        };
        let group_length = reader.u32()?;
        raw_group_bytes = raw_group_bytes
            .checked_add(group_length)
            .ok_or("limitExceeded")?;
        if raw_group_bytes > limits.raw_group_bytes {
            return Err("limitExceeded".into());
        }
        let group = reader.take(group_length)?;
        let (operations, group_id, epoch) = validate_group(group)?;
        operation_total = operation_total
            .checked_add(operations)
            .ok_or("limitExceeded")?;
        if operation_total > limits.operations {
            return Err("limitExceeded".into());
        }
        lineages.insert(key);
        if lineages.len() > limits.field_lineages {
            return Err("limitExceeded".into());
        }
        let group_digest: [u8; 32] = Sha256::digest(group).into();
        if let Some(previous) = identities.insert((key, group_id), (group_length, group_digest)) {
            return Err(if previous == (group_length, group_digest) {
                "duplicateMember"
            } else {
                "identityConflict"
            }
            .into());
        }
        let mut scope = Vec::with_capacity(40);
        scope.extend_from_slice(&key);
        scope.extend_from_slice(&epoch);
        members.push(Member {
            lineage_key_hex: lower_hex(&key),
            scope_hex: lower_hex(&scope),
            group_id_hex: lower_hex(&group_id),
            group_bytes: group_length,
            operations,
        });
    }
    if reader.cursor != bytes.len() {
        return Err("trailingBytes".into());
    }
    let mut fingerprint = Sha256::new();
    fingerprint.update(b"convex-crdt/bundle-fingerprint/v1\0");
    fingerprint.update(
        u32::try_from(bytes.len())
            .expect("frame is bounded below u32")
            .to_be_bytes(),
    );
    fingerprint.update(&bytes);
    Ok(Decoded {
        fingerprint_hex: lower_hex(&fingerprint.finalize()),
        members,
    })
}

fn encode_vu32(mut value: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let mut byte = u8::try_from(value & 0x7f).expect("seven-bit value");
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        bytes.push(byte);
        if value == 0 {
            return bytes;
        }
    }
}

/// Builds the exact canonical one-member frame used to exercise the per-group admission edge.
pub(crate) fn build_per_group_boundary_frame(
    test_case: &PerGroupBoundaryCase,
) -> Result<String, String> {
    let counter = test_case
        .counter
        .parse::<u64>()
        .map_err(|error| format!("invalid boundary counter: {error}"))?;
    let payload_bytes = test_case
        .group_bytes
        .checked_sub(75 + 12)
        .ok_or("invalid boundary group size")?;
    let left_payload = payload_bytes / 2;
    let right_payload = payload_bytes - left_payload;
    let operation = |length: usize| -> Result<Vec<u8>, String> {
        let length_u32 = u32::try_from(length).map_err(|_| "boundary payload too large")?;
        let mut operation = vec![1, 0, 6];
        operation.extend(encode_vu32(length_u32));
        operation.resize(operation.len() + length, 0);
        Ok(operation)
    };
    let mut body = operation(left_payload)?;
    body.extend(operation(right_payload)?);

    let group_length = u32::try_from(75 + body.len()).map_err(|_| "boundary group too large")?;
    let mut group = vec![0_u8; 75];
    group[..4].copy_from_slice(b"CGRP");
    group[4] = 1;
    group[5..9].copy_from_slice(&group_length.to_be_bytes());
    group[24] = 1;
    group[25..33].copy_from_slice(&counter.to_be_bytes());
    group[41..73].fill(0x42);
    group[73..75].copy_from_slice(&2_u16.to_be_bytes());
    group.extend(body);
    if group.len() != test_case.group_bytes {
        return Err("boundary group construction mismatch".into());
    }

    let mut member = vec![1];
    member.extend([0_u8; 32]);
    member.extend(group_length.to_be_bytes());
    member.extend(group);
    let frame_length = u32::try_from(11 + member.len()).map_err(|_| "boundary frame too large")?;
    let mut frame = b"CBND".to_vec();
    frame.push(1);
    frame.extend(frame_length.to_be_bytes());
    frame.extend(1_u16.to_be_bytes());
    frame.extend(member);
    Ok(lower_hex(&frame))
}
