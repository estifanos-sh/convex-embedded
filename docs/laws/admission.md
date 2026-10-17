# Admission laws

A record's verdict is a function of its bytes, its replica's admission row and its handler's run on
the deployment, never of delivery order or of the path it arrives by (`component/sequenced/replicas.ts`).

- Writer: a push admits only records of the writer its replica id derives (`Writer.replica`),
  which names no deployment, so a store authors before it learns one; another is
  `EMBEDDED_INVALID_ARGUMENT`.
- Counter: a replica's records are admitted in its one counter's order, across its fields. The next
  is `readyThrough + 1`; one past it is answered `out-of-order` with `readyThrough`, which writes
  nothing and settles nothing, and its device resends from `readyThrough + 1`.
- Clock: a record mints from at least its replica's clock, or is answered `clock` with that clock,
  writing nothing; every settled record moves the clock past every id it minted, whatever its
  outcome, so no id is minted twice.
- Claim: a record's claim is `record-claim` (`Claim.of`, `component/sequenced/claim.ts`) over the record and its mutation's
  envelope (deployment, replica, mutation id, logical fingerprint, runtime, function, arguments, id
  paths, time, seed, schedules, uploads, revisions, inserts). A resend of
  a settled counter with the same claim is answered its receipt; with another, `reclaimed`
  (`EMBEDDED_REPLAY_RECLAIMED`); at or below the counter its device acknowledged, `acked`. A
  device that keeps its word is answered neither: either names a copy of its store that pushed
  under its replica, so once a record of a batch is answered either, every later record of the
  batch past `readyThrough` is answered `out-of-order`, writing nothing, and goes again under the
  fresh replica its device takes ("Retention and recovery").
- Receipts: a replica's receipts are documents of their own (`receipts`, by writer and counter)
  above the newest counter its device acknowledged (`acked`, kept on its admission row, through
  which they retire), each with its outcome, what its run did besides (the rows its inserts took,
  the functions it scheduled, the upload URLs and revisions it made) and a refused record's error,
  so a resend is answered as the first send was, and settling a record writes its own receipt
  alone.
- Empty: a mutation that writes no collaborative field is a record of no field, admitted in the
  same counter; one whose run writes nothing a field does not already hold, whatever its record
  carried, settles `none`, its plain writes applied (`Compile.of`).
- Verdict: `merge`, `head` or `none` apply the run's writes; `rejected` (its handler threw) and
  `limitExceeded` (it crossed a Convex limit or a record bound alone) write nothing but the
  receipt, and still spend the counter. Each is decided per record, a batch's records one after
  another as if they ran back to back.
