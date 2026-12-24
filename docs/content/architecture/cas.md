---
title: The CAS model
description: How a write a device made offline is decided by the deployment, as a compare-and-swap whose comparison is the application's own handler, and the prior art the idea rests on.
---

Every replicated write in Convex Embedded is decided by one rule. A device runs the write at once
against what it holds; later, the deployment runs the same handler again on what it holds, and
that run decides. Where the deployment's run writes what the device's run wrote, the device's write
goes in as authored; where it writes something else, the deployment's result stands. A write the
deployment refuses is kept on its device as a revision, and so is a write whose collaborative
fields the deployment ran differently, but a plain field the deployment's run overwrote is not
archived. This page calls that rule the CAS model, after
compare-and-swap: compare what the write expected with what is there now; swap if they agree;
otherwise the authority's answer stands, and nothing is lost.

None of the pieces is new. [Compare-and-swap](https://doi.org/10.1145/114005.102808), [optimistic concurrency control](https://doi.org/10.1145/319566.319567) (OCC),
[HTTP's conditional requests](https://www.rfc-editor.org/rfc/rfc9110.html#section-13) and [Convex's own transactions](https://docs.convex.dev/database/advanced/occ) all compare an expectation with the present before they
write, and two research systems of the 1990s, [Bayou](https://doi.org/10.1145/224056.224070) and [Coda](https://doi.org/10.1145/146941.146942), already ran tentative writes on
disconnected machines and checked them again at a server. The last section says what each shares
with this design and where it differs.

## The problem

A device that writes offline writes against a copy. By the time the write reaches the deployment,
other devices and the deployment's own functions may have changed the rows it read. There are three
ways to go wrong:

- **Lost updates.** The device's write lands blindly over a change it never saw.
- **Bypassed rules.** The device decided on stale data: it passed an access check, a uniqueness
  check or a balance check that would fail now.
- **Lost work.** The system refuses or overwrites the write and the user's work vanishes.

Convex Embedded's principles rule out all three: Convex is the specification, so the deployment's
own handler decides every write; authorization is the application's code, so a mutation checks
access again where it lands; and no write is lost (`docs/spec/principles.yaml`, Convex,
Authorization, NoLoss).

## The idea

Compare-and-swap on a memory word takes three things: the address, the value the caller expects
there, and the value to write. If the word still holds the expected value, the new one replaces it
atomically; otherwise nothing is written and the caller learns what is there. The CAS model applies
the same shape to a whole mutation:

| Compare-and-swap | The CAS model                                                                                                                                        |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| the address      | the rows and fields the mutation writes                                                                                                              |
| the expectation  | what the device's run wrote, against the base it read                                                                                                |
| the comparison   | the deployment runs the same handler, with the same arguments, time and random seed, on what it holds; does it write the same thing?                 |
| the swap         | the device's write becomes canonical as authored                                                                                                     |
| the failure      | the deployment's run stands, as plain Convex; the device's version is kept as a `replaced` revision, or, if the handler threw, refused with its code |

The comparison is not of version numbers or stored bytes but of decisions: the deployment's run
of the application's own handler is the judge. That is why the rule needs no new API. An
application writes ordinary Convex mutations, and whatever its handler checks (an owner, a lock, a
limit) is checked again where the write lands (`docs/spec/mutations/replay.yaml`, Truth).

How the comparison reads depends on the kind of field.

**Plain fields.** A device runs a mutation optimistically on what it holds, and the replay re-runs
the same handler on what the deployment holds; that run is the truth. The deployment's run writes
what it writes and the device takes the result over its optimistic row. For plain fields the later
sync wins unless the handler reads and decides; a handler that throws settles `EMBEDDED_REJECTED`
and writes nothing (`docs/spec/mutations/admission.yaml`, Verdict). So for a plain field the
compare is the application's to state, in its handler, exactly as it would be for a client of
Convex that had been offline.

**Collaborative fields.** A collaborative field's write is not its value but the change from the
value the mutation found, its base, which the engine computes by diffing
(`docs/spec/fields/kinds.yaml`, Diff). The device's record carries those edits and the seq `S` they
stand on. The deployment keeps a field one of two ways, and the comparison reads a little
differently for each.

A field kept as a log (a rich text, a list or tree whose items nest a text, list or tree, or a map
holding one) is compared against the base the device wrote on. The replay's reads of that field answer the base as
the device read it, while its plain reads answer the deployment's current state
(`docs/spec/fields/merge.yaml`, Reads). Then:

- **Merge.** If the record's edits of every field it writes, folded on that base, render the value
  the run wrote there, whatever ops spell that value, and the run writes no field the record does
  not carry, the record's edits become canonical as authored, merged with every other writer's
  entries since `S` (`docs/spec/fields/merge.yaml`, Merged).
- **Head.** Otherwise the run's writes stand: they are placed as an entry of the deployment's
  making, and the device archives the version it showed as a `replaced` revision once that entry
  lands (`docs/spec/fields/merge.yaml`, Head).
- **None.** A run that writes nothing the field does not already hold settles `none`: its plain
  writes apply, and the device archives the same way (`docs/spec/fields/merge.yaml`, None;
  `docs/spec/mutations/admission.yaml`, Empty).

A field the chunk core holds (a text, a set, a count, a list or tree of plain values or of objects
whose keys are such kinds, a map of these) is kept as chunks, with no log, and replays at the head:
its handler reads the field as it stands now, as Convex's queued mutations each read what the one
before wrote (`docs/spec/fields/merge.yaml`, Holds, Unlogged; `docs/spec/fields/log.yaml`,
Prepared). The deployment hands the run the device's edits applied over that head, as the field's
declared argument where the handler takes one (`body: e.text()`), and compares what the handler
wrote with them:

- **Applied.** The handler wrote the device's edits applied at the head: they go in as authored,
  beside every other writer's.
- **Retracted.** The handler kept what it read: it writes nothing to the field, as Convex writes
  nothing to a field a handler leaves, and no revision is made.
- **Replaced.** The handler wrote something else: its write stands, the answer carries it as a
  correction, and the device keeps the value it showed as a revision, as for a Head
  (`docs/spec/fields/merge.yaml`, Turn; `docs/spec/mutations/revisions.yaml`, Archive).

A handler that takes the field's value as an undeclared argument (`note: v.string()`) writes that
value whole, so once another write has landed first it is replaced; until its answer arrives its
device shows its edits over the head that landed, then the answer. That is the one place a device's
shown value of a field swaps, and declaring the argument removes it
(`docs/spec/fields/merge.yaml`, Both).

Either way, the expectation being compared is the device's decision about the field. Changes other
writers made to the field since `S` do not fail the comparison; they merge, because an edit names
the identities it touches and those identities mean the same thing on any state
(`docs/spec/fields/merge.yaml`, Merged; `docs/spec/fields/conflicts.yaml`). What fails it is the
handler deciding differently because something it read (a plain field, another row, the caller's
identity) is different now.

## A worked example

Two phones, A and B, hold the note `n1` and go offline. Its `title` is a plain string and its
`body` is `e.text()`, a collaborative field.

**Both rename the note (a plain field).** A runs `rename(n1, "Groceries")`, B runs
`rename(n1, "Shopping")`. Each phone shows its own title at once. A reconnects first: the
deployment runs `rename` with A's arguments and writes `"Groceries"`. Then B reconnects: the
deployment runs `rename` with B's arguments and writes `"Shopping"`. Both writes applied, in the
order the deployment received them; A's phone receives `"Shopping"` through its pages. This is what
two Convex clients calling `rename` would get. An application that wants the first rename to win
says so in its handler, for example by passing the title it started from and throwing a
`ConvexError` when the row no longer holds it. B's replay then throws, settles `EMBEDDED_REJECTED`,
writes nothing on the deployment, and B keeps its `"Shopping"` as a `rejected` revision
(`docs/spec/mutations/replay.yaml`, Truth; `docs/spec/mutations/revisions.yaml`, Archive). That handler is a compare-and-swap
written by the application, as an `If-Match` header is.

**Both edit the body (a collaborative field).** A appends `"milk"`, B prepends `"eggs"`. Each phone
runs `editBody`, whose `body` argument is declared `e.text()` and which patches the note's `body`
with it; each device's record carries the diff from the body it found. On replay, each handler is
handed its device's edit applied over the body as the deployment holds it, writes that, and is
applied as authored. Both phones end with `"eggs … milk"`, and no revision is made.

**The handler decides differently.** Suppose `appendItem` numbers each line from a plain `count`
on the note, and B, offline, appends `"3. eggs"` while A, online, has already raised `count` to 3.
B's replay reads `count` as 3 on the deployment and writes `"4. eggs"`, which is not B's edit, so
the deployment's write stands: B's answer is `replaced` with `"4. eggs"` as its correction (on a
field kept as a log, the record Heads and the deployment's write lands as its own entry), and B
keeps the body it showed, with `"3. eggs"`, as a `rejected` revision with no code
(`docs/spec/fields/merge.yaml`, Head, Turn; `docs/spec/mutations/revisions.yaml`, Archive, Origin,
Sequenced).

**The handler refuses.** If A had meanwhile set `locked: true` and `appendItem` throws on a locked
note, B's replay throws: `EMBEDDED_REJECTED`, nothing written on the deployment, B's version kept as a
`rejected` revision carrying the `ConvexError` data (`docs/spec/mutations/revisions.yaml`, Archive,
Origin, Denial).

## What is kept

A write is applied exactly once, or refused with a typed code and kept on its device; never
vanished, applied twice, silently partial, or retried forever (`docs/spec/principles.yaml`,
NoLoss). The device keeps one `rejected`
revision per row the losing write touched, as it showed the row, and a refused write's revision
also carries its code and the `ConvexError` data; a refused write is never stored on the
deployment, which would then hold what it denied. [Revisions](../features/revisions.md#rejected-writes)
describes the record and how an application reads it (`docs/spec/mutations/revisions.yaml`,
Archive, Origin, Denial, Kept).

## What a developer sees

- A replicated mutation resolves at its local commit, online or offline; `connectionState()`
  counts it in `inflightMutations` until the deployment settles it ([client](../guide/client.md)).
- A refusal is logged through the client's `logger`, as Convex's client logs a failed mutation, and
  the refusal's `code` and `data` are kept on the write's `rejected` revision; the call itself
  resolved at its local commit ([functions](../guide/functions.md), [guarantees](../features/guarantees.md)).
- The application's own replicated queries read the kept versions with the `list` and `get`
  helpers of `revisions(table)`, offline and reactively, and a mutation can `restore` one, which
  is itself a write decided by the same rule ([revisions](../features/revisions.md); `docs/spec/mutations/revisions.yaml`, Restore, Helpers).
- The codes are in the [error reference](../reference/errors.md).

## Prior art

| Source                                                                                                                                           | Shared                                                                                                                                                                                  | Different here                                                                                                                                                                                   |
| ------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| [Wait-free synchronization](https://doi.org/10.1145/114005.102808), Herlihy, ACM TOPLAS 1991                                                     | write only if what is there is what was expected; otherwise write nothing and report what is there                                                                                      | the "word" is a mutation's effect, the expectation a decision rather than a stored value, and the loser is kept rather than retried                                                              |
| [On optimistic methods for concurrency control](https://doi.org/10.1145/319566.319567), Kung and Robinson, ACM TODS 1981                         | a read phase on local copies, a validation phase, a write phase only if validation succeeds                                                                                             | validation is re-execution of the application's handler on the authority, and a failed validation is not restarted: the authority's run stands and the device's version is kept                  |
| [RFC 9110, section 13](https://www.rfc-editor.org/rfc/rfc9110.html#section-13), Fielding, Nottingham and Reschke, IETF 2022                      | `If-Match` makes a state-changing request conditional on the resource's current entity tag, to prevent the lost update                                                                  | the condition is the handler's code, not a tag; a collaborative field's concurrent changes merge instead of failing the condition                                                                |
| [Condition expressions](https://docs.aws.amazon.com/amazondynamodb/latest/developerguide/Expressions.ConditionExpressions.html), Amazon DynamoDB | a write carries a condition evaluated against the item's current state; a false condition rejects the write                                                                             | the condition is any code the handler runs, reading any rows; a refused write is kept on its device                                                                                              |
| [git push](https://git-scm.com/docs/git-push), Git: fast-forward-only push, `--force-with-lease`                                                 | a branch moves only if its tip is what the pusher based on (`--force-with-lease=<ref>:<expect>`), otherwise the push is refused                                                         | the device never rebases by hand: the authority re-runs the change, and collaborative edits merge by identity                                                                                    |
| [OCC and atomicity](https://docs.convex.dev/database/advanced/occ), Convex documentation                                                         | the deployment side is Convex's OCC: each mutation is a transaction validated against its read set, deterministic, and re-run on conflict                                               | Convex retries a conflicting mutation until it commits; across a disconnection, the device's run is the optimistic attempt and the deployment's run decides, its own conflicts retried by Convex |
| [Managing update conflicts in Bayou](https://doi.org/10.1145/224056.224070), Terry et al., SOSP 1995                                             | tentative writes visible at once on a weakly connected replica; each write carries an application-defined check (a query and its expected result), and a primary fixes the commit order | the check and the resolution are the same code, the application's ordinary mutation; no separate merge procedure, and the losing version is kept as a revision                                   |
| [Disconnected operation in the Coda File System](https://doi.org/10.1145/146941.146942), Kistler and Satyanarayanan, ACM TOCS 1992               | a disconnected client logs its mutations and replays them at the server, which validates each against the last update it saw (`storeid`)                                                | Coda aborts a conflicting reintegration and leaves a replay file for manual repair; here each write is decided alone, by its handler, and its version kept per row                               |

**Compare-and-swap.** Herlihy's hierarchy places compare&swap among the objects of infinite
consensus number, the universal primitives from which any wait-free object can be built. The CAS
model borrows its contract (compare, then swap or refuse) at a much coarser grain: the authority is
one serial decider, Convex's transaction log, so universality is not what is at stake; what is kept
is the guarantee that a write never lands over a state it did not account for.

**Optimistic concurrency control.** Kung and Robinson split a transaction into a read phase on local
copies, a validation phase, and a write phase that runs only if validation succeeds; a transaction
that fails validation is backed up and started over. A device's offline run is the read phase on a
local copy. Validation, instead of a read-set intersection, is the deployment's re-run, and there is
no restart, since the re-run is itself a complete transaction on current data.

**HTTP conditional requests and conditional writes.** RFC 9110's `If-Match` names the lost update
problem and refuses a write whose resource has changed since the client's entity tag; DynamoDB's
condition expressions do the same against an item's attributes. Both are what an application writes
when it wants a plain field to be first-writer-wins: the comparison in its handler.

**Git.** A branch accepts only a fast-forward by default, and `--force-with-lease` overwrites only
if the remote ref still holds the value the pusher expected. The CAS model's merge path is the
fast-forward: a record that stood on `S` lands on top of everything since `S`, because its edits
name identities rather than positions.

**Convex.** On the deployment the CAS model is Convex's own OCC. Each replayed mutation is an
ordinary Convex transaction: its reads are recorded, it commits if none of them changed, and a
conflict re-runs it, which is safe because mutations are deterministic. A device's replay supplies
the same time and seed the device ran with, so the deployment's run is the same function of what it
reads (`docs/spec/mutations/nested.yaml`, Random; [functions](../guide/functions.md)).

**Bayou and Coda.** These are the closest ancestors. Bayou let mobile clients see tentative writes at
once and attached to each write an application-supplied dependency check (a query and its expected
result, a precondition for the update) and a merge procedure to run when the check failed; a primary
server fixed the final commit order, and replicas rolled back and re-executed tentative writes in
that order. Coda's disconnected clients logged mutating operations and reintegrated them at the
server, which compared each object's `storeid` with its own and aborted the reintegration on a
conflicting store, leaving a replay file for the user. The CAS model keeps Bayou's shape (tentative
writes shown at once, an application-defined check, one authority fixing the order) and Coda's
replay at the server, but makes the check and the resolution one thing, the application's own
mutation re-run, and keeps every losing version as a revision rather than aborting or asking the
user to repair a log.

## Further reading

- Every source above is linked in the table; [influences](./influences.md) places them
  beside the rest of the system's.
- [Revisions](../features/revisions.md), the record a losing write leaves, and how an application
  restores it.
- [Guarantees](../features/guarantees.md#collaborative-writes-model-a), each outcome's settlement on
  the device and the deployment.
