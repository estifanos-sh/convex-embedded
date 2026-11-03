# Tables

An app row holds only its declared fields; every piece of protocol state lives in the component.

## Protocol

The component holds each collaborative field's head, manifest, log and versions by `fieldRef`, the lineage id of
a row a replica inserted offline, each replica's admission row, and the pages each replica holds.

## Schema

No app table's schema gains a field; the application's schema gains only `embeddedSearch_<table>`
(storage/component/searched.md).

## Snapshots

A snapshot hold (`snapshots`) is one a replica and field, each open replacing the last, so a retried
or abandoned open pins collection no further than the newest.

## Contract

The component's state is one wire contract's: a rotation clears all of it but each row's lineage and
each field's value, which it places again (sync/reset.md, Kept, Restored), so no other state one
contract wrote is read by another's code. The wire contract's identity digests the component's
tables as their schema declares them, so a change of their layout rotates it.
