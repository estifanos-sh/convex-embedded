//! A formatted value's text and the fields ICU marks in it (`UFormattedValue`), and V8's
//! flattening of nested fields into parts.

use std::marker::PhantomData;

use crate::{check, failed, opaque, Error, Owned, Status, UBool, UChar};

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

/// A formatted value inside a result borrowed for `'r`: its text lives as long as the borrow.
#[derive(Clone, Copy)]
pub(crate) struct Formatted<'r>(*const UFormattedValue, PhantomData<&'r ()>);

impl<'r> Formatted<'r> {
    /// # Safety
    /// `value` is the formatted value of a result the caller holds borrowed for `'r`, which
    /// nothing formats into again before the borrow ends.
    pub(crate) const unsafe fn new(value: *const UFormattedValue) -> Self {
        Self(value, PhantomData)
    }

    /// The formatted string.
    pub(crate) fn text(self) -> Result<&'r [UChar], Error> {
        let mut status = 0;
        let mut length = 0;
        // SAFETY: the value is live for `'r`, and so is the text it answers (`new`).
        let text = unsafe { ufmtval_getString(self.0, &raw mut length, &raw mut status) };
        check(status)?;
        match usize::try_from(length) {
            Ok(length) if length > 0 && !text.is_null() => {
                // SAFETY: ICU answered `length` units at `text`, live for `'r` as above.
                Ok(unsafe { std::slice::from_raw_parts(text, length) })
            }
            _ => Ok(&[]),
        }
    }
}

/// A field of a formatted string: its id and the code units it covers.
#[derive(Clone, Copy)]
pub(crate) struct Span {
    pub(crate) field: i32,
    pub(crate) start: i32,
    pub(crate) limit: i32,
}

impl Span {
    /// The units of `text` the span covers.
    pub(crate) fn of(self, text: &[UChar]) -> &[UChar] {
        let start = usize::try_from(self.start).unwrap_or(0);
        let limit = usize::try_from(self.limit).unwrap_or(0);
        text.get(start..limit).unwrap_or_default()
    }

    pub(crate) const fn within(self, (start, limit): (i32, i32)) -> bool {
        start <= self.start && self.limit <= limit
    }
}

/// A walk over formatted values' fields with what flattening them reuses from call to call, one
/// per service.
/// The spans a walk found, and the two sources' first and last indexes.
type Walked<'a> = (&'a [Span], [(i32, i32); 2]);

pub(crate) struct Fields {
    position: Option<Owned<UConstrainedFieldPosition>>,
    /// Spans a walk collects, reused from call to call.
    pub(crate) regions: Vec<Span>,
    stack: Vec<usize>,
    parts: Vec<Span>,
}

impl Fields {
    pub(crate) const fn new() -> Self {
        Self {
            position: None,
            regions: Vec::new(),
            stack: Vec::new(),
            parts: Vec::new(),
        }
    }

    fn position(&mut self) -> Result<*mut UConstrainedFieldPosition, Error> {
        if let Some(position) = &self.position {
            return Ok(position.ptr());
        }
        let mut status = 0;
        // SAFETY: ICU answers a new position or a failed status.
        let made = unsafe { ucfpos_open(&raw mut status) };
        Ok(self
            .position
            .insert(Owned::new(made, status, ucfpos_close)?)
            .ptr())
    }

    /// Each field of `value` in `category` (or every category, where none), as its category and
    /// span.
    pub(crate) fn each(
        &mut self,
        value: Formatted<'_>,
        category: Option<i32>,
        mut each: impl FnMut(i32, Span),
    ) -> Result<(), Error> {
        let position = self.position()?;
        let mut status = 0;
        // SAFETY: the position is this walk's own.
        unsafe { ucfpos_reset(position, &raw mut status) };
        if let Some(category) = category {
            // SAFETY: as above.
            unsafe { ucfpos_constrainCategory(position, category, &raw mut status) };
        }
        // SAFETY: the value is live (`Formatted`) and the position is this walk's own.
        while unsafe { ufmtval_nextPosition(value.0, position, &raw mut status) } != 0 {
            let (mut start, mut limit) = (0, 0);
            // SAFETY: the position holds the field the walk just reached.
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

    /// `FlattenRegionsToParts` over the fields of `value` in `category` (every category where
    /// none), the fields of `spans` apart (fields 0 and 1, the two ends of a range): the run of
    /// innermost fields covering `text`, field -1 for what no field covers.
    pub(crate) fn parts(
        &mut self,
        value: Formatted<'_>,
        text: &[UChar],
        category: Option<i32>,
        spans: Option<i32>,
    ) -> Result<Walked<'_>, Error> {
        let mut ends = [(0, 0); 2];
        let mut regions = std::mem::take(&mut self.regions);
        regions.clear();
        regions.push(Span {
            field: -1,
            start: 0,
            limit: i32::try_from(text.len()).map_err(|_| failed(-1))?,
        });
        let constraint = if spans.is_none() { category } else { None };
        let walked = self.each(value, constraint, |found, span| {
            if Some(found) == spans {
                if let Some(end) = usize::try_from(span.field)
                    .ok()
                    .and_then(|at| ends.get_mut(at))
                {
                    *end = (span.start, span.limit);
                }
            } else if category.is_none_or(|kept| kept == found) {
                regions.push(span);
            }
        });
        self.regions = regions;
        walked?;
        flatten(&mut self.regions, &mut self.stack, &mut self.parts);
        Ok((&self.parts, ends))
    }
}

impl Fields {
    /// The run of innermost fields covering a text of `length` units, of the spans `collect`
    /// pushes; field -1 for what no span covers.
    pub(crate) fn flattened(
        &mut self,
        length: i32,
        collect: impl FnOnce(&mut Vec<Span>),
    ) -> &[Span] {
        self.regions.clear();
        self.regions.push(Span {
            field: -1,
            start: 0,
            limit: length,
        });
        collect(&mut self.regions);
        flatten(&mut self.regions, &mut self.stack, &mut self.parts);
        &self.parts
    }
}

/// Nested field spans (the first covering the whole string) as the run of innermost fields they
/// cover, into `out`.
pub(crate) fn flatten(regions: &mut [Span], stack: &mut Vec<usize>, out: &mut Vec<Span>) {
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
    stack.push(0);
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
                let Some(&found) = stack.last().and_then(|&at| regions.get(at)) else {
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
            stack.push(next);
            top = region;
            next += 1;
        }
    }
}
