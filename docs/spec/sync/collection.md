# Collection

What the deployment collects of a replica's pages, and of everything when a contract rotates.

## Pages

A page's stale generations (`rows.prune`) and a retired epoch's or replica's pages (`Collection`) are
collected in metered slices, members forgotten with them.

## Reset

A wire contract's rotation (sync/reset.md, Cleared) collects every table: slices delete every
field's state, every replica's pins, holds, pages and admission and every pass's marker, heads first,
and nothing runs on what they leave until the last stamps the state current.

## Unwaited

The reset waits for nothing: no device of the old contract is admitted once the release lands.
