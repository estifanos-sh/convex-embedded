//! docs/spec/runtime/icu.yaml, Flattened

use std::marker::PhantomData;

use crate::ffi::{Lazy, Owned, Status, UBool, UChar, opaque};
use crate::{Error, Writer, check, failed};

opaque!(UConstrainedFieldPosition, UFormattedValue);

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn ucfpos_open(status: *mut Status) -> *mut UConstrainedFieldPosition;
    fn ucfpos_reset(position: *mut UConstrainedFieldPosition, status: *mut Status);
    fn ucfpos_close(position: *mut UConstrainedFieldPosition);
    fn ucfpos_constrainCategory(
        position: *mut UConstrainedFieldPosition,
        category: i32,
        status: *mut Status,
    );
    fn ucfpos_getCategory(position: *const UConstrainedFieldPosition, status: *mut Status) -> i32;
    fn ucfpos_getField(position: *const UConstrainedFieldPosition, status: *mut Status) -> i32;
    fn ucfpos_getIndexes(
        position: *const UConstrainedFieldPosition,
        start: *mut i32,
        limit: *mut i32,
        status: *mut Status,
    );
    fn ufmtval_getString(
        value: *const UFormattedValue,
        length: *mut i32,
        status: *mut Status,
    ) -> *const UChar;
    fn ufmtval_nextPosition(
        value: *const UFormattedValue,
        position: *mut UConstrainedFieldPosition,
        status: *mut Status,
    ) -> UBool;
}

/// docs/spec/runtime/icu.yaml, Owned
#[derive(Clone, Copy)]
pub(crate) struct Formatted<'r>(*const UFormattedValue, PhantomData<&'r ()>);

impl<'r> Formatted<'r> {
    /// # Safety
    /// docs/spec/runtime/icu.yaml, Owned
    pub(crate) const unsafe fn new(value: *const UFormattedValue) -> Self {
        Self(value, PhantomData)
    }

    /// docs/spec/runtime/icu.yaml, Owned
    pub(crate) fn text(self) -> Result<&'r [UChar], Error> {
        let mut status = 0;
        let mut length = 0;
        // SAFETY: docs/spec/runtime/icu.yaml, Owned
        let text = unsafe { ufmtval_getString(self.0, &raw mut length, &raw mut status) };
        check(status)?;
        match usize::try_from(length) {
            Ok(length) if length > 0 && !text.is_null() => {
                // SAFETY: docs/spec/runtime/icu.yaml, Owned
                Ok(unsafe { std::slice::from_raw_parts(text, length) })
            }
            _ => Ok(&[]),
        }
    }
}

/// docs/spec/runtime/icu.yaml, Flattened
#[derive(Clone, Copy)]
pub(crate) struct Span {
    pub(crate) field: i32,
    pub(crate) start: i32,
    pub(crate) limit: i32,
}

impl Span {
    /// docs/spec/runtime/icu.yaml, Flattened
    pub(crate) fn of(self, text: &[UChar]) -> &[UChar] {
        let start = usize::try_from(self.start).unwrap_or(0);
        let limit = usize::try_from(self.limit).unwrap_or(0);
        text.get(start..limit).unwrap_or_default()
    }

    const fn within(self, (start, limit): (i32, i32)) -> bool {
        start <= self.start && self.limit <= limit
    }
}

/// docs/spec/runtime/icu.yaml, Flattened
#[derive(Clone, Copy)]
pub(crate) struct Ranges {
    category: i32,
    ends: [(i32, i32); 2],
}

impl Ranges {
    pub(crate) const fn new(category: i32) -> Self {
        Self {
            category,
            ends: [(0, 0); 2],
        }
    }

    fn source(&self, part: Span) -> &'static [u8] {
        let [start, end] = self.ends;
        if part.within(start) {
            b"startRange"
        } else if part.within(end) {
            b"endRange"
        } else {
            b"shared"
        }
    }
}

/// docs/spec/runtime/icu.yaml, Flattened
pub(crate) struct Fields {
    position: Lazy<(), Owned<UConstrainedFieldPosition>>,
    regions: Vec<Span>,
    stack: Vec<Span>,
    parts: Vec<Span>,
}

impl Fields {
    pub(crate) const fn new() -> Self {
        Self {
            position: Lazy::Unmade(()),
            regions: Vec::new(),
            stack: Vec::new(),
            parts: Vec::new(),
        }
    }

