# Watches

What a watched query or a query call answers.

## Online

While connected, a hosted watch answers only once the deployment's copy of what it reads has landed,
`undefined` until then.

## Connected

A replicating device is connected until replication reports `offline`, `error` or `closed`, since no
earlier event says the deployment is out of reach.

## Offline

Offline, a watch answers from the store, then the device's whole truth; a local-only query always
does.

## Mismatch

On `EMBEDDED_PROTOCOL_MISMATCH` every hosted watch, and every watch, call and mutation of the
deployment's own, answers that error, never the store's rows, until an identity is accepted.

## Call

A query call answers with the first answer of a watch opened for it, so online it loads until the
deployment's copy lands, even for a row never held.

## Throws

A run that throws waits as one that returns: online, it answers the deployment's copy once that
lands, as a run that returned does, and its error only when the deployment refuses the query, since
a row the run read outside the copy (one the deployment deleted that a query the device still holds
lists) is no stand-in for it.

## OwnWrites

A device's own write reads back at once, online and offline, as a Convex optimistic update does; a
run reads ahead every field it read (`Read::Ahead`) in one `read` call.

## Pending

A row counts as changed while a write of this device to it is pending, whatever value it left, as
Convex invalidates a read on any write to the document it read.

## Overlay

A run that read such a row, a field with this replica's unplaced record, or its own insert answers
over the deployment's copy and refusal, whether it builds a value around the row, reads what the store
cannot answer whole, or is a query the deployment refused that the write lets return; it shows an edit
only where its output's bytes differ.

## Settled

Once a write settles no older answer replaces it: a watch's answer, or an open's or re-run's read,
from before the push's commit is taken up only once results reach that commit.

## Stale

A read whose hold is answered after the push is as old: a re-run's page keeps its answer and is read
whole again, and an open holds none of its pages, closes those the hold registered and opens again,
loading online and answered by the store offline meanwhile.

## Writer

Each such read again follows one push answered in the round trip before it, so a writer pushing
every round trip delays the page until its writes pause.

## Readback

Reading a retained result back asks the store only of the rows this device's writes reached since
the last read back and of its pending edits, decoding the value once.

## Refused

A page the deployment refuses reports it once and is asked again, never on a clock, only when its
watch would run again: what the run read changes, or a push changes the deployment's functions.

## Loads

A refused page keeps its rows, files and fields with its part cleared, so its query loads and its
next rows are read whole; the session's other work goes on.

## RefusalCodes

A run past Convex's limits (`PAGE_LIMITS`, nested calls included) reports `EMBEDDED_INADMISSIBLE`
`limitExceeded` with Convex's text, another Embedded error its own code, and another application
error Convex's redaction under `EMBEDDED_REPLICATION`.

## Thrown

An application's `ConvexError` reports as Convex's client throws the hosted query's (`[CONVEX
Q(<path>)] Server Error` and `Called by client`), its `data` the thrown value travelling as its
Convex JSON text, dropped where no Convex value within Convex's bounds, and `limitExceeded` instead
past Convex's result limit, one budget with the pages' rows, so the call never fails.

## Unplaced

A query the deployment does not place as replicated reports `EMBEDDED_INVALID_ARGUMENT` with Convex's
text for a missing function, else `EMBEDDED_UNSUPPORTED`, never failing the call carrying it.

## StoreRefused

A page the store refuses after one whole re-read (a table or shape its bundle does not place, a
payload the protocol does not allow) stays held with its part cleared, so its query loads, keeping
its rows, files and fields, and its watch reports the refusal once, since no change of the store can
make it holdable.

## Reread

It is read whole again only when its watch answers other than what the store refused (an answer at
the base it left, changing nothing, is taken up as nothing), the session reconnects, which runs every
query again as Convex's client does, or the store reopens, holding it at no base; a write of it
carrying no row is the store's own failure.

## Fan

The core runs one watch per provider and query request on every host, whatever its subscribers,
reading the deployment's copy while any asks for it and closing with the last; one waiting for an
install to route opens with the scope of the subscribers it has by then.

## Joined

A subscriber asking for the deployment's copy that joins a store-only watch is handed loading, and
the next answer goes whole to every subscriber.

## Publish

Each answer leaves as one publication naming its subscribers, after every earlier commit's answers
and before the settlement of any write that changed it, so hosts check nothing for staleness.

## Urls

A publication holds the local URLs of the files it names until each subscriber was handed it or
closed, and gives up those no subscriber then holds.

## Edits

A publication carries edits from the last published answer (objects by field, strings by common
prefix and suffix in UTF-16 units, arrays by the same window, those of differing length by `_id`,
any other value set when it differs, a file URL whole); a first answer, a subscriber's first or a
new root goes whole. An edit names where its payload stands in the new answer.

## Hosts

Swift and Kotlin hand each subscriber the whole answer; a browser page applies its leader's edits.
The optimistic updates of mutations in flight stay the host's, running the application's callbacks
over the results by query.

## Shared

A changed answer is run and encoded once, however many subscribers watch it; only the subscribers its
one publication names grow with them.

## Race

A watch reads at a snapshot and never loses an OCC race to a writer.

## Converge

Once writes stop, every watched page lists exactly its span's rows as the deployment holds them,
however writers and devices interleave.
