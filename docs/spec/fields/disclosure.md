# Disclosure

What a run's reads of collaborative fields disclose, and how a device holds it. A replicated function
declares nothing: what its handler reads, it discloses.

## Accessors

On both sides (`Disclosure`, `src/schema/disclosure.ts`) a handler's row holds collaborative fields
as accessors until first read, then data properties: a property read, spread, `JSON.stringify`,
`structuredClone` or the returned row reads what it touches, the first read recording and building
the field, the handler running once.

## Keys

An `in` test or key enumeration builds nothing: the store answers each row's optional fields with the
read (`unbuilt`), for every row answered together, before any is handed out.

## Failed

A run failing on a field the device lacks still read it, by handler or returned row, so its watch
reruns when the field lands.

## Device

A device first read builds the field in one store read on the calling thread, for every row answered
with it that holds it unread (a page's, a search's); a row gone since reads as the run found it.

## Deployment

A mutation's row carries every field's `B`, one call a read batch; a query's the rendered head of
each field its run builds: its page's last run's reads (`built`), the run before's for a later tiling
piece (a pending piece keeping them), every declared field on a page's first run.

## Again

On the deployment a first read of an unbuilt field ends the run, which reruns with it built, reading
up to there as the run before did, its one `paginate` included; on the device a run reruns only where
the store moved under a search's handed-out rows (`Disclosure.stale`, `search/consistency.md`,
Rerank).

## Lazy

An unread field is never built and replicates as a lazy manifest, so its edits rerun nothing and a
page's work does not grow with it; no run counts a read field empty.

## Capability

A page discloses `{seq, cap}` for each field its run reads (`cap(I, F, s)`, the deployment's keyed
seal of identity, field and seq); a feed or snapshot answers only that field's capability at or past
the log's floor.

## Zero

A seq-0 field, unstarted included, is its kind's empty value (a field starts in its first write's
transaction), so every page of its row discloses it, read or not, without `cap` until the first
field to start makes the deployment's secret. The device holds it empty, pins it at 0 (a base-0
record merges with the log a pin keeps), and follows its feed, which answers nothing until the field
starts, only while a record of it drains; the field's start reruns every such page.

## Started

Once started, a page not reading it discloses it lazily and the device drops what it held, page-less,
inserted or pre-reopen included, never reading it empty.

## Follow

A push answers each merged or Head'ed record with `{seq, cap}` for every field it writes (`follow`),
sealed at the write's seq, so the push reads nothing a sequencer batch writes; the replica follows
and pins it until the record resolves, then releases it unless a held page discloses it. A push
mints the secret, sealing fields held unsealed.

## Loaded

Disclosed fields load as their rows land, following feeds from the held seq; a head snapshot
installs only for one the device holds nothing of, never one it created. An undisclosed field is held
only as its manifest.

## Manifest

A query reading a manifest-only field loads while connected, its page disclosing it (a call is a
watch's first answer); offline it is refused `EMBEDDED_FIELD_PENDING`.

## Forwarded

A mutation reading or writing a manifest-only field, blind `patch` included, commits and records
nothing, no page authorizing its history: reachable, the deployment runs it; offline,
`EMBEDDED_FIELD_PENDING`.

## Landing

A mutation on a disclosed field not yet landed commits nothing and, while reachable, reruns when the
feed answer or snapshot lands or reachability moves; unreachable, `EMBEDDED_FIELD_PENDING`.

## Behind

Mutations called after a waiting one run behind it, in order.

## Whole

A mutation, which cannot rerun, builds every field of a row it reads (not one it only patches), its
record naming each read seq, which the deployment reads as `B`.
