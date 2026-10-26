# Disclosure

A replicated function declares nothing about the collaborative fields it reads: what its handler
reads is what it discloses. A field is built on first read, by one rule on the device and the
deployment (`Disclosure`, `src/schema/disclosure.ts`): each row a query's handler receives is a
plain object whose collaborative fields are accessors until their first read and data properties
after it, so a property read, a spread, `JSON.stringify`, `structuredClone` and the row returned
each read the fields they touch, and see what a plain row holding them would. An `in` test or an
enumeration of the row's keys reads only which fields the row holds, which no field's value
decides, and builds none; which optional ones each row holds the store answers with the read
itself, for every row it answered together (`unbuilt`, beside the read's rows), before any is
handed out. A first read records the field as read and builds it; the handler runs
once. A run that fails on a field the device has not caught up on still read it, whether its handler
read it or the row it returned, so its watch runs again when the field lands. On the device that read builds the field from the store on the calling thread, in one read,
in every row the store answered with it that holds it unread (a page's rows, a search's), so a
page whose rows the handler reads costs one read of the store, not one a row; a row gone since the
run read it reads as the run found it. On the deployment a mutation's row carries every field's
`B`, one call a read batch, and a query's row the rendered value at its head of each field its run
builds: those its page's last run read (`built`, kept on the page), those the run before it read
for a piece of a tiling past its first (a pending piece keeping them as its `built`), every field
it declares for the first run of a page no record holds. The deployment has no store to read on the calling thread, so a first read of a
field its run did not build ends the run, which goes again with that field built: up to the read it
reads what the run before it read, its one paginated read the one that run took, so a handler may
branch on a collaborative value before it paginates. On the device a run goes again only where the
store moved under a search's rows it had already handed out (`Disclosure.stale`, "Search"). Every page run
builds the fields it reads; none counts rows with its fields read as empty. A field no run reads is never built and replicates as a lazy manifest, so its edits never
re-run the query, and a list page's work does not grow with the fields it never reads. Disclosure is the field's authorization: a page discloses `{seq, cap}` for
each field its run reads (`cap(I, F, s)`, the deployment's keyed seal of the caller's identity, the
field and the seq), and a field's feed and snapshot answer only a caller showing a capability of
that field at or past the log's floor, so a field the application's queries withhold never reaches
a device. A field at seq 0, one no write has started included, holds its kind's empty value (the write
that starts a field is placed in the transaction that starts it, "Fields", so no committed write
stands behind a field at seq 0), which
discloses nothing the schema does not, so every page holding its row discloses it at seq 0, read or
not (with no `cap` while the deployment holds no secret, which the first field to start makes): the
device holds it empty, as it holds a field of a row it inserts, and pins it at seq 0 as at any seq
(a record on base 0 merges only with the field's log since its start, which only a pin keeps), and
follows its feed, which answers nothing until the field starts, only while a record of it drains,
since its start runs every such page again. Once it starts, a page whose run does not read it
discloses it lazily again, and the device drops what it held of it (one it holds with no page
behind it, of a row it inserted or from before it reopened, included), so it is never read as the
empty value it held. A replica's own write authorizes it too: a push answers each merged or
Head'ed record with `{seq, cap}` for every field the record writes (`follow`), sealed at the seq
the write stands on, so the push reads nothing a sequencer batch writes, and the replica
follows that field's feed under it, and pins it, until the record resolves, then releases it if no
held page discloses it, so a record in a field no page reads never stalls the replica's pushes (a
push mints the deployment's secret, so a field the device held unsealed is sealed by its first). A
device loads every field its pages disclose as the rows land, and holds
a field no held page discloses only as its manifest, never as its empty value: a query or watch
reading it loads while connected, its own page disclosing the field, and answers once it lands
(a query call is the first answer of a watch the core opens for it, on every host);
offline it is refused `EMBEDDED_FIELD_PENDING`; and a mutation reading or writing it, a blind
`patch` included, commits and records nothing on the device, since no page authorizes its history
and its record would stand on a state the device never held: while the deployment is reachable the
call goes to the deployment, which reads the field's value, and answers what it answers ("Settlement",
a refusal online), so online it is never refused; offline it is refused `EMBEDDED_FIELD_PENDING`. A
field a held page discloses that has not landed yet (the page's row lands before the field's state
does) is waited for, never refused, while the deployment is reachable: a mutation reading or
writing it commits and records nothing, runs again once the field lands (an event: the feed's
answer or the snapshot that installs it, or reachability moving), and every mutation called after
it runs behind it, in order, as Convex runs one client's mutations; offline, or once the
deployment is unreachable, it is refused `EMBEDDED_FIELD_PENDING`. A field a held page discloses
is always loaded: its feed is followed from the seq the device holds, and a snapshot of the head
is installed only for one the device holds nothing of, never for one it created, whose log it
holds from its start. A mutation cannot run twice without discarding its effects, so it
builds every field of a row it reads (never of a row it only patches); a device's record names the
seq it read each one at, which its run on the deployment reads as `B`.