    /// docs/spec/runtime/icu.yaml, Flattened
    fn each(
        &mut self,
        value: Formatted<'_>,
        category: Option<i32>,
        each: &mut dyn FnMut(i32, Span),
    ) -> Result<(), Error> {
        let position = self
            .position
            .get(|()| {
                // SAFETY: docs/spec/runtime/icu.yaml, Called
                Owned::opened(ucfpos_close, |status| unsafe { ucfpos_open(status) })
            })?
            .ptr();
        let mut status = 0;
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        unsafe { ucfpos_reset(position, &raw mut status) };
        if let Some(category) = category {
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            unsafe { ucfpos_constrainCategory(position, category, &raw mut status) };
        }
        // SAFETY: docs/spec/runtime/icu.yaml, Called
        while unsafe { ufmtval_nextPosition(value.0, position, &raw mut status) } != 0 {
            let (mut start, mut limit) = (0, 0);
            // SAFETY: docs/spec/runtime/icu.yaml, Called
            let (category, field) = unsafe {
                ucfpos_getIndexes(position, &raw mut start, &raw mut limit, &raw mut status);
                (
                    ucfpos_getCategory(position, &raw mut status),
                    ucfpos_getField(position, &raw mut status),
                )
            };
            each(
                category,
                Span {
                    field,
                    start,
                    limit,
                },
            );
        }
        check(status)
    }

    /// docs/spec/runtime/icu.yaml, Flattened
    pub(crate) fn parts(
        &mut self,
        value: Formatted<'_>,
        text: &[UChar],
        category: Option<i32>,
        mut ranges: Option<&mut Ranges>,
    ) -> Result<&[Span], Error> {
        let mut regions = std::mem::take(&mut self.regions);
        regions.clear();
        regions.push(Span {
            field: -1,
            start: 0,
            limit: i32::try_from(text.len()).map_err(|_| failed(-1))?,
        });
        let constraint = category.filter(|_| ranges.is_none());
        let walked = self.each(
            value,
            constraint,
            &mut |found, span| match ranges.as_deref_mut() {
                Some(ranges) if ranges.category == found => {
                    if let Some(end) = usize::try_from(span.field)
                        .ok()
                        .and_then(|at| ranges.ends.get_mut(at))
                    {
                        *end = (span.start, span.limit);
                    }
                }
                _ if category.is_none_or(|kept| kept == found) => regions.push(span),
                _ => {}
            },
        );
        self.regions = regions;
        walked?;
        flatten(&mut self.regions, &mut self.stack, &mut self.parts);
        Ok(&self.parts)
    }

    /// docs/spec/runtime/icu.yaml, Flattened
    pub(crate) fn flattened(&mut self, length: i32, spans: impl Iterator<Item = Span>) -> &[Span] {
        self.regions.clear();
        self.regions.push(Span {
            field: -1,
            start: 0,
            limit: length,
        });
        self.regions.extend(spans);
        flatten(&mut self.regions, &mut self.stack, &mut self.parts);
        &self.parts
    }
}

/// docs/spec/runtime/icu.yaml, Flattened
fn flatten(regions: &mut [Span], stack: &mut Vec<Span>, out: &mut Vec<Span>) {
    out.clear();
    stack.clear();
    regions.sort_unstable_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(b.limit.cmp(&a.limit))
            .then(a.field.cmp(&b.field))
    });
    let Some(&first) = regions.first() else {
        return;
    };
    stack.push(first);
    let mut top = first;
    let mut next = 1;
    let size = top.limit;
    let mut climber = 0;
    while climber < size {
        let begin = regions.get(next).map_or(size, |region| region.start);
        if climber < begin {
            while top.limit < begin {
                if climber < top.limit {
                    out.push(Span {
                        field: top.field,
                        start: climber,
                        limit: top.limit,
                    });
                    climber = top.limit;
                }
                stack.pop();
                let Some(&found) = stack.last() else {
                    return;
                };
                top = found;
            }
            if climber < begin {
                out.push(Span {
                    field: top.field,
                    start: climber,
                    limit: begin,
                });
                climber = begin;
            }
        }
        if let Some(&region) = regions.get(next) {
            stack.push(region);
            top = region;
            next += 1;
        }
    }
}

/// docs/spec/runtime/icu.yaml, Flattened
pub(crate) fn emit(
    out: &mut Writer<'_>,
    text: &[UChar],
    parts: &[Span],
    ranges: Option<&Ranges>,
    each: &mut dyn FnMut(&mut Writer<'_>, Span, &[UChar]),
) {
    for &part in parts {
        each(out, part, part.of(text));
        if let Some(ranges) = ranges {
            out.text(ranges.source(part));
        }
    }
}
