# Documents

A row is one Convex document under Convex's limits, measured Convex's way (`fits` bounds only the
projection); a device write or hosted replicated mutation whose row crosses one is
`EMBEDDED_INVALID_ARGUMENT` with Convex's text and writes nothing.

## Document

| Bound   | Limit                                                                                                                                                                                                       |
| ------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Size    | 1 MiB by `getDocumentSize` and `size.rs` (a marker per scalar, 9 bytes a number or int64, text and bytes length plus 2, a field its UTF-8 name plus 1), `_creationTime` and the deployment's `_id` included |
| Fields  | 1,024 top-level, `_id` and `_creationTime` among them; no other starting with `_`                                                                                                                           |
| Nesting | 16 levels; any other value (arguments in their one array, a return) 64                                                                                                                                      |
| Keys    | at most 1,024 characters, no leading `$`, non-control ASCII (`validateObjectField`)                                                                                                                         |

## Learned

A hosted id is as long as its table's number (31 to 37 characters). The device keeps per table the
number the latest snapshot's rows showed (a row at snapshot `at` shows the incarnation live then) and
measures its rows with that length, offline too, learning only tables it touches with no handshake;
an older snapshot's row never replaces it and a reference never counts, so a recreated table measures
right from its first new row.

## Shortest

Before a table's first answered row, and for a device table, the shortest id is used, which never
refuses what the deployment accepts; a hosted insert reads its table's first row when the bound
depends on it.
