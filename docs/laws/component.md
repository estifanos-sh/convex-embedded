# App tables and the component

An app row holds only the fields the application declared. Every piece of protocol state lives
in the component: each collaborative field's head, log and versions, keyed by its `fieldRef`; the
lineage id of a row a replica inserted offline; each replica's admission row; pages and holders.
Nothing is added to an app table's schema.

- A collaborative field's head lives in the component (`heads`, `component/sequenced/fields.ts`):
  its kind and seq, the row and name it renders under, its version's tops (a text's `roots`: the
  order's, the view's, a rich text's mark view's and starts', and the field's aliases; any other kind's `tops`,
  `Field.persist`: its directory's top and the next page container, and beside them its `lists`,
  `Field.lists`: the reclaims it took and each history container's overrides and
  own-authored-delete marks by its order's page container) and how many stored pages a `B` at its
  head reads whole (`pages`: a text's view pages, any other kind's every page its tops reach). A text's standing overrides and own-authored-delete marks are rows of their own (`tracks`, `component/sequenced/standing.ts`), one an entry with the seq it was placed
  at, its floor and the ids an override names: the placement that places an entry writes its row,
  and the one whose floor expires it, or a reclaim that renames it, deletes or rewrites it. A
  placement reads the writers it places and those its new floor may expire, and of every other
  writer only whether an entry names a dropped run's ids (an index range on each of the two ids an
  override names) and the least floor of their overrides (one index range), through `Held`'s
  `Outside`; a `B` reads its own writer's placed at or below its version. So a batch
  costs the entries it changes, never every writer's, and no head read carries them.
  Everything else is documents of its own, written once and never changed: each version
  (`versions`, one a batch: a text's `roots`, any other kind's `tops` and `lists`); its order and view pages
  (`orderPages`, `viewPages`), each version of a
  node a row at its tree position, `(field, space, position, from)`, a parent naming its children's
  exact keys, so a reader follows keys from a root and reads no range a batch writes; its id index
  (`ids`, every order a version of any kind writes), a row a writer's bucket of clocks at one level as a version left it, naming the page that
  holds each piece (`component/sequenced/segments.ts`, `ids.ts`), so an id at version V is one read
  a level; each version's retirement entry, naming the rows it replaced (`pageRetirements`); and
  every field's log (`logPages`, one page a sequencer batch). A writer's fold cursor (`folds`) is
  the one row a later call rewrites: the call that extends it replaces it in place, and one of
  another base or `since` replaces the row, leaving its old space's pages to collection
  (`foldSpaces`).
  A field of any other kind is its containers' trees under a directory, a view tree of one entry a
  container or sibling list, keyed by its path, whose level-0 pages close about every page budget
  (24 KiB) by their entries' bytes (`Digest.sized`). A container whose level-0 pages fit the budget
  lives in its entry, a map's or set's as its leaves and top digest, a text's or sibling list's as
  its pages, so the directory's rows pack small containers as they pack its entries; past the
  budget it takes rows of its own, and moves back as it shrinks. A view leaf is stored with its
  bytes, a nested container's slot root and a tree node's children's tree among them, so a page
  read alone rehashes without opening the containers its other leaves name. The deployment opens
  such a field in part (`Field.lazy`, `component/sequenced/reach.ts`): its directory from its top,
  each container restored off its entry when a step first reaches it, the same body for every
  clone of the open, its trees read only where a walk steps, a page it lacks a signal its caller
  reads before running the step again, and an id no loaded order leaf holds found through `ids`; a
  tree's lists, a rich text's trees and a plain list's view are read whole. A history container's
  overrides and marks are its `lists`', so a pass over history restores the containers they name
  and no other. A batch that changes `t` containers of a field of `P` pages reads the directory's
  path to each entry, each tree's path to what it changes and each container's above it:
  O(t · log P) documents, the pages it decodes the same. A reclaim restores every container, once:
  the field keeps the reclaims it took and takes none again. Only a placement moves a field's head row and
  writes its versions past seq 0: a sequencer batch, or a hosted write in its own transaction; a
  push writes its own records, queue rows and their `queueNames` rows (one for each id a queued text record names, indexed by field, writer and clock, deleted with the queue row), its replica's admission row, and, for a field its
  run starts, the empty head and seq-0 version (`Writes.create`). The call's first read-ahead reads on
  the push's own snapshot (`useStaleSnapshot`), so a batch that places or collects what it read
  meets no push; what that read stands on and another commit can move the push reads again in its
  transaction: its admission row (each record's settle, or `begin` at the call's end, with its
  pins, when no record ran), and in each record's settle the oldest version its `B` stands on
  (`Tops.stood`), which only a floor passing it deletes. A hosted write's record has no row or queue entry; a replica's record, merged or
  Head, stays, since that replica's later pushes fold on it while its device names it pending: a
  push that moves the replica's release point (the lowest counter its device still names, kept on
  the admission row) carries it on its first queue row, and the batch that places that row deletes
  the replica's records below it as far as its meter allows (`component/sequenced/release.ts`), a
  later move taking the rest, so a push spends nothing on it but that point.
