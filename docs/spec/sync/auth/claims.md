# Claims

Which provider the one session authenticates for. The tabs of an origin share a store and partition;
each client (a page's runner in the leader, or a host's one client) has its own provider.

## Holder

The session authenticates for one provider, the one the core judges holds it among replicating
clients with a source; a new holder or source moves it on in place, every `Effect::Auth` names it,
and a replaced source's reads are let go, a host answering only from the current source.

## Fresh

A `set`, a `clear`, or the source a page carries to a new leader after holding the session before a
failover or worker replacement, takes the session.

## Carried

Another carried source ranks `served` where the store holds its identity, lower otherwise, takes the
session only from a claim of no higher rank, and never lowers one it holds.

## Latest

Within a rank the latest set taken wins, never by provider number; claims stay ranked, so judging
never walks every client.

## None

A session no provider holds runs under none while the store holds an identity, so a leader never
authenticates as its own page.

## Leaves

A leaving client's claim goes in the step that judges the next holder; the last replicating client
leaving stops replication.

## Reported

The holder is reported (`Effect::Holder`) and the leader tells every page, so an attaching page learns
it, and after a failover the holding page, or one of the store's identity, holds it again.

## Served

Every move rejudges every provider; a client that set or cleared a source runs only while the store
holds its identity, its watches loading otherwise.

## Browser

The worker's session takes tokens from the holding page's latest source, authenticating in place when
holder or source changes and ending only when that identity moves the partition.
