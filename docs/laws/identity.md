# Identity and lifecycle laws

Ids are opaque and scoped to one field. A writer is a namespace byte and a 16-byte author: `0x01` a
replica's, `0x02` the deployment's. A scalar, list item or tree node is its writer and that
writer's clock (`Id`), minted in order from the record's `clock`; a path names a nested container
for its life: a map key, or a list item or tree node. Every op carries the ids it expects (an
insert's or a placement's left neighbour, a delete's, mark's or retraction's first and last, an
unplace's target), and applies only where they hold, so no op lands by position alone.

- Containers: a document's nested containers are its schema's, made with the field; a list item's
  or tree node's is made by the op that places the item, under its id, and kept for the field's
  life, its item retracted or not.
- Mismatch: an op whose expected ids do not hold where it applies, or an edit naming a container
  or item the state does not hold, is `EMBEDDED_INVARIANT` (`Error::Mismatch`). On the device a
  feed page that does not hold writes nothing and installs a snapshot instead; on the deployment
  a batch that throws places nothing and its field runs again half as large, down to the one
  record, which stays queued with every record of its field behind it (`Driver`).
- Lineage: a field is named for its life by its `fieldRef`,
  `H(field-lineage-key, 0x00 ‖ lp(lp(table) ‖ lp(lineage) ‖ lp(field)))`, where the row's lineage is the id the replica that inserted it
  offline minted for it, else its hosted id. A replica that inserts a row names its fields itself,
  in the commit that inserts it; any other field it holds only once a page discloses it, under the
  name the page gives. A `fieldRef` has no aliases; the writer aliases a reclaim adds live inside a
  field's state ("Retention and recovery").
- Row lineage: an id inside a collaborative value (a `v.id` its validator declares, in a cell, a
  list, a set, a nested object, or a tree node's `children`) is written into the record's bytes as
  the row's lineage id: the id the replica that inserted the row offline minted for it, else its
  hosted id. Bytes never change after authoring. The replay carries each insert's minted id, the
  deployment records it beside the hosted row it inserts, and every pull discloses it. Each side
  renders a collaborative value through its own ids: the deployment maps lineage ids to hosted ids
  before a handler reads them, and compiles the hosted ids a handler writes back to lineage ids
  before it compiles or authors a record, so a replay's compile and the device's bytes agree. A
  device files a pulled row under its hosted id ("References"); when the pull discloses a lineage
  another replica minted, the device keeps the pair, one entry each way and only for such rows,
  renders that lineage id as the hosted id and authors the hosted id back as the lineage id. A
  lineage id this device minted names the row it holds under it. A lineage id no replay has
  inserted yet stays as it is in what the deployment renders, and is never refused: a device's
  replays run in order, so the replay that inserts a row it names always runs first.
- Owner: a replica writes every field as one writer, `0x01 ‖ H(author, lp(replicaId))` cut to 16
  bytes (`Writer::replica`), which names no deployment, so a store authors before it learns one: its
  one counter numbers its records and its one clock names the scalars and items they mint, across
  its fields. The deployment's writers (`0x02`) name Head outcomes, hosted writes, drops (the
  deployment's own writer) and the cycle law's reverts (`Writer::revert`), and no replica writes as
  one. A replica's owner is its root, the replica id its partition was first minted
  with, which a reclaim's fresh replica id keeps (`ReplicaRecord`, `Replica::root`); a push
  carries both ids (`replicaId`, `replicaRoot`). The first insert under an id prefix binds the
  prefix to the owner of the replica that inserted it (`minters`), and a replay claiming an id
  under another owner's prefix, a lineage another row holds, or a counter another row holds, is
  `EMBEDDED_INVALID_ARGUMENT`. So a reclaim leaves every prefix authoring: a record it moves to
  the fresh writer inserts under the prefixes its replica already holds. Two signed-out replicas
  never share a writer or an owner.
- Field scope: a record names each field it writes (its `fieldRef`), and one record writes
  several fields under one counter. A feed or a snapshot answers one field: the device applies an
  entry only to the field whose feed delivered it, checks every op's expected ids and the field's
  root after each answer page, and installs a snapshot of a field whose page does not hold. Only a
  batch's last entry carries the field's root (one log page a batch, one root a page): a feed
  answers whole log pages, so every answer page ends at an entry that carries one, and a page
  whose last entry the device applied carries none is a page that does not hold.
- Identity partition: a device keeps one partition per authenticated user and one signed out,
  each a replica of its own (its `replicaId`, rows, id mappings and copy of every field). Signing
  in, switching user or signing out moves the device to that user's partition and leaves the
  others as they were. Each partition holds its own copy of every field it reads and authors its
  records under its own replica's writer, so a record any partition pushes reaches every partition
  that reads its field through the field's feed, and every partition converges with the
  deployment. Resetting a partition drops its fields and records with its rows.
- Partition switch: a mid-session `client.setAuth` or `clearAuth` that moves the store to another
  partition leaves the client as an open on that partition would. Every watch and page re-reads
  that partition's rows, and nothing of the partition it left (rows, results, fields) is
  served. An auth change authenticates the running session in place, as Convex's `setAuth` does
  (convex-js `browser/sync/authentication_manager.ts`, `setConfig`; `web_socket_manager.ts`,
  `pause` and `resume`): the session sends `Authenticate` with the new provider's token on the
  socket it holds and reads the identity the deployment accepts, its connection, query set and
  reconnect state carrying on, so the change counts no connection (`connectionCount`) and no
  failure (`connectionRetries`). A socket still opening opens again under the new provider's
  token, and the replaced provider's is forgotten. Until the deployment answers that identity the
  session is paused, as convex-js pauses its socket: it dispatches no push, walks no upload or
  download, and takes up nothing its round trips or held queries answer (no page, row or field
  is written), holding those answers. A push or upload request it sent before is answered on the
  socket that took it, and a connection opened during the pause sends none of them again, so none
  goes under the new identity's token. Where that identity keeps the store in its partition (the
  same subject, a refreshed token, signed out to signed out) the session takes the answers up,
  sends again what a new connection passed by, and continues; where it moves the store to another
  partition, the session drops them and ends, its unanswered writes staying queued in the
  partition they were made in for that partition's next session,
  and one started on that partition replaces it (its replica, pulls and pushes), as does a session
  the store moved under any other way. That end is deliberate: it arms no reconnect backoff and
  counts no failure. The application's mutations and actions asked for during the pause go on the
  socket only after the new token's `Authenticate`, in request order, as convex-js's paused socket
  sends its requests once the new token is in (`RequestManager.resume`), so none runs as the
  identity replaced. A socket that drops during the pause ends nothing: the identity read waits
  on, as a query of Convex's client does across a reconnect, and the next socket the session's
  own reconnect clock opens reads it again, sends the new token, and runs the `AuthError` retry
  and sign-out below; the session's first identity read waits through its socket's drops alike.
  The pause ends only on the read's answer, the provider's failure to give a token, `stop`, or
  another auth change. A session that cannot read the identity (no token, a refusal) starts again
  under the new provider. The core does all of it itself
  (`crates/kernel/src/replication.rs`), a host only setting its client's source. A plain
  reconnect resends the token the session last read, as Convex's client does: the host is asked
  again only for a new source or, forced, after the deployment refused one, so no host keeps a
  token of its own. A write the left
  partition holds unpushed stays with it and lands once, under the identity it was made under.
  An application holding state across the move (an open document) drops it when the move is
  accepted, as it would on open. `set` and `clear` take one path: the identity the client ran as
  is withdrawn the moment either is called, so every local query, mutation, action and upload
  waits, and every watch reads loading, until the next identity is admitted, and none runs as
  the identity it replaced or in that identity's partition. The core publishes that loading
  itself, once a watch, on every host; a watch opened before its provider's first source, made
  as the identity the store held, is made again as the provider by that source. `clear` admits signed out at once, its
  partition known offline. `set` admits the identity the deployment negotiates for the new
  provider, in a session started under it, which moves the store to that identity's partition;
  before that answer, the identity the store already holds is admitted only when the provider's
  token names its issuer and subject (Convex's `tokenIdentifier`), read from the token unverified
  and never used to enter a partition, so a start or token refresh under the same user runs
  offline while any other provider waits for the deployment, however long that is. Until the
  application first calls `set` or `clear`, the client runs as the identity the store last
  accepted, and a store holding a signed-in identity starts no replication session, on every host,
  since a session with no provider would sign it out; a signed-out store replicates at once. With no deployment configured, a provider naming any other identity refuses every
  call `EMBEDDED_OFFLINE`. The core admits the identity (`crates/kernel/src/identity.rs`): each
  client of the store arrives (`Input::Arrive`) and the core numbers its token provider, the host
  sets that provider's source (`Input::Auth`, each set replacing the one before it), the
  core asks for its token (`Effect::Auth`, answered by `Input::Token`) and reads who it names, the
  calls and watches made as the provider wait on that (`Stand::Provider`), and `onChange` is
  `Effect::Identity`. `onChange` reports as Convex's `setAuth` does, once per `set` (`clear`
  reports nothing, as Convex's `clearAuth` does), and only for the source set now:
  `true` when an identity is admitted, `false` when the provider names no one (a null token,
  then a null forced refresh, which signs the device out) or the deployment refuses its token
  (a forced refresh after the deployment's `AuthError` returns the token it just refused, or the
  deployment refuses fresh tokens past Convex's two confirmation attempts: the session runs
  unauthenticated, and the identity it negotiates is signed out). An `AuthError` of an identity
  version the session has moved past, or one the token update did not cause while a token waits
  for the deployment's confirmation, is not the current token's, and neither refuses it nor
  restarts the socket (convex-js `AuthenticationManager.onAuthError`); a plain reconnect resends the
  last token and asks the provider for no refresh, as Convex's client does; a provider waiting for the deployment reports nothing.
  A replication session is bound to the partition it found on its first store job, or the one its
  own identity negotiation moved the store to (never one an in-place authentication's
  negotiation moved it to: that ends the session), and none of its store jobs runs once anything else
  moved the store (the session's store, `crates/remote/src/store.rs`), so it never pushes,
  uploads or pulls one partition's data under another identity's token. A POST's answer is the
  one store write that crosses a move: it keeps its receipt only on its own upload, in the
  partition that upload was claimed in and under that claim, and lets the claim go there
  (`docs/spec/files/upload.md`, Orphan). A session authenticates for
  one token provider at a time, the one the core judges holds it (`crates/remote/src/claims.rs`;
  another holder, or a new source of it, moves the session on in place), every `Effect::Auth`
  names it, a token or identity read of a replaced source is let go, and a host answers a token
  read only from the source set now, so the session never authenticates as another identity. The core answers a call or watch only
  while its store stands in the partition of the identity it was made as: a call waits, and a
  watch neither runs nor answers, until it does. The core orders the calls (`crates/kernel/src/calls.rs`):
  a write, and anything that moves the store, is an exclusive call, which runs alone in the order it
  arrived, the grant checking the partition again; a query call is answered by the first answer of a
  watch the core opens for it, which neither runs nor answers outside its identity's partition,
  so no move lands under it. The core itself notices where the store
  stands, comparing the partition it holds with the one it last judged at every exchange, so a call
  is never granted against a partition the core has not judged: a move, whoever made it (a
  negotiation, a provider that names no one), judges every installed provider again (admitted when
  the store holds the identity its token names or, for a provider that names no one, is signed
  out; otherwise waiting), runs every watch again, and is told to the host (`Effect::Moved`) so what
  the runtime scoped to the partition it left is let go. The deployment's negotiation never lands
  under a call that holds the store: the core feeds the driver only while no exclusive call is
  granted. Every entry point is fenced the same way, each check and the store work it guards
  under one grant: an upload (its URL keeps the partition it
  was minted in, and a move spends every URL of the partition left and revokes its files' object
  URLs), devtools' rows, a local action's `runMutation`, `runQuery`, `ctx.storage` and
  `ctx.scheduler` (fenced to the partition the action began in), and a scheduled job, which the core
  leases while no exclusive call runs, in the partition the store stands in (`crates/kernel/src/schedule.rs`),
  and whose run, completion and failure are fenced to the partition it was leased in (a completion
  or failure the store has left is dropped, the job left to that partition's next lease), a fenced call whose
  store has left that partition refused before it begins; an action that spans a move is refused at
  its next effect. The tabs of one origin share one store and so
  one partition, and each client of it (a page's runner in the leader, or a host's one client)
  arrives with its own provider. The core judges which one the session takes its tokens from,
  among the providers of clients that replicate and have set a source (`Claims::holder`): a fresh
  set (a `set` or `clear`, or the source a page carries to a new leader when its provider held
  the session before a failover or before its worker was replaced) always takes the session, the
  latest holding it; any other carried source ranks `served` where the store holds the identity
  it names and below that otherwise, and takes the session only from a claim of no higher rank, a
  carried source never lowering a claim it holds. Within a rank the latest set wins: every set,
  fresh or carried, is ordered as the core takes it, never by the provider's number, and the
  claims are kept ranked, so judging the holder never walks every client. A session no provider holds runs under none,
  which the core holds while the store holds an identity, so a leader never authenticates the
  shared store as its own page's identity. A client that leaves takes its claim with it in the
  step that judges the next holder, so no claim of a page that is gone outranks one that is not,
  and the last replicating client leaving stops replication as `stop` does. The core reports the
  holder (`Effect::Holder`), which the leader tells every page, so a page that attaches learns the
  session's page as an attached one did, and after a failover the page that held the session, or
  a page of the identity it left the store in, holds it again. Every move of the partition judges
  every client's provider, and a client that has set or cleared a source runs only while the store
  holds its own identity (its token's, or signed out), waiting with its watches loading
  otherwise, so no tab is served another identity's data. In the browser the worker's session
  takes its tokens from the page whose provider holds it, which answers each token read from the
  source it set last, so the session never authenticates as an identity the page left: it
  authenticates in place when the holder or its source changes, and ends only where the identity
  that provider names moves the store's partition.
- Row deletion: deleting a row detaches its fields, leaving them to nothing that reads them: no
  query reaches them through the row, and a replay that writes one fails as Convex's `patch` of a
  missing document does, settling its record `rejected`. A revision that can restore the row
  holds its values, never its fields' documents. The mutation that deletes the row hands its
  fields to the component (`sequencer.detach`), which collects each one whole ("Retention and
  recovery"). Values in other rows that name it are application data and never cascade.
- References: a device has one id system, Convex's ids. A row the deployment discloses is filed
  under its hosted id, and every id it holds lands as the deployment wrote it, never rewritten:
  a hosted id names the row filed under it, or a row the device does not hold, which reads as
  missing as Convex's `get` of a missing document does. A row this device inserts is filed under
  the id it minted, `<table>|<36 hex>` (sixteen bytes, then a two-byte Fletcher-16 of the table's
  UTF-8 and those bytes, so no other text and no other table's id reads as one; `value::Minted`,
  `lib/minted.ts`), until its insert settles, and a hosted id that names such a row meanwhile
  lands as the minted id, so an index, search filter or page over a reference matches by the id
  the row is filed under. Offline ids are ephemeral: the settlement that answers the row's hosted
  id files it under that id in its own transaction (its document, index, order and search entries,
  mapping and head, pending change, revisions, collaborative fields, accepted base), keeps the
  minted id as the row's lineage ("Row lineage"), and rewrites the rows that named the minted id:
  each write that stores one of a row filed under it still records its row under `[Refs]`, so the
  settlement reads exactly those, never a table. A file this device stores is minted the same way
  (`_storage|…`) and is filed under its hosted id, the minted id kept as its lineage, by the
  transaction that completes its upload, which rewrites the rows its `[Refs]` name likewise. A
  queued push keeps the ids its mutation ran with, its queued bases under them, and is read through
  their lineage, so a settlement rewrites no push and a keystroke records nothing. A write that
  names a minted id whose row or file is filed under its hosted id stores the hosted id, and a call
  handed one (`get`, `normalizeId`, a write, any argument at any position) reaches it by its
  lineage, so an id an application kept still names its row; a `get` of a minted id no mapping files reads the row filed under it, staged by the run or committed by this device, as Convex answers a row inside the mutation that inserted it, while another replica's minted id whose row has not landed reads `null` and a query that read it waits on the table, where the pull files that row under its hosted id; `normalizeId` answers a minted spelling of a table the deployment holds (`_storage` and `_scheduled_functions` among them) only when this device minted it, its run or its store, and `null` for one it never minted, as the deployment does for that string; a hosted id it answers unless the table's number, or the table another number names, says it is another table's, as Convex's `normalizeId` checks the format and the table's number and never that the document exists (an id is decoded once where it enters
  the store, `value::RowId`, and every lookup of a row by one goes through `store.id().resolve`); an insert that leaves the device
  unsettled drops its records. A row whose insert never settles and is never dropped keeps its
  records while the outbox holds the write that inserts it, which bounds them. The fields a
  snapshot is being installed into stay resident between its pages; a settlement drops those of the
  settling row alone, which the deployment holds no row of to install. A file the device does not
  hold yet lands as a stable alias, recorded as that hosted id's mapping, and the file adopts it
  when it arrives. A hosted id names
  its table by its number: the device keeps the number of each table a page or settlement carried
  a row of ("Bounds"), so an id a call names without its table finds it, as Convex's does; a
  `v.id` of a table whose number the device has not learned holds any hosted id, which the replay
  judges. A push names hosted ids: a replay's arguments, at any position, and its after-images and
  read rows are bound at dispatch, each id this device minted mapped to its hosted id; a hosted id
  goes as it is. An id whose row's insert has not settled goes as minted only behind the record
  that inserts it, and the deployment, before a handler runs, maps each minted id at any position
  of its arguments to the hosted row a replay inserted for it through its insertions, leaving one
  no replay inserted as it came, a row it does not hold. A mutation's argument naming a hosted id
  the device holds no row of names a row the device's run reads as missing; online, a refusal
  that follows is the deployment's to answer ("Settlement and durability", a refusal online).
  Localizing a row costs the references it holds, never the size of a table. A row the device wrote stays held by its write until it settles, and then until every held page has answered after the deployment committed it (an answer at the same time is no proof it was read after), and from then only while a held query lists it, so a row another device deletes before any of this device's pages lists it still leaves. A device's delete
  never erases the hosted id its row maps to: a settlement that maps the row while the deleting
  mutation runs is kept, so a later replay naming the row still binds to it.
- Bounds: a collaborative value a write leaves holds at most 1024 fields per object, 8192 items
  per array, and 1 MiB of JSON as it will render (`fits`, list items and tree nodes with the `_id`
  and `children` they render with, measured alike in both languages as the text the wire carries,
  `JSON.stringify(convexToJson(value))`: an int64 `{"$integer":…}`, bytes `{"$bytes":…}`, a
  float JSON has no number for `{"$float":…}`; `crates/sequence/src/fits.rs`,
  `src/sequence/fits.ts`); the write law measures it before it authors (`Fits`), so a write that
  would cross one is `limitExceeded` and lands nothing, in a device's mutation and in the
  deployment's compile of its run alike. Only a write is measured: a value concurrent writes merge
  past a bound, each within it, renders as merged. A record whose counter or clock would pass
  2^53 − 1, which the deployment holds exactly, is `limitExceeded` too. A record's write of a field is logged as one row of its batch's log page, one Convex document: its entry (the ops placed, none larger than the edits they place) and its edits, a text's inserted text held once, in the entry, and read back from it wherever the record form is replayed. A write whose row, measured Convex's way with every key and envelope a row takes, could pass `documentBytes` on a page of its own is `limitExceeded` with nothing written, checked by one function in each language (`Logged`, `crates/sequence/src/logged.rs`, `src/sequence/logged.ts`) when the device authors the record and when the deployment compiles a run or a hosted write, so it binds before `fits` at the edge (a plain text of ASCII passes up to 1,048,075 characters). A batch places records while its log page stays within `documentBytes` and the next record waits for the next batch; the runs its drops take are cut to the room left; and a first record whose placed row still passes it, which only an interval a placement splits can cause, is refused as a Head that writes nothing ("Fields", Refusal). A feed answers whole log pages, the first always, and a next one while the answer holds at most the entries its device asked for, within one Convex array (`arrayItems`), twice its pages' bytes stay within a function's 16 MiB result (`functionResultBytes`), and the call's meter can read another page. A row is one Convex document, held to Convex's own document
  limits measured Convex's way (`fits` is the projection's bound alone): its size by convex-js
  `getDocumentSize` and convex-backend `size.rs` (a scalar's marker, 9 bytes a number or int64,
  text and bytes their length plus 2, each field its UTF-8 name plus 1), with `_creationTime` and
  the `_id` the deployment gives the row, at most 1 MiB (`DocumentSize`, `src/lib/size.ts` and
  `crates/storage/src/types/size.rs`, which agree). Every hosted id of one table has its table number's length (31
  to 37 characters, `lib/table.ts`). A device reads the number off the rows the deployment
  answers: a page or settlement carrying a row of the table at snapshot `at` shows the number of
  the incarnation live then, and the device keeps the number the latest snapshot showed, and the
  table each number names, and measures that table's rows with its length, offline included
  (`Hosted::length`), so it learns numbers for exactly
  the tables it touches and no handshake reads one per table. A row of an earlier snapshot (an
  older page staged late) never replaces it, and a reference, which may outlive the incarnation
  it names, never counts, so a table the deployment deletes and recreates under another number
  is measured exactly from the first answer that carries one of its new rows. Before any, and for
  a device table, a row is measured with the shortest id, which never refuses what the deployment
  accepts.
  A hosted insert reads its table's first row when the bound depends on it; at most 1,024
  top-level
  fields with `_id` and `_creationTime` among them; no other top-level field starting with `_`;
  and 16 levels of nesting, where any other value (a function's arguments, inside their one array,
  and its return) holds 64. Every object key follows convex-js `validateObjectField` (at most 1,024
  characters, no leading `$`, non-control ASCII). A device write or a hosted replicated mutation
  whose row crosses one is `EMBEDDED_INVALID_ARGUMENT` with Convex's text and writes nothing,
  instead of failing untyped at the deployment's commit.
  A transaction is bounded by Convex's own limits and nothing else: a replay, a hosted replicated
  mutation or a replicated query that would cross one (documents scanned, data read, index ranges
  read, documents written, data written; https://docs.convex.dev/production/state/limits) is
  refused `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's own text for the limit, before
  Convex fails it untyped, whether the handler crosses it or the compile and placement after it
  do (a hosted mutation's limit is its whole transaction's). The component's own work for a run
  counts there: the reads of `B`, the record's enqueue and settlement, the reading again of the
  rows it wrote, and the rows of a join its nested calls share ("Settlement and durability").
  A device's run of a replicated query is held to what the deployment's run of its page may
  read itself (`pageDocumentsRead`, `pageBytesRead`, `pageIndexRanges`, `PAGE_LIMITS`,
  `server/query.ts`), its paginated read's rows apart, which the deployment reads as pieces of the
  page, each a run of its own, and which count toward Convex's limits alone; the deployment's
  render of the collaborative fields of the rows a run read is its own work, which the device's
  store does not do, and counts toward Convex's limits alone too; each run is handed what its
  transaction has left of Convex's limits, and a pinned page's run ends at the last row that left
  room for, its rest the next piece ("Pagination", Split) (`Meter::pages`,
  `crates/kernel/src/handlers/meter.rs`): a query the deployment refuses `limitExceeded` for what
  its handler reads is refused so on the device, offline included, over the rows the device
  holds. A local function's run is held to none.
  A device's run of a replicated mutation whose record it will push predicts that work, and its
  meter holds the run's own reads and writes and the prediction together to Convex's limits, so
  a write the replay would carry past one is refused `EMBEDDED_INADMISSIBLE` `limitExceeded` on
  the device, with Convex's text for the limit, and lands nothing. The prediction is one formula
  over what the run did (`Replay`, `crates/kernel/src/handlers/meter.rs`), each term an upper
  bound read from the deployment's code and declared once in the generated `LIMITS`
  (`contract/limits.ts`): what the push holds back for the record (`Meter.SETTLE`, and a nested
  call's load, `Meter.CALL`, for the run's own call and its enqueue); the record's own
  rows, once; each insert's lineage rows, its reading again, and each `mints` page its ids reach;
  each stored row a write reads again; each
  collaborative field written (`Meter.FIELD`, its `B` read in the run, its record and queue rows),
  and the sequencer's wake the first schedules; each row with collaborative fields read or
  deleted (its lineage), and each field of a deleted one detached, its reap scheduled; and each
  nested call (its function's load once, as a call's reads of its modules merge with the last's,
  and a mutation's join: opened at the first, with a `joinFields` row for each field the run reads
  or writes, the protocol's load and the sweep it schedules; and at the call's start and at its
  return a flush of the rows, effects and values made since the last, each of which the join
  writes and the run's drain reads back, a nested call's values' JSON read back as the drain takes
  them, and a value's parts read and deleted before it is written again, as every value of a row
  a run of the join reads is read back). A record also names no more collaborative fields than a push starts a record of, beside
  its reserve and the load of the call and of its read-ahead (`server/push.ts`). A collaborative
  value counts in its row's size on the device, which bounds the record's changes, and the join
  stores of it no more than its Convex JSON (`Fits::json`; an edit no shorter goes whole), which
  the prediction counts beside it. Nothing it names is undercounted, so the device
  refuses every write the deployment would refuse for what the run did; it may refuse a write
  within its bounds' slack of a limit, which `bench/ceiling.ts` measures. What the device cannot
  see stays the deployment's to refuse: a `B` whose log past its base costs more than its bound,
  or rows the replay reads that the device did not hold; such a record is refused
  `limitExceeded` on the replay and archived, never lost. What the join costs is what each
  nested call writes and reads, with the replay's bases and checkpoints written once and its rows
  deleted by a pass after the commit. A replay runs under what its push has
  left less what settling a refusal spends (`Meter.SETTLE`, `component/meter.ts`, which reads
  Convex's `getTransactionMetrics`), so a first record that crosses one settles refused there, its
  device archives it as a `rejected` revision, and it is never retried; a later one ends the call
  at a record boundary ("Settlement and durability"). A device's own run of a replicated query
  or mutation, its nested `runQuery` and `runMutation` included, is held to the same limits and
  to the scheduling ones (functions scheduled, their arguments' total bytes) and the file ones
  (files stored and read, and their bytes; a stored file's replay also reads the upload row it
  answers by, which the prediction counts, `uploadBytesRead`), counted as Convex
  counts them (`crates/kernel/src/handlers/meter.rs`), and refused `EMBEDDED_INADMISSIBLE` `limitExceeded` with
  Convex's own text as its message. Both meters read the generated `LIMITS` and one table of
  Convex's refusal text (`lib/limit.ts`). A replicated run in the engine (`crates/runtime`) is held
  to Convex's execution limit too (1 s a query or mutation), counted, never
  timed: past the interrupt polls that match V8's work in that time (`budget.rs`) it ends,
  `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's text (`Function execution timed out
  (maximum duration: 1s)`), and nothing it staged lands.
  A local function (`local.*`, an action among them) never reaches Convex, so no limit Convex
  sets a transaction or a function binds it: none on what it reads, writes or schedules, on its
  result's size, on a page's `numItems` or on its run's time. Its meter counts as a replicated
  run's does, `getTransactionMetrics` answering each limit's `remaining` as `Infinity`, a page's
  `pageStatus` weighs only its own `maximumRowsRead` and `maximumBytesRead`, and a nested call's
  `transactionLimits`, the application's own budget, still binds it. What a value must be to be
  a Convex value binds a local write as any, since a local row can later be read by or flow into
  replicated code: a document's size and fields, nesting, an array's items, a field name's
  length and form; and so does what a query answers as Convex answers it (a search's
  `searchResults` and `searchFilters`).
- Widths: a writer is a namespace byte and a 16-byte author (17 bytes); a record is its writer
  and the replica's counter, and a scalar, list item or tree node its writer and the replica's
  clock (25 bytes each), with no ordinal or offset. A list item's or tree node's `_id` is its 25
  bytes, base64url without padding: opaque, and written back only as it was read. A message (a
  record's field, an entry, a step, a text's lists) spells each id against the writers it named
  before it: its writer's slot, the writer's 17 bytes only where the message first names it, and
  its clock less the last of that writer it spelled (`crates/sequence/src/v2/codec.rs`,
  `Writers`). The id is the same 25 bytes; every message reads alone, and a key keeps the 25.
