# Fields

The bounds of a collaborative value, a record, its log row and a feed answer.

## Fits

A value a write leaves holds at most 1024 fields an object, 8192 items an array and 1 MiB of JSON as
rendered (items and nodes with `_id` and `children`), measured in both languages as
`JSON.stringify(convexToJson(value))` (int64 `{"$integer":…}`, bytes `{"$bytes":…}`, a non-JSON float
`{"$float":…}`); a write past one is `limitExceeded` and lands nothing, on the device and in the
deployment's compile. Only writes are measured, so a merge past a bound renders.

## Counter

A record whose counter or clock would pass 2^53 − 1 is `limitExceeded`.

## Logged

A record's write of a field is one row of its batch's log page, one Convex document: its entry (ops
placed, none larger than their edits) and edits, a text's inserted text held once in the entry. A
write whose row, every key and envelope counted, could pass `documentBytes` alone on a page is
`limitExceeded`, checked by `Logged` in both languages on authoring and on the deployment's compile
of a run or hosted write, before `fits` (ASCII plain text passes to 1,048,075 characters).

## Batch

A batch places records while its log page fits `documentBytes`, its drops' runs cut to the room
left; a first record still over it (only a split interval can be) is refused as a Head writing
nothing.

## Feed

A feed answers whole log pages, the first always, more while the answer stays within the entries
asked, one Convex array (`arrayItems`), twice its bytes within 16 MiB (`functionResultBytes`), and
the meter can read another.
