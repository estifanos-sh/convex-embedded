import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";
import { defineTable } from "convex/server";
import { v } from "convex/values";

/**
 * The `sealed` check's pay (`bench/sealed.ts`): sealed to its vault's members, the row's owner
 * sealed with the salary so a value moved to another row names the wrong owner.
 */
export const pay = e.sealed(v.object({ owner: v.string(), salary: v.number() }), "vault");

/**
 * The `noted` check's memo: one collaborative text, merged per character in an open vault and one
 * envelope in a sealed one (docs/spec/fields/sealed.yaml, Unindexed).
 */
export const memo = e.sealed(e.text(), "vault");
/** A memo's sealed note, which it may lack. */
export const note = e.sealed(v.string(), "vault");
/** A memo's sealed aside, a text where its vault seals nothing, which it may lack. */
export const aside = e.sealed(e.text(), "vault");
/** A memo's sealed outline, a rich text where its vault seals nothing, which it may lack. */
export const outline = e.sealed(e.rich(), "vault");

/** The `sealed` check's file (`bench/sealed.ts`): its id plain, its bytes sealed to its vault's members. */
export const attachment = e.sealed(v.id("_storage"), "vault");
/** A second file a file row may seal. */
const also = e.sealed(v.id("_storage"), "vault");

export default defineEmbeddedSchema({
  issues: localTable({
    key: v.string(),
    team: v.string(),
    state: v.string(),
    assignee: v.string(),
    priority: v.number(),
    sortOrder: v.number(),
    title: v.string(),
    description: v.string(),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_team_state", ["team", "state", "sortOrder"])
    .index("by_assignee", ["assignee", "updatedAt"]),
  labels: localTable({ key: v.string(), name: v.string(), color: v.string() }),
  issueLabels: localTable({ issue: v.id("issues"), label: v.id("labels") })
    .index("by_label", ["label"])
    .index("by_issue", ["issue"]),
  comments: localTable({
    issue: v.id("issues"),
    author: v.string(),
    body: v.string(),
    createdAt: v.number(),
  }).index("by_issue", ["issue", "createdAt"]),
  // The collaborative fields the `text` and `items` workloads write: device functions cannot
  // write one, so these are replicated, and with no deployment their writes stay on the device.
  // The replication workloads seed their notes under a run of their own and list only those.
  notes: replicatedTable({
    body: e.rich(),
    /** A plain text the `drain-text` check types into, as the others type into `body`. */
    plain: e.text(),
    doc: e.object(v.object({ items: v.optional(e.list(v.object({ n: v.number() }))) })),
    run: v.string().optional(),
    /** When a run's seed committed: no edit's snapshot reads it later (`notes:edit`). */
    at: v.commitTs().optional(),
  }).index("by_run", ["run"]),
  /**
   * The `search` check's titles (`bench/search.ts`): a collaborative text a search index names, so
   * a device searches the text it holds and the deployment the copy its sequencer writes.
   */
  titles: replicatedTable({
    run: v.string(),
    n: v.number(),
    title: e.text(),
    /** What a mutation's staged rows carry past their title (`titles:stagedSearch`). */
    body: v.optional(v.string()),
    tags: v.optional(v.array(v.string())),
  })
    .index("by_run", ["run", "n"])
    .searchIndex("search_title", { searchField: "title", filterFields: ["run"] }),
  /**
   * The `ties` check's rows (`bench/ties.ts`): a plain text a search index names, so the
   * deployment ranks the rows themselves, as Convex does, and each device the rows it holds.
   */
  ties: replicatedTable({ run: v.string(), n: v.number(), text: v.string(), tag: v.string() })
    .index("by_run", ["run", "n"])
    .searchIndex("search_text", { searchField: "text", filterFields: ["run", "tag"] }),
  /**
   * The `files` check's rows (`bench/files.ts`): each names the file its device stored, or none,
   * so rows naming a file still uploading queue between rows that name nothing.
   */
  attachments: replicatedTable({
    run: v.string(),
    n: v.number(),
    file: v.optional(v.id("_storage")),
  }).index("by_run", ["run", "n"]),
  /**
   * The `page` workload's rows: a collaborative text only some hold, so a page of them asks the
   * store which rows hold it before its handler reads one.
   */
  /**
   * The `basezero` check's late notes (`linear/convex/lates.ts`): a searched text whose versions
   * the deployment refuses while it holds a poison mark, so its batch Heads a record its push
   * answered merged.
   */
  lates: replicatedTable({ n: v.number(), note: v.optional(e.text()) })
    .index("by_n", ["n"])
    .searchIndex("search_note", { searchField: "note" }),
  cards: replicatedTable({
    n: v.number(),
    note: v.optional(e.text()),
    tag: v.optional(v.string()),
  }).index("by_n", ["n"]),
  /**
   * The `stored` check's nested files (`linear/convex/folders.ts`): storage ids in a record of a
   * union with plain strings, in an array of objects, and in an optional object.
   */
  folders: replicatedTable({
    run: v.string(),
    n: v.number(),
    values: v.record(v.string(), v.union(v.string(), v.id("_storage"))),
    pages: v.array(v.object({ file: v.id("_storage"), caption: v.string() })),
    cover: v.optional(v.object({ file: v.optional(v.id("_storage")) })),
  }).index("by_run", ["run", "n"]),
  // The product checks (`bench/checks.ts`). A flag a run's hosted seed writes and no device
  // holds, so a keystroke's handler runs one way on its device and another on the deployment.
  flags: replicatedTable({ run: v.string() }).index("by_run", ["run"]),
  // Rows a keystroke's handler reads on the deployment, so a push of a few spends its read budget.
  pad: replicatedTable({ run: v.string(), n: v.number() }).index("by_run", ["run"]),
  // The scalars each plain-text keystroke removed, as the run that stands removed them: drain-text
  // counts a backspace a returning device's record replays on the deployment's text as removing
  // what it removed there, which its device may never have seen.
  removals: replicatedTable({ run: v.string(), removed: v.string() }).index("by_run", ["run"]),
  // The `refs` check's rows (`bench/refs.ts`): each may name another row by its id held as a plain
  // string, as an application's argument validated `v.string()` carries one.
  refs: replicatedTable({ run: v.string(), n: v.number(), ref: v.optional(v.string()) }).index(
    "by_run",
    ["run", "n"],
  ),
  // The `settled` check's rows (`bench/settled.ts`): a parent a device approves, and the notes
  // that name it by id.
  parents: replicatedTable({
    run: v.string(),
    n: v.number(),
    status: v.string(),
    touched: v.optional(v.number()),
  }).index("by_run", ["run", "n"]),
  feeds: replicatedTable({ run: v.string(), token: v.string() }).index("by_run", ["run"]),
  children: replicatedTable({
    run: v.string(),
    parent: v.id("parents"),
    body: v.string(),
    also: v.optional(v.array(v.id("parents"))),
  }).index("by_parent", ["parent"]),
  // The `watch` check's rows (`bench/watch.ts`): one page of plain rows, each changed once.
  watch: replicatedTable({ run: v.string(), n: v.number(), body: v.string() }).index("by_run", [
    "run",
    "n",
  ]),
  // The `reads` check's rows (`bench/reads.ts`): a head row, its detail, an optional marker and
  // a bulk run, which the check's queries read by index, by id and unindexed.
  reads: replicatedTable({ run: v.string(), n: v.number(), body: v.string() }).index("by_run", [
    "run",
    "n",
  ]),
  // The `refused` check's rows (`bench/refused.ts`), a page of which the device's store refuses
  // while the bench tampers with its answers.
  refused: replicatedTable({
    run: v.string(),
    n: v.number(),
    body: v.string(),
  }).index("by_run", ["run", "n"]),
  // The `pulled` check's rows (`bench/pulled.ts`): one large run, and the rows whose gate fails a pull.
  pulled: replicatedTable({
    run: v.string(),
    n: v.number(),
    body: v.string(),
  }).index("by_run", ["run", "n"]),
  // The `parts` check's list, whose value grows past a Convex document's bytes.
  parts: replicatedTable({
    run: v.string(),
    doc: e.object(v.object({ items: v.optional(e.list(v.object({ n: v.array(v.number()) }))) })),
  }).index("by_run", ["run"]),
  // The `ceiling` check's rows (`bench/ceiling.ts`).
  ceilings: replicatedTable({
    run: v.string(),
    n: v.number(),
    body: v.string(),
  }).index("by_run", ["run", "n"]),
  // The `nested` check's rows (`bench/nested.ts`): each a text a nested call writes, and what the
  // run that wrote them spent of its transaction, as the deployment's run counts it.
  nests: replicatedTable({
    run: v.string(),
    n: v.number(),
    body: e.text(),
    second: v.optional(e.text()),
    third: v.optional(e.text()),
    spent: v.optional(v.any()),
    owner: v.optional(v.id("parents")),
  }).index("by_run", ["run", "n"]),
  // The rows of the hosted schedule: each names the job its replicated mutation scheduled of a
  // hosted one.
  deferred: replicatedTable({
    run: v.string(),
    job: v.optional(v.id("_scheduled_functions")),
  }).index("by_run", ["run"]),
  // What the hosted job `deferred:defer` schedules writes: the deployment's alone.
  deferredLog: defineTable({ run: v.string() }),
  // The `unions` check's rows (`bench/unions.ts`): a table declared by a union of objects, as a
  // ledger's entries are, an index on a field only one member declares and one on an id.
  entries: replicatedTable(
    v.union(
      v.object({
        run: v.string(),
        kind: v.literal("posted"),
        amount: v.number(),
        note: v.optional(v.id("notes")),
      }),
      v.object({ run: v.string(), kind: v.literal("voided"), reason: v.string() }),
    ),
  )
    .index("by_run", ["run"])
    .index("by_amount", ["amount"])
    .index("by_note", ["note"]),
  // The `raw` check's columns past half a document (`bench/raw.ts`, `bench/linear/large.ts`), each
  // written plainly, adopted whole and then edited by a device.
  adoptions: replicatedTable({
    run: v.string(),
    caption: e.object(v.object({ caption: v.optional(v.string()), note: v.optional(v.string()) })),
    items: e.list(v.array(v.array(v.int64()))),
    members: e.set(v.string()),
  }).index("by_run", ["run"]),
  // One row holding every kind, which `kinds` edits as `bench/walker/apps.ts` mixes them.
  kinds: replicatedTable({
    run: v.string(),
    derived: v.optional(v.string()),
    text: e.text(),
    rich: e.rich(),
    count: e.count(),
    set: e.set(v.number()),
    order: e.list(v.id("notes")),
    map: e.object(
      v.object({
        a: v.optional(v.number()),
        b: v.optional(v.number()),
        c: v.optional(v.number()),
        d: v.optional(v.number()),
        e: v.optional(v.number()),
        score: v.optional(v.number()),
        tags: v.optional(v.array(v.number())),
      }),
    ),
    nested: e.object(
      v.object({
        list: v.optional(e.list(v.object({ n: v.number(), v: v.number() }))),
        tree: v.optional(e.tree(v.object({ v: v.number() }))),
        cell: v.optional(v.union(v.string(), v.number())),
        ids: e.list(v.id("notes")).optional(),
        members: e.set(v.id("notes")).optional(),
        staffed: v.optional(
          e.list(v.object({ owner: v.id("notes"), editors: e.set(v.id("notes")) })),
        ),
        title: v.optional(e.text()),
        tally: v.optional(e.count()),
      }),
    ),
    page: e.object(
      v.object({
        title: v.optional(e.rich()),
        blocks: v.optional(e.tree(v.object({ type: v.string(), content: e.rich() }))),
        owned: v.optional(e.tree(v.object({ owner: v.id("notes") }))),
      }),
    ),
    pair: v.optional(e.object(v.object({ a: v.optional(e.text()), b: v.optional(e.text()) }))),
    deep: v.optional(
      e.object(
        v.object({
          items: v.optional(
            e.list(
              v.object({
                n: v.number(),
                inner: v.optional(
                  e.list(
                    v.object({
                      n: v.number(),
                      leaf: v.optional(e.list(v.object({ n: v.number() }))),
                    }),
                  ),
                ),
              }),
            ),
          ),
        }),
      ),
    ),
  }).index("by_run", ["run"]),
  /** The `inserted` and `born` gates' rows (`linear/convex/borns.ts`): every field may be absent. */
  borns: replicatedTable({
    run: v.string(),
    tag: v.string().optional(),
    text: v.optional(e.text()),
    doc: v.optional(e.object(v.object({ items: v.optional(e.list(v.object({ n: v.number() }))) }))),
    count: v.optional(e.count()),
  }).index("by_run", ["run"]),
  spend: replicatedTable({ run: v.string() }).index("by_run", ["run"]),
  /**
   * The `spread` check's rows (`linear/convex/spreads.ts`): a block as the notes demo shapes one,
   * whose document fields a write spreads back as it read them.
   */
  spreads: replicatedTable({
    run: v.string(),
    content: e.rich(),
    children: e.object(
      v.object({ blocks: v.optional(e.list(v.id("spreads"))), stamp: v.optional(v.number()) }),
    ),
    nested: e.object(
      v.object({
        inner: v.optional(v.object({ n: v.number() })),
        items: v.optional(e.list(v.object({ n: v.number() }))),
      }),
    ),
    props: v.record(v.string(), v.any()),
  }).index("by_run", ["run"]),
  /**
   * The `plain` and `structured` checks' documents (`linear/convex/structured.ts`): a plain name
   * beside a collaborative title, and a body ordering the document's blocks by their ids.
   */
  sheets: replicatedTable({
    run: v.string(),
    name: v.string(),
    title: e.text(),
    body: e.object(v.object({ blocks: v.optional(e.list(v.id("blocks"))) })),
  }).index("by_run", ["run"]),
  blocks: replicatedTable({
    run: v.string(),
    sheet: v.id("sheets"),
    content: e.text(),
  }).index("by_sheet", ["sheet"]),
  /**
   * The `blocks` check's papers and their blocks (`linear/convex/papers.ts`), shaped as the notes
   * demo's documents and blocks: a body ordering the blocks by id, and each block a rich text
   * beside the stamp of its text, as its writer last saw it and as the deployment holds it.
   */
  papers: replicatedTable({
    run: v.string(),
    body: e.object(v.object({ blocks: v.optional(e.list(v.id("paragraphs"))) })),
  }),
  paragraphs: replicatedTable({
    paper: v.id("papers"),
    content: e.rich(),
    // The copy of `content.text` the notes demo's blocks keep beside it, written with it.
    text: e.text(),
    seen: e.object(v.object({ stamp: v.optional(v.number()) })),
    stamp: v.optional(v.number()),
  }).index("by_paper", ["paper"]),
  /** The `inserts` check's plain Convex control (`linear/convex/plain.ts`). */
  plainPapers: defineTable({ run: v.string(), blocks: v.array(v.id("plainBlocks")) }),
  plainBlocks: defineTable({ paper: v.id("plainPapers"), text: v.string() }),
  /** The `gap` check's plain Convex control (`linear/convex/controls.ts`): no embedded import. */
  controlRows: defineTable({ run: v.string(), n: v.number(), body: v.string() }).index("by_run", [
    "run",
    "n",
  ]),
  shapeRows: replicatedTable({ run: v.string(), n: v.number(), fields: v.any() }).index("by_run", [
    "run",
    "n",
  ]),
  shapeLocal: localTable({ run: v.string(), n: v.number(), body: v.string() }).index("by_run", [
    "run",
    "n",
  ]),
  /** The `scale device` rows of the core audit's wrong answers (`linear/local/finds.ts`). */
  finds: localTable({ title: v.string() }).searchIndex("search_title", { searchField: "title" }),
  /** The `ceiling` check's plain Convex control (`linear/convex/plain.ts`): a row's saved copy. */
  plainSaves: defineTable({ row: v.id("controlRows"), value: v.any() }),
  controlShapes: defineTable({ run: v.string(), n: v.number(), fields: v.any() }).index("by_run", [
    "run",
    "n",
  ]),
  /** The `reap` check's scheduler hold (`scheduler.ts`): its waits begun, its release. */
  gates: defineTable({ kind: v.string() }).index("by_kind", ["kind"]),
  /** Convex Auth's users (`accounts.ts`), which the `principal` check signs in as. */
  users: defineTable({}),
  /** The `principal` check's rows (`bench/principal.ts`): each its owner's, by Convex Auth's user. */
  owned: replicatedTable({ owner: v.string(), run: v.string(), n: v.number() }).index("by_owner", [
    "owner",
    "run",
    "n",
  ]),
  /** The `sealed` check's audiences: each vault's members read its rows' pay. */
  // `pages`, the audience row's own tree, which its room carries as it carries any row of its
  // own (docs/spec/sync/peers.yaml, Projected).
  // `kind`, which decides each vault's audience keyed or keyless (docs/spec/fields/sealed.yaml,
  // Audience): an open vault's sealed pay is plain.
  vaults: replicatedTable({
    run: v.string(),
    kind: e.keyed(v.union(v.literal("open"), v.literal("sealed")), "sealed"),
    pages: v.optional(e.tree(v.object({ n: v.number() }))),
    leaves: v.optional(e.tree(v.object({ n: v.number() }))),
    marks: v.optional(e.list(v.object({ sub: e.list(v.number()) }))),
  }).index("by_run", ["run"]),
  vaultMembers: replicatedTable({
    vault: v.id("vaults"),
    user: e.readers("vault"),
    seen: v.optional(v.boolean()),
  }).index("by_vault_and_user", ["vault", "user"]),
  secrets: replicatedTable({ vault: v.id("vaults"), n: v.number(), pay }).index("by_vault", [
    "vault",
    "n",
  ]),
  sealedFiles: replicatedTable({
    vault: v.id("vaults"),
    n: v.number(),
    file: v.optional(attachment),
    also: v.optional(also),
    plain: v.optional(v.id("_storage")),
  }).index("by_vault", ["vault", "n"]),
  memos: replicatedTable({
    vault: v.id("vaults"),
    n: v.number(),
    memo,
    note: v.optional(note),
    aside: v.optional(aside),
    outline: v.optional(outline),
    pad: v.optional(v.string()),
    also: v.optional(v.array(v.id("vaults"))),
    keyed: v.optional(
      v.union(v.object({ vault: v.id("vaults") }), v.record(v.string(), v.id("vaults"))),
    ),
    label: v.optional(v.union(v.string(), v.id("_storage"))),
    lines: v.optional(e.list(v.object({ text: v.string() }))),
    marks: v.optional(e.list(v.object({ sub: e.list(v.number()) }))),
  }).index("by_vault", ["vault", "n"]),
  /** The `sealed` check's control: the same pay, plain. */
  ledgers: replicatedTable({
    vault: v.id("vaults"),
    n: v.number(),
    pay: v.object({ owner: v.string(), salary: v.number() }),
    pad: v.optional(v.string()),
    also: v.optional(v.array(v.id("vaults"))),
    named: v.optional(v.array(v.id("ledgers"))),
  }).index("by_vault", ["vault", "n"]),
  /** The `built` check's pair of rows, each in a field of its own, and the `late` check's, by who
   * wrote it. */
  pairs: replicatedTable({
    one: e.scope(v.id("nests")),
    two: v.id("nests"),
    kind: v.optional(v.string()),
  }).index("by_pair", ["one", "two"]),
  /** The `built` check's record keyed by a row's id, left out by every insert, beside a text: no call
   * that leaves this table alone compiles it (docs/spec/runtime/schema.yaml, Analyzed). */
  ballots: replicatedTable({
    n: v.number(),
    title: e.text(),
    votes: v.optional(v.record(v.id("nests"), v.number())),
  }),
});