- A page's holders (`holders`) each name the range they read (`ranges`, one a distinct topic,
  `lo` and `hi`, shared by every holder reading it and deleted with its last), and the ranges ending
  at one key on a topic are a group that never moves, its least `lo` the first of its index range.
  A topic's end keys are a B+-tree (`ends`, `component/ends.ts`): a leaf entry is a group, its end
  key, its least `lo` and its least range, which alone of the group names the leaf back (`leaf`);
  an inner entry a child, a separator below the end keys under it and their least, and every node
  but the root names its parent. Every node but the root holds 2 to 4 entries (`Ends.WIDTH`), so
  the tree is at most `log2(n)` levels deep for `n` end keys in whatever order ranges come and go.
  A node keeps each key's first `Ends.PREFIX` bytes, the share of Convex's document size
  (`documentBytes`) each of the two keys of each of a full node's entries gets beside its ids, so
  every node written stays within a document for any key Convex admits; a kept key orders another
  only where their kept bytes differ, a stab descends where it cannot tell and reads the group's
  least range at a leaf, and changes find nodes by ids, never by comparing keys. A stab is a walk
  from the root to the first leaf with groups holding its key past a cursor (the last group's end),
  handing out those groups' ranges from each group's highest `lo` down, then walking again past
  them, so the tree may change between walks. A range placed at or above its group's least reads
  one range and writes no node; one below it reads its group's least and that range's leaf; a new
  end key reads its previous group's least (the next group's when it is the first) and goes beside
  it in that leaf; each then climbs through parents only while a least or a node's width moves (a
  split or merge reads its neighbour and names the entries it moves to their new node), and
  dropping a group's least does the same. No operation's documents grow with the ranges that cross,
  and placements whose end keys fall in different leaves share no document.
- A snapshot hold (`snapshots`) is one a replica and field: a replica's open of a field replaces
  the hold its earlier open left, so a retried or abandoned open pins collection no further than
  the replica's newest.
- A collaborative field's value lives in the component alone, except a text a `searchIndex`
  names: its row also keeps the rendered text as a plain string, because Convex's index reads
  only the row. A component writes no app table, so the bundler generates, beside every
  application's `embedded.generated.ts`, a Convex module of its own (`embeddedSearch.ts`) whose
  internal mutation `write` patches that string into its row; the push or hosted write that
  starts the field hands its handle (`createFunctionHandle`) and the row and field to the head
  (`heads.search`), and every placement that moves the text (a sequencer batch, or a hosted write's
  in its own transaction) calls it with the text it placed, in that transaction (`runMutation`).
  No run of a mutation writes the copy: a hosted search reads sequenced text, never text a run
  wrote that nothing placed. A record of
  any other field writes nothing to the app row, so it runs again no query that reads only the
  row.
- A text's value is its head's view: the view tree holds the visible content and its digest
  together, so a placement splices the view leaves it changes and rehashes their path, and nothing
  holds the value a second time. Beside the head of a field of any other kind, the component keeps
  what a hosted read of its row renders (`rendered`, `component/sequenced/rendered.ts`): the
  field's `fieldRef`, its head's seq and its value, filed under its row's table, hosted id and field
  name; and for a row a replica inserted, whatever its fields, the lineage id it minted. The value is
  a string, its Convex JSON in one canonical order (`Field.json`: a map's members in its keys'
  order, a list item's `_id` after its map's members and a tree node's `children` after that), held
  in the documents of a tree (`sequenced/rope.ts`): leaves of at most 1,024 scalars under interior
  nodes naming at most 32 children, their scalar counts and their JSON shapes (for each string
  state a scan enters a child in, the state and depth it leaves in, the least bracket or comma
  level in it and the commas at that level), every leaf at one depth, so no value is bounded by a
  document. The transaction that starts a field writes its first (empty at seq 0), and every
  placement that moves it applies the field's edits in its transaction (`Field.edits`): the
  containers its head changed, read off the view pages the placement changed against the head it
  opened (a container both share is one node and passed over), each a stretch of a container's
  members or a value replaced, found in the string by its members' commas along one path of the
  rope a level, the shapes passing over every child that cannot hold them. Neither the value nor
  its JSON is rendered whole: a batch renders and writes what it changed and a logarithmic path.
  The insert of a
  minted row files its lineage, and the transaction that first moves a field's head past seq 0
  (a batch's or a hosted write's) files its start, the field's name and `fieldRef`, under its row,
  of any kind; neither is written again. No push reads them, so they meet only the placements of
  their own field and the hosted reads.
- A hosted read of replicated rows (a query, a page run) reads, one call a read batch of rows
  (`sequencer.render`), each row's lineage and starts in one index range of `rendered`, and at its
  head only each field the run builds: one of any other kind in one range of `rendered`, a text's head in
  one range of `heads` (`by_table_and_rowid_and_name`) and its view pages from the head's tops by
  their exact keys, a level at a time (a rich text's marks also read the order pages its marks'
  ends stand in, each once). It answers each field's `fieldRef`, and for one it builds its seq, value
  and the capability the page discloses; a field it does not build answers seq 0 and its capability
  until its start, and its `fieldRef` alone, a manifest, from then. A mutation's reads answer
  each field's `B` ("Fields"), read ahead for a batch's records in the call that admits them
  (`sequencer.prepare`). A push names the seq of every field its device's run read (every field
  of each row it read, as a mutation builds them all) or wrote blindly, and each is read at that
  seq from immutable documents; a field the deployment's run reads that its device's run did not
  is read at its head, which only a run that reads otherwise than its device's does.
- A page whose run read a field runs again whenever the field's sequencer moves it, since the
  rendered value it read is rewritten; a field its run did not read moves it only at its start.
